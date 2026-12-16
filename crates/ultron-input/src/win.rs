//! Win32 implementation: SendInput, DPI awareness, window focus, app launch.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, HWND};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId, GetProcessId};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, SetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::Foundation::{LPARAM, TRUE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible,
    GWL_EXSTYLE, GW_OWNER, SW_SHOW, WS_EX_TOOLWINDOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow, GetSystemMetrics,
    GetWindowThreadProcessId, IsIconic, IsWindow, SetForegroundWindow, SetProcessDPIAware,
    ShowWindow, ASFW_ANY, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_RESTORE, SW_SHOWNORMAL,
};

use crate::coords::{drag_path, Point, Rect, Wheel};
use crate::error::{InputError, Result};
use crate::keys::{Key, KeyEvent};
use crate::mouse::{button_event, click_events, move_event, wheel_event, MouseButton, MouseEvent};
use crate::INPUT_TAG;

/// Most INPUT records sent in one SendInput call when typing text.
const TYPE_CHUNK: usize = 64;
/// `CREATE_NO_WINDOW` process creation flag.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn win32(call: &'static str) -> InputError {
    InputError::Win32 {
        call,
        message: windows::core::Error::from_thread().message(),
    }
}

// ---------------------------------------------------------------- DPI

pub fn make_dpi_aware() -> bool {
    // SAFETY: plain Win32 call with a predefined context constant.
    match unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        Ok(()) => true,
        Err(e) => {
            // Access denied means awareness was already set (manifest or earlier call).
            if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
                return true;
            }
            tracing::warn!(
                "SetProcessDpiAwarenessContext failed: {e}; falling back to system aware"
            );
            // SAFETY: no arguments; Vista+ API.
            unsafe { SetProcessDPIAware() }.as_bool()
        }
    }
}

pub fn system_dpi() -> u32 {
    // SAFETY: no arguments.
    unsafe { GetDpiForSystem() }
}

pub fn window_dpi(hwnd: isize) -> u32 {
    // SAFETY: GetDpiForWindow tolerates invalid handles (returns 0).
    unsafe { GetDpiForWindow(to_hwnd(hwnd)) }
}

pub fn virtual_desktop() -> Result<Rect> {
    // SAFETY: GetSystemMetrics has no preconditions.
    let r = unsafe {
        Rect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    if r.width <= 0 || r.height <= 0 {
        return Err(win32("GetSystemMetrics(SM_CXVIRTUALSCREEN)"));
    }
    Ok(r)
}

// ---------------------------------------------------------------- SendInput

fn send(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` is a valid slice of fully initialised INPUT records and
    // cbsize is the size of one record, as SendInput requires.
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        // SAFETY: reads the calling thread's last-error value.
        let err = unsafe { GetLastError() };
        tracing::warn!(
            "SendInput sent {sent}/{} (last error {:?})",
            inputs.len(),
            err
        );
        return Err(InputError::InputBlocked {
            sent,
            expected: inputs.len() as u32,
        });
    }
    Ok(())
}

fn scan_code(vk: u16) -> u16 {
    // SAFETY: MapVirtualKeyW only reads the keyboard layout.
    (unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } & 0xFFFF) as u16
}

fn key_input(ev: KeyEvent) -> INPUT {
    let ki = match ev {
        KeyEvent::Vk {
            key: Key { vk, extended },
            up,
        } => {
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if up {
                flags |= KEYEVENTF_KEYUP;
            }
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan_code(vk),
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INPUT_TAG,
            }
        }
        KeyEvent::Unicode { unit, up } => {
            let mut flags = KEYEVENTF_UNICODE;
            if up {
                flags |= KEYEVENTF_KEYUP;
            }
            KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INPUT_TAG,
            }
        }
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}

fn mouse_input(ev: MouseEvent) -> INPUT {
    let mi = MOUSEINPUT {
        dx: ev.dx,
        dy: ev.dy,
        mouseData: ev.data as u32,
        dwFlags: MOUSE_EVENT_FLAGS(ev.flags),
        time: 0,
        dwExtraInfo: INPUT_TAG,
    };
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi },
    }
}

pub fn send_key_events(events: &[KeyEvent]) -> Result<()> {
    let inputs: Vec<INPUT> = events.iter().copied().map(key_input).collect();
    send(&inputs)
}

pub fn send_text_events(events: &[KeyEvent]) -> Result<()> {
    let inputs: Vec<INPUT> = events.iter().copied().map(key_input).collect();
    // Chunk on even boundaries so a down/up pair is never split across calls.
    for (i, chunk) in inputs.chunks(TYPE_CHUNK).enumerate() {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        send(chunk)?;
    }
    Ok(())
}

pub fn send_mouse_events(events: &[MouseEvent]) -> Result<()> {
    let inputs: Vec<INPUT> = events.iter().copied().map(mouse_input).collect();
    send(&inputs)
}

pub fn move_to(p: Point) -> Result<()> {
    send_mouse_events(&[move_event(p, virtual_desktop()?)?])
}

pub fn click(p: Point, button: MouseButton, count: u32) -> Result<()> {
    send_mouse_events(&click_events(p, virtual_desktop()?, button, count)?)
}

pub fn drag(from: Point, to: Point, button: MouseButton) -> Result<()> {
    let desk = virtual_desktop()?;
    send_mouse_events(&[move_event(from, desk)?, button_event(button, false)])?;
    let result = (|| {
        std::thread::sleep(Duration::from_millis(60));
        for p in drag_path(from, to, 20) {
            send_mouse_events(&[move_event(p, desk)?])?;
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(60));
        Ok(())
    })();
    // Always release the button, even if a move failed.
    let released = send_mouse_events(&[button_event(button, true)]);
    result.and(released)
}

pub fn scroll(at: Option<Point>, dir: Wheel, notches: u32) -> Result<()> {
    let mut events = Vec::with_capacity(2);
    if let Some(p) = at {
        events.push(move_event(p, virtual_desktop()?)?);
    }
    events.push(wheel_event(dir, notches));
    send_mouse_events(&events)
}

// ---------------------------------------------------------------- focus

fn to_hwnd(hwnd: isize) -> HWND {
    HWND(hwnd as *mut core::ffi::c_void)
}

pub fn foreground_window() -> isize {
    // SAFETY: no arguments.
    unsafe { GetForegroundWindow() }.0 as isize
}

pub fn focus_window(raw: isize) -> Result<()> {
    let hwnd = to_hwnd(raw);
    // SAFETY: IsWindow accepts any value and just validates it.
    if raw == 0 || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Err(InputError::InvalidWindow);
    }
    // SAFETY: all calls below take a validated HWND or thread ids obtained from
    // the system; AttachThreadInput is always paired with a detach.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if GetForegroundWindow() == hwnd {
            return Ok(());
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);

        let me = GetCurrentThreadId();
        let fg_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let target_thread = GetWindowThreadProcessId(hwnd, None);
        let mut attached = Vec::new();
        for t in [fg_thread, target_thread] {
            if t != 0
                && t != me
                && !attached.contains(&t)
                && AttachThreadInput(me, t, true).as_bool()
            {
                attached.push(t);
            }
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        for t in attached {
            let _ = AttachThreadInput(me, t, false);
        }
    }
    if wait_foreground(hwnd, Duration::from_millis(250)) {
        return Ok(());
    }
    // Last resort: a synthetic Alt tap makes Windows treat us as having had the
    // last input event, which lifts the foreground lock.
    let alt = Key {
        vk: crate::keys::vk::MENU,
        extended: false,
    };
    send_key_events(&[
        KeyEvent::Vk {
            key: alt,
            up: false,
        },
        KeyEvent::Vk { key: alt, up: true },
    ])?;
    // SAFETY: validated HWND.
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
    if wait_foreground(hwnd, Duration::from_millis(250)) {
        Ok(())
    } else {
        Err(InputError::FocusFailed)
    }
}

fn wait_foreground(hwnd: HWND, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        // SAFETY: no arguments.
        if unsafe { GetForegroundWindow() } == hwnd {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

// ---------------------------------------------------------------- launch

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// ShellExecuteEx with the "open" verb. Runs on its own thread so COM can be
/// initialised as STA without disturbing the caller's apartment.
/// Returns the PID when the shell reports a process handle.
pub fn shell_open(target: &OsStr) -> Result<Option<u32>> {
    let file = wide(target);
    let name = target.to_string_lossy().into_owned();
    let handle = std::thread::spawn(move || -> std::result::Result<Option<u32>, String> {
        // SAFETY: initialises COM for this fresh thread; balanced below.
        let com =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `info` is initialised with the right cbSize and `file` is a
        // NUL-terminated buffer that outlives the call.
        let result = unsafe { ShellExecuteExW(&mut info) };
        let out = match result {
            Ok(()) => {
                if info.hProcess.is_invalid() {
                    Ok(None)
                } else {
                    // SAFETY: hProcess is a process handle we own (NOCLOSEPROCESS); closed once.
                    let pid = unsafe { GetProcessId(info.hProcess) };
                    // SAFETY: as above.
                    unsafe {
                        let _ = CloseHandle(info.hProcess);
                    }
                    Ok((pid != 0).then_some(pid))
                }
            }
            Err(e) => Err(e.message()),
        };
        if com.is_ok() {
            // SAFETY: balances the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
        out
    });
    match handle.join() {
        Ok(Ok(pid)) => Ok(pid),
        Ok(Err(message)) => Err(InputError::LaunchFailed { name, message }),
        Err(_) => Err(InputError::LaunchFailed {
            name,
            message: "launcher thread panicked".into(),
        }),
    }
}

pub fn allow_foreground_any() {
    // SAFETY: plain call; failure is harmless.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

pub fn spawn_exe(path: &Path) -> Result<Option<u32>> {
    std::process::Command::new(path)
        .spawn()
        .map(|child| Some(child.id()))
        .map_err(|e| InputError::LaunchFailed {
            name: path.display().to_string(),
            message: e.to_string(),
        })
}

/// Run `Get-StartApps` and return its raw `name<TAB>appid` lines.
pub fn query_start_apps() -> Option<String> {
    let out = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-StartApps | ForEach-Object { $_.Name + \"`t\" + $_.AppID }",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Open a packaged or registered app by AppUserModelID via `shell:AppsFolder`.
pub fn open_apps_folder(app_id: &str) -> Result<Option<u32>> {
    std::process::Command::new("explorer.exe")
        .arg(format!("shell:AppsFolder\\{app_id}"))
        .spawn()
        .map(|_| None) // explorer hands off; the app's PID is not known
        .map_err(|e| InputError::LaunchFailed {
            name: app_id.to_string(),
            message: e.to_string(),
        })
}

/// Hidden, unowned, titled top-level windows: apps minimised to the tray
/// (Discord, Spotify, Steam...). Returns `(hwnd, pid, title)`.
pub fn hidden_app_windows() -> Vec<(isize, u32, String)> {
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        // SAFETY: lparam is the &mut Vec passed to EnumWindows below, alive for the whole call.
        let out = unsafe { &mut *(lparam.0 as *mut Vec<(isize, u32, String)>) };
        // SAFETY: plain queries on a window handle supplied by EnumWindows.
        unsafe {
            let tool = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32) & WS_EX_TOOLWINDOW.0 != 0;
            let owned = GetWindow(hwnd, GW_OWNER).map(|h| !h.is_invalid()).unwrap_or(false);
            let len = GetWindowTextLengthW(hwnd);
            if !IsWindowVisible(hwnd).as_bool() && !tool && !owned && len > 0 {
                let mut buf = vec![0u16; len as usize + 1];
                let n = GetWindowTextW(hwnd, &mut buf);
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                out.push((hwnd.0 as isize, pid, String::from_utf16_lossy(&buf[..n.max(0) as usize])));
            }
        }
        TRUE
    }
    let mut out: Vec<(isize, u32, String)> = Vec::new();
    // SAFETY: the callback only touches `out` through lparam, during this call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut out as *mut _ as isize)) };
    out
}

/// Show a hidden window and bring it to the front.
pub fn show_window(raw: isize) -> Result<()> {
    let hwnd = to_hwnd(raw);
    // SAFETY: IsWindow validates the handle; ShowWindow only changes visibility.
    unsafe {
        if raw == 0 || !IsWindow(Some(hwnd)).as_bool() {
            return Err(InputError::InvalidWindow);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }
    focus_window(raw)
}
