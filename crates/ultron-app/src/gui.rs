//! The Windows front end: tray icon, low-level keyboard/mouse hook
//! (push-to-talk, Esc-Esc, pause on user input), status overlay and
//! confirmation dialogs. Everything here runs on the main thread's message
//! loop except [`GuiIo`], which posts to it.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};


use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect, SetBkMode, SetTextColor,
    DT_CENTER, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, VK_CONTROL, VK_SPACE,
};
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;
use ultron_safety::KillSwitch;

use crate::ears::Ears;
use crate::hotkeys::{action, HookAction, InputEvent};
use crate::pipeline::Pipeline;
use crate::ui::UserIo;

const WM_APP_STATUS: u32 = WM_APP + 1;
const WM_APP_TRAY: u32 = WM_APP + 2;
const WM_APP_HOOKS: u32 = WM_APP + 3;
const TIMER_HIDE: usize = 1;
const TIMER_PTT: usize = 2;
const HOTKEY_PTT: i32 = 1;
const MENU_QUIT: usize = 100;
const MENU_PAUSE: usize = 101;
const MENU_LOG: usize = 102;
const OVERLAY_W: i32 = 560;
const OVERLAY_H: i32 = 52;

/// Push-to-talk events from the hook to the runner thread.
enum Ptt {
    Start,
    Stop,
}

struct Shared {
    overlay: AtomicIsize,
    status: Mutex<String>,
    /// Ctrl+Space is held.
    talking: AtomicBool,
    /// Ctrl+Space is registered (not paused from the tray menu).
    hotkey_on: AtomicBool,
    /// A request is being carried out (user input stops it).
    running: AtomicBool,
    /// A confirmation dialog is open (user input must not stop the run).
    asking: AtomicBool,
    kill: KillSwitch,
    ptt: Mutex<mpsc::Sender<Ptt>>,
    title: String,
    /// Hook handles (as isize) while hotkeys are active; 0 when paused.
    kb_hook: AtomicIsize,
    mouse_hook: AtomicIsize,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> Option<&'static Shared> {
    SHARED.get()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Show `text` in the overlay (any thread).
fn set_status(text: &str) {
    let Some(s) = shared() else { return };
    if let Ok(mut st) = s.status.lock() {
        *st = text.to_owned();
    }
    let hwnd = HWND(s.overlay.load(Ordering::SeqCst) as *mut _);
    if !hwnd.is_invalid() {
        // SAFETY: posting to a window owned by the GUI thread; failure is harmless.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_STATUS, WPARAM(0), LPARAM(0)) };
    }
}

/// [`UserIo`] for the tray app: overlay for status, message box for confirmations.
pub struct GuiIo;

impl UserIo for GuiIo {
    fn status(&self, text: &str) {
        set_status(text);
    }

    fn say(&self, text: &str) {
        set_status(text);
    }

    fn confirm(&self, question: &str) -> bool {
        let Some(s) = shared() else { return false };
        s.asking.store(true, Ordering::SeqCst);
        set_status("Waiting for your OK…");
        let text = wide(question);
        // SAFETY: both strings are NUL-terminated and outlive the call.
        let answer = unsafe {
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                w!("Ultron: confirm"),
                MB_YESNO | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND | MB_DEFBUTTON2,
            )
        };
        s.asking.store(false, Ordering::SeqCst);
        answer == IDYES
    }
}

/// Run the tray app until Quit. `pipeline` must have been built with a [`GuiIo`]
/// and the same `kill` switch.
/// `make_ears` runs on the runner thread (the microphone must stay on one thread).
pub fn run<F>(
    pipeline: Pipeline,
    make_ears: F,
    kill: KillSwitch,
    dry_run: bool,
    _double_press_ms: u64,
) -> anyhow::Result<()>
where
    F: FnOnce() -> Box<dyn Ears> + Send + 'static,
{
    let (tx, rx) = mpsc::channel::<Ptt>();
    let title = if dry_run { "Ultron (dry run)" } else { "Ultron" }.to_owned();
    SHARED
        .set(Shared {
            overlay: AtomicIsize::new(0),
            status: Mutex::new(String::new()),
            talking: AtomicBool::new(false),
            hotkey_on: AtomicBool::new(false),
            running: AtomicBool::new(false),
            asking: AtomicBool::new(false),
            kill,
            ptt: Mutex::new(tx),
            title: title.clone(),
            kb_hook: AtomicIsize::new(0),
            mouse_hook: AtomicIsize::new(0),
        })
        .map_err(|_| anyhow::anyhow!("gui already running"))?;

    // Runner: recording, transcription and requests, off the message loop.
    std::thread::Builder::new().name("ultron-runner".into()).spawn(move || {
        set_status("Loading speech model…");
        let mut ears = make_ears();
        set_status("Ready: hold Ctrl+Space and speak; Esc or a click stops a run");
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                set_status(&format!("can't start: {e}"));
                return;
            }
        };
        for ev in rx {
            match ev {
                Ptt::Start => match ears.start() {
                    Ok(()) => set_status("Listening…"),
                    Err(e) => set_status(&e),
                },
                Ptt::Stop => {
                    let text = match ears.stop() {
                        Ok(t) if !t.trim().is_empty() => t,
                        Ok(_) => {
                            set_status("I didn't catch that");
                            continue;
                        }
                        Err(e) => {
                            set_status(&e);
                            continue;
                        }
                    };
                    tracing::info!(heard = %text.trim(), "push-to-talk");
                    set_status(&format!("“{}”", text.trim()));
                    set_running(true);
                    let outcome = rt.block_on(pipeline.handle(&text));
                    set_running(false);
                    tracing::info!(result = %outcome.summary(), "request finished");
                    set_status(&outcome.summary());
                }
            }
        }
    })?;

    // SAFETY: plain Win32 setup on this thread; every handle is used only here.
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: w!("UltronOverlay"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            anyhow::bail!("RegisterClassW failed");
        }
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            w!("UltronOverlay"),
            w!("Ultron"),
            WS_POPUP,
            (sw - OVERLAY_W) / 2,
            sh - OVERLAY_H - 90,
            OVERLAY_W,
            OVERLAY_H,
            None,
            None,
            Some(hinstance.into()),
            None,
        )?;
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 225, LWA_ALPHA)?;
        if let Some(s) = shared() {
            s.overlay.store(hwnd.0 as isize, Ordering::SeqCst);
        }

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION)?,
            ..Default::default()
        };
        let tip = wide(&format!("{title}: hold Ctrl+Space and speak"));
        for (dst, src) in nid.szTip.iter_mut().zip(tip.iter().take(127)) {
            *dst = *src;
        }
        if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            tracing::warn!("tray icon could not be added");
        }

        register_ptt(hwnd);
        set_status(&format!("{title} is ready: hold Ctrl+Space and speak"));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        remove_hooks();
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_PTT);
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
    Ok(())
}

/// Mark a request as running or finished, and have the GUI thread add or remove the hooks.
fn set_running(on: bool) {
    let Some(s) = shared() else { return };
    s.running.store(on, Ordering::SeqCst);
    let hwnd = HWND(s.overlay.load(Ordering::SeqCst) as *mut _);
    // SAFETY: posting to the GUI thread's window; failure only delays the hook change.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_HOOKS, WPARAM(0), LPARAM(0)) };
}

/// Register Ctrl+Space as a system hotkey (no input hook needed while idle).
fn register_ptt(hwnd: HWND) {
    let Some(s) = shared() else { return };
    // SAFETY: registering a hotkey for a window owned by this thread.
    match unsafe { RegisterHotKey(Some(hwnd), HOTKEY_PTT, MOD_CONTROL | MOD_NOREPEAT, u32::from(VK_SPACE.0)) } {
        Ok(()) => {
            s.hotkey_on.store(true, Ordering::SeqCst);
            tracing::info!("Ctrl+Space registered");
        }
        Err(e) => {
            tracing::error!("Ctrl+Space is taken by another app: {e}");
            set_status("Ctrl+Space is already used by another app; Ultron can't listen");
        }
    }
}

fn unregister_ptt(hwnd: HWND) {
    if let Some(s) = shared() {
        // SAFETY: unregistering this window's own hotkey.
        let _ = unsafe { UnregisterHotKey(Some(hwnd), HOTKEY_PTT) };
        s.hotkey_on.store(false, Ordering::SeqCst);
    }
}

/// Hooks are installed only while push-to-talk is held or a request is running.
fn update_hooks() {
    let Some(s) = shared() else { return };
    let want = s.talking.load(Ordering::SeqCst) || s.running.load(Ordering::SeqCst);
    let active = s.kb_hook.load(Ordering::SeqCst) != 0;
    if want && !active {
        if let Err(e) = install_hooks() {
            tracing::warn!("input hooks: {e}");
        }
    } else if !want && active {
        remove_hooks();
    }
}

/// Install the keyboard and mouse hooks (swallow Space while talking; stop a run on user input).
fn install_hooks() -> anyhow::Result<()> {
    let Some(s) = shared() else { return Ok(()) };
    // SAFETY: hooks are installed from the GUI thread, which runs the message loop they need.
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), Some(hinstance.into()), 0)?;
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(hinstance.into()), 0)?;
        s.kb_hook.store(kb.0 as isize, Ordering::SeqCst);
        s.mouse_hook.store(mouse.0 as isize, Ordering::SeqCst);
    }
    tracing::debug!("input hooks on");
    Ok(())
}

/// Remove the hooks; Ultron stops seeing any keyboard or mouse input.
fn remove_hooks() {
    let Some(s) = shared() else { return };
    for slot in [&s.kb_hook, &s.mouse_hook] {
        let h = slot.swap(0, Ordering::SeqCst);
        if h != 0 {
            // SAFETY: h was returned by SetWindowsHookExW and is unhooked once (swapped to 0).
            let _ = unsafe { UnhookWindowsHookEx(HHOOK(h as *mut _)) };
        }
    }
    tracing::debug!("input hooks off");
}

fn hotkey_active() -> bool {
    shared().is_some_and(|s| s.hotkey_on.load(Ordering::SeqCst))
}

/// A plain error message box (startup failures in the console-less tray app).
pub fn error_box(text: &str) {
    let text = wide(text);
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(None, PCWSTR(text.as_ptr()), w!("Ultron"), MB_OK | MB_ICONERROR | MB_TOPMOST);
    }
}

/// Act on one user event. Returns true to swallow it.
fn handle_event(ev: InputEvent) -> bool {
    let Some(s) = shared() else { return false };
    let running = s.running.load(Ordering::SeqCst) && !s.asking.load(Ordering::SeqCst);
    match action(ev, s.talking.load(Ordering::SeqCst), running) {
        HookAction::Pass => false,
        HookAction::Swallow => true,
        HookAction::Kill => {
            if !s.kill.is_triggered() {
                s.kill.trigger();
                set_status("Stopped");
            }
            false
        }
    }
}

fn send_ptt(p: Ptt) {
    if let Some(s) = shared() {
        if let Ok(tx) = s.ptt.lock() {
            let _ = tx.send(p);
        }
    }
}

/// Both Ctrl and Space are still down.
fn ptt_keys_held() -> bool {
    // SAFETY: GetAsyncKeyState only reads key state.
    unsafe { GetAsyncKeyState(i32::from(VK_SPACE.0)) < 0 && GetAsyncKeyState(i32::from(VK_CONTROL.0)) < 0 }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lparam points to a KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if k.dwExtraInfo != ultron_input::INPUT_TAG {
            let ev = match wparam.0 as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(InputEvent::KeyDown(k.vkCode)),
                WM_KEYUP | WM_SYSKEYUP => Some(InputEvent::KeyUp(k.vkCode)),
                _ => None,
            };
            if let Some(ev) = ev {
                if handle_event(ev) {
                    return LRESULT(1);
                }
            }
        }
    }
    // SAFETY: passing the event on unchanged, as the hook contract requires.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_MOUSE_LL with HC_ACTION, lparam points to an MSLLHOOKSTRUCT.
        let m = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let is_click = matches!(
            wparam.0 as u32,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
        );
        if is_click && m.dwExtraInfo != ultron_input::INPUT_TAG {
            handle_event(InputEvent::Mouse);
        }
    }
    // SAFETY: passing the event on unchanged.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: every call below is a Win32 call on this window, on its own thread.
    unsafe {
        match msg {
            WM_APP_STATUS => {
                let _ = InvalidateRect(Some(hwnd), None, true);
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let busy = shared().is_some_and(|s| s.running.load(Ordering::SeqCst) || s.talking.load(Ordering::SeqCst));
                let _ = KillTimer(Some(hwnd), TIMER_HIDE);
                if !busy {
                    SetTimer(Some(hwnd), TIMER_HIDE, 8000, None);
                }
                LRESULT(0)
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_PTT => {
                if let Some(s) = shared() {
                    if !s.talking.swap(true, Ordering::SeqCst) {
                        send_ptt(Ptt::Start);
                        update_hooks();
                        SetTimer(Some(hwnd), TIMER_PTT, 30, None);
                    }
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_PTT => {
                if !ptt_keys_held() {
                    let _ = KillTimer(Some(hwnd), TIMER_PTT);
                    if let Some(s) = shared() {
                        if s.talking.swap(false, Ordering::SeqCst) {
                            send_ptt(Ptt::Stop);
                        }
                    }
                    update_hooks();
                }
                LRESULT(0)
            }
            WM_APP_HOOKS => {
                update_hooks();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_HIDE => {
                let _ = KillTimer(Some(hwnd), TIMER_HIDE);
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rect = RECT::default();
                let _ = GetClientRect(hwnd, &mut rect);
                let brush = CreateSolidBrush(COLORREF(0x0020_2020));
                FillRect(hdc, &rect, brush);
                let _ = DeleteObject(brush.into());
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x00F0_F0F0));
                let text = shared().and_then(|s| s.status.lock().ok().map(|t| t.clone())).unwrap_or_default();
                let mut buf: Vec<u16> = text.encode_utf16().collect();
                rect.left += 16;
                rect.right -= 16;
                DrawTextW(hdc, &mut buf, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_APP_TRAY => {
                let event = (lparam.0 & 0xFFFF) as u32;
                if event == WM_RBUTTONUP || event == WM_CONTEXTMENU || event == WM_LBUTTONUP {
                    show_menu(hwnd);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Tray menu: title (disabled) and Quit.
unsafe fn show_menu(hwnd: HWND) {
    // SAFETY: menu handles are created, used and destroyed here on the GUI thread.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let title = wide(shared().map(|s| s.title.as_str()).unwrap_or("Ultron"));
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(title.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let pause = if hotkey_active() { w!("Pause Ctrl+Space") } else { w!("Resume Ctrl+Space") };
        let _ = AppendMenuW(menu, MF_STRING, MENU_PAUSE, pause);
        let _ = AppendMenuW(menu, MF_STRING, MENU_LOG, w!("Open log"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quit"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        match cmd.0 as usize {
            MENU_QUIT => {
                let _ = DestroyWindow(hwnd);
            }
            MENU_PAUSE => {
                if hotkey_active() {
                    unregister_ptt(hwnd);
                    set_status("Ctrl+Space paused (tray menu to resume)");
                } else {
                    register_ptt(hwnd);
                    if hotkey_active() {
                        set_status("Ready: hold Ctrl+Space and speak");
                    }
                }
            }
            MENU_LOG => {
                if let Some(path) = crate::app::log_file_path() {
                    let _ = std::process::Command::new("notepad.exe").arg(path).spawn();
                }
            }
            _ => {}
        }
    }
}
