//! Synthetic mouse and keyboard input, app launch, window focus.
//!
//! Pure logic (chord parsing, coordinate normalization, app name matching)
//! lives in [`keys`], [`coords`], [`mouse`] and [`apps`] and is tested on every
//! platform. The functions at the crate root drive the real desktop through
//! Win32 and return [`InputError::Unsupported`] elsewhere.
//!
//! Every injected event carries [`INPUT_TAG`] in `dwExtraInfo`, so a low-level
//! hook can tell Ultron's own input from the user's.
//!
//! Screen coordinates are physical pixels on the virtual desktop. Call
//! [`make_dpi_aware`] once at startup, before creating any window.

pub mod apps;
pub mod coords;
pub mod error;
pub mod keys;
pub mod mouse;

#[cfg(windows)]
mod win;

use std::path::PathBuf;

pub use coords::{Point, Rect, Wheel};
pub use error::{InputError, Result};
pub use keys::{parse_chord, parse_sequence, Chord, Key, KeyEvent};
pub use mouse::MouseButton;

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-input";

/// Marker in `dwExtraInfo` of every event this crate injects ("ULTR").
pub const INPUT_TAG: usize = 0x554C_5452;

/// Pause between chords of a key sequence.
const CHORD_GAP_MS: u64 = 30;

/// Make the process per-monitor DPI aware (v2), falling back to system aware.
/// Returns true if the process is DPI aware afterwards. Call before any window
/// is created. Always false off Windows.
pub fn make_dpi_aware() -> bool {
    #[cfg(windows)]
    {
        win::make_dpi_aware()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The system DPI (96 at 100 % scaling).
pub fn system_dpi() -> u32 {
    #[cfg(windows)]
    {
        win::system_dpi()
    }
    #[cfg(not(windows))]
    {
        coords::BASE_DPI
    }
}

/// DPI of the monitor a window is on, or 0 if the handle is invalid.
pub fn window_dpi(hwnd: isize) -> u32 {
    #[cfg(windows)]
    {
        win::window_dpi(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        0
    }
}

/// The virtual desktop rectangle (all monitors) in physical pixels.
pub fn virtual_desktop() -> Result<Rect> {
    #[cfg(windows)]
    {
        win::virtual_desktop()
    }
    #[cfg(not(windows))]
    {
        Err(InputError::Unsupported)
    }
}

/// Press a key chord or a sequence of chords, e.g. `"ctrl+s"`, `"alt+f4"`,
/// `"ctrl+a ctrl+c"`. Each chord is sent atomically in one `SendInput` call.
pub fn press(keys: &str) -> Result<()> {
    let chords = parse_sequence(keys)?;
    tracing::debug!(keys, chords = chords.len(), "press");
    #[cfg(windows)]
    {
        for (i, chord) in chords.iter().enumerate() {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(CHORD_GAP_MS));
            }
            win::send_key_events(&chord.events())?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (chords, CHORD_GAP_MS);
        Err(InputError::Unsupported)
    }
}

/// Type text into the focused control using unicode key events (layout
/// independent). Newlines become Enter, tabs become Tab.
pub fn type_text(text: &str) -> Result<()> {
    let events = keys::text_events(text);
    tracing::debug!(chars = text.chars().count(), "type_text");
    #[cfg(windows)]
    {
        win::send_text_events(&events)
    }
    #[cfg(not(windows))]
    {
        let _ = events;
        Err(InputError::Unsupported)
    }
}

/// Move the pointer to a physical screen point.
pub fn move_to(p: Point) -> Result<()> {
    #[cfg(windows)]
    {
        win::move_to(p)
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        Err(InputError::Unsupported)
    }
}

/// Move to `p` and click `button` once.
pub fn click(p: Point, button: MouseButton) -> Result<()> {
    #[cfg(windows)]
    {
        win::click(p, button, 1)
    }
    #[cfg(not(windows))]
    {
        let _ = (p, button);
        Err(InputError::Unsupported)
    }
}

/// Move to `p` and double-click `button`.
pub fn double_click(p: Point, button: MouseButton) -> Result<()> {
    #[cfg(windows)]
    {
        win::click(p, button, 2)
    }
    #[cfg(not(windows))]
    {
        let _ = (p, button);
        Err(InputError::Unsupported)
    }
}

/// Press `button` at `from`, move smoothly to `to`, release.
pub fn drag(from: Point, to: Point, button: MouseButton) -> Result<()> {
    #[cfg(windows)]
    {
        win::drag(from, to, button)
    }
    #[cfg(not(windows))]
    {
        let _ = (from, to, button);
        Err(InputError::Unsupported)
    }
}

/// Scroll the wheel `notches` clicks in `dir`, first moving to `at` if given.
pub fn scroll(at: Option<Point>, dir: Wheel, notches: u32) -> Result<()> {
    if notches == 0 {
        return Err(InputError::InvalidArgument("scroll by 0 notches".into()));
    }
    #[cfg(windows)]
    {
        win::scroll(at, dir, notches)
    }
    #[cfg(not(windows))]
    {
        let _ = (at, dir);
        Err(InputError::Unsupported)
    }
}

/// Hidden top-level app windows (apps minimised to the tray): `(hwnd, pid, title)`.
pub fn hidden_app_windows() -> Vec<(isize, u32, String)> {
    #[cfg(windows)]
    {
        win::hidden_app_windows()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Show a hidden window (an app minimised to the tray) and focus it.
pub fn show_window(hwnd: isize) -> Result<()> {
    #[cfg(windows)]
    {
        win::show_window(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        Err(InputError::Unsupported)
    }
}

/// The current foreground window handle (0 if none).
pub fn foreground_window() -> isize {
    #[cfg(windows)]
    {
        win::foreground_window()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Bring a window (raw `HWND` value) to the foreground, restoring it if
/// minimized. Uses `AllowSetForegroundWindow` and `AttachThreadInput` to get
/// past the foreground lock, and a synthetic Alt tap as a last resort.
pub fn focus_window(hwnd: isize) -> Result<()> {
    #[cfg(windows)]
    {
        win::focus_window(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        Err(InputError::Unsupported)
    }
}

/// How an app was found and started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchMethod {
    /// A Start menu shortcut.
    Shortcut(PathBuf),
    /// An executable found on PATH.
    Path(PathBuf),
    /// A Start menu app (often a Store app) opened via `shell:AppsFolder`.
    AppsFolder { name: String, app_id: String },
    /// The name handed to the shell as-is (App Paths registrations, e.g. `winword`).
    Shell(String),
    /// A website, opened in the default browser.
    Url(String),
}

/// Result of [`launch_app`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launched {
    /// Process id, when the launch method reports one.
    pub pid: Option<u32>,
    pub method: LaunchMethod,
}

/// Where an app would be launched from, without launching it.
pub fn find_app(name: &str) -> Option<LaunchMethod> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let shortcuts = apps::find_shortcuts(&apps::start_menu_dirs_from_env(), 4);
    if let Some((path, score)) = apps::best_match(name, &shortcuts) {
        tracing::debug!(name, score, path = %path.display(), "shortcut match");
        return Some(LaunchMethod::Shortcut(path.clone()));
    }
    let path_var = std::env::var("PATH").unwrap_or_default();
    let pathext = apps::safe_pathext(&std::env::var("PATHEXT").unwrap_or_default());
    let mut names = vec![name];
    if let Some(a) = apps::alias_for(name) {
        names.push(a);
    }
    for n in names {
        if let Some(p) = apps::find_on_path(n, &path_var, &pathext) {
            return Some(LaunchMethod::Path(p));
        }
    }
    None
}

/// Launch an app by spoken name.
///
/// Order: Start menu shortcuts (user's, then all users'), executables on PATH
/// (`.exe`/`.com` only), `Get-StartApps` entries via `shell:AppsFolder` (Store
/// apps, Settings), then the bare name through `ShellExecuteEx` (App Paths).
/// Names with path separators or shell metacharacters never reach the shell.
pub fn launch_app(name: &str) -> Result<Launched> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(InputError::AppNotFound(String::new()));
    }
    #[cfg(windows)]
    {
        win::allow_foreground_any();
        if let Some(url) = apps::website_url(trimmed) {
            let pid = win::shell_open(std::ffi::OsStr::new(&url))?;
            return Ok(Launched { pid, method: LaunchMethod::Url(url) });
        }
        match find_app(trimmed) {
            Some(LaunchMethod::Shortcut(p)) => {
                let pid = win::shell_open(p.as_os_str())?;
                return Ok(Launched {
                    pid,
                    method: LaunchMethod::Shortcut(p),
                });
            }
            Some(LaunchMethod::Path(p)) => {
                let pid = win::spawn_exe(&p)?;
                return Ok(Launched {
                    pid,
                    method: LaunchMethod::Path(p),
                });
            }
            _ => {}
        }
        if let Some(out) = win::query_start_apps() {
            let entries = apps::parse_start_apps(&out);
            if let Some(app) = apps::best_start_app(trimmed, &entries) {
                let pid = win::open_apps_folder(&app.app_id)?;
                return Ok(Launched {
                    pid,
                    method: LaunchMethod::AppsFolder {
                        name: app.name.clone(),
                        app_id: app.app_id.clone(),
                    },
                });
            }
        }
        if apps::is_plain_program_name(trimmed) {
            let shell_name = apps::alias_for(trimmed).unwrap_or(trimmed);
            if let Ok(pid) = win::shell_open(std::ffi::OsStr::new(shell_name)) {
                return Ok(Launched {
                    pid,
                    method: LaunchMethod::Shell(shell_name.to_string()),
                });
            }
        }
        Err(InputError::AppNotFound(trimmed.to_string()))
    }
    #[cfg(not(windows))]
    {
        Err(InputError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name() {
        assert_eq!(CRATE, "ultron-input");
    }

    #[test]
    fn bad_input_rejected_before_any_os_call() {
        assert_eq!(press(""), Err(InputError::EmptyChord));
        assert_eq!(
            press("ctrl+nope"),
            Err(InputError::UnknownKey("nope".into()))
        );
        assert!(matches!(
            scroll(None, Wheel::Down, 0),
            Err(InputError::InvalidArgument(_))
        ));
        assert_eq!(
            launch_app("   "),
            Err(InputError::AppNotFound(String::new()))
        );
        assert!(find_app("").is_none());
    }

    #[test]
    fn input_tag_is_ultr() {
        assert_eq!(&(INPUT_TAG as u32).to_be_bytes(), b"ULTR");
    }

    #[cfg(windows)]
    #[test]
    fn virtual_desktop_reads_without_input() {
        // Read-only query; sends nothing.
        let d = virtual_desktop().unwrap();
        assert!(d.width > 0 && d.height > 0);
    }

    // ---- Live tests: these drive the real desktop. Never run unattended.
    // Run with: ULTRON_LIVE_TESTS=1 cargo test -p ultron-input -- --ignored

    fn live() -> bool {
        std::env::var("ULTRON_LIVE_TESTS").as_deref() == Ok("1")
    }

    #[test]
    #[ignore = "sends real input; needs ULTRON_LIVE_TESTS=1"]
    fn live_mouse_move_to_centre() {
        if !live() {
            return;
        }
        make_dpi_aware();
        let d = virtual_desktop().unwrap();
        move_to(Point::new(d.left + d.width / 2, d.top + d.height / 2)).unwrap();
    }

    #[test]
    #[ignore = "launches notepad and types into it; needs ULTRON_LIVE_TESTS=1"]
    fn live_launch_notepad_focus_and_type() {
        if !live() {
            return;
        }
        make_dpi_aware();
        let launched = launch_app("notepad").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let hwnd = foreground_window();
        focus_window(hwnd).unwrap();
        type_text("hello from ultron \u{1F600}\nsecond line").unwrap();
        press("ctrl+a").unwrap();
        if let Some(pid) = launched.pid {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .status();
        }
    }
}
