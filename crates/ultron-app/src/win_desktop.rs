//! The real Windows desktop: UI Automation first, real input as the fallback.

use std::time::Duration;

use ultron_brain::{Image, PlanContext};
use ultron_capture::{Backend, Mapping, Target};
use ultron_core::Command;
use ultron_input::{MouseButton, Point, Wheel};
use ultron_ui::{Snapshot, UiError, UiNode, UiReader};

use crate::desktop::{Desktop, WindowInfo};

/// JPEG quality for screenshots sent to the model.
const JPEG_QUALITY: u8 = 80;

pub struct WinDesktop {
    reader: UiReader,
    snapshot: Option<Snapshot>,
    mapping: Option<Mapping>,
    info: WindowInfo,
    max_nodes: usize,
    max_width: u32,
    /// Foreground window when the screen was last read (0 = not read yet).
    observed: isize,
}

impl WinDesktop {
    pub fn new(max_nodes: usize, max_width: u32) -> Result<Self, String> {
        ultron_input::make_dpi_aware();
        let reader = UiReader::new().map_err(|e| e.to_string())?;
        Ok(Self { reader, snapshot: None, mapping: None, info: WindowInfo::default(), max_nodes, max_width, observed: 0 })
    }

    /// Focus a visible window of `app`, or show one hidden in the tray.
    fn bring_forward(&mut self, app: &str) -> Option<&'static str> {
        if self.focus_app(app).is_ok() {
            return Some("focused its window");
        }
        let best = ultron_input::hidden_app_windows()
            .into_iter()
            .map(|(hwnd, pid, title)| {
                let exe = process_name(pid).unwrap_or_default();
                (window_match_score(app, &title, &exe), hwnd)
            })
            .filter(|(score, _)| *score >= 80)
            .max_by_key(|(score, _)| *score)?;
        ultron_input::show_window(best.1).ok().map(|()| "showed it from the tray")
    }

    /// Refuse to type or press keys blind if a different window has come to
    /// the front since the screen was read; the planner re-reads and replans.
    fn ensure_same_window(&self) -> Result<(), String> {
        let now = ultron_input::foreground_window();
        if self.observed != 0 && now != self.observed {
            return Err("a different window is in front now than when the screen was read; \
                        re-read the screen before typing"
                .into());
        }
        Ok(())
    }

    fn snap(&self) -> Result<&Snapshot, String> {
        self.snapshot.as_ref().ok_or_else(|| "no screen read yet".to_owned())
    }

    fn center(&self, id: &str) -> Result<Point, String> {
        let node = self.snap()?.tree.find(id).ok_or_else(|| format!("no element {id}"))?;
        let (x, y) = node.bounds.center();
        Ok(Point::new(x, y))
    }

    fn click_element(&self, id: &str) -> Result<String, String> {
        match self.snap()?.activate(id) {
            Ok(how) => Ok(format!("{how:?}").to_lowercase()),
            Err(UiError::Unsupported(_)) => {
                ultron_input::click(self.center(id)?, MouseButton::Left).map_err(|e| e.to_string())?;
                Ok("clicked".into())
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Executable name (`notepad.exe`) of a process, if it can be read.
pub fn process_name(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: OpenProcess returns an owned handle or an error; the handle is closed below.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: buf outlives the call and len holds its capacity in u16 units.
    let ok = unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
    // SAFETY: handle came from OpenProcess above and is closed exactly once.
    let _ = unsafe { CloseHandle(handle) };
    ok.ok()?;
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit(['\\', '/']).next().map(str::to_owned)
}

/// How well a window (title, exe) matches a spoken app name; higher is better, 0 = no match.
pub fn window_match_score(spoken: &str, title: &str, exe: &str) -> u32 {
    let spoken = spoken.trim().to_lowercase().replace(' ', "");
    if spoken.is_empty() {
        return 0;
    }
    let exe = exe.to_lowercase();
    let exe_stem = exe.strip_suffix(".exe").unwrap_or(&exe).replace(' ', "");
    let title = title.to_lowercase().replace(' ', "");
    if exe_stem == spoken {
        100
    } else if title.ends_with(&spoken) {
        // "Untitled - Notepad", "Inbox - Outlook"
        90
    } else if exe_stem.starts_with(&spoken) || spoken.starts_with(&exe_stem) && exe_stem.len() >= 3 {
        80
    } else if title.contains(&spoken) {
        60
    } else {
        0
    }
}

/// Keys that act system-wide (media and volume), not on the window in front.
fn is_global_key(keys: &str) -> bool {
    let k = keys.trim().to_lowercase();
    k.starts_with("vol")
        || k.starts_with("media")
        || matches!(
            k.as_str(),
            "mute" | "play" | "playpause" | "nexttrack" | "nextsong" | "prevtrack" | "previoustrack" | "prevsong"
                | "previoussong" | "stop"
        )
}

impl Desktop for WinDesktop {
    fn observe(&mut self, screenshot: bool) -> Result<PlanContext, String> {
        self.observed = ultron_input::foreground_window();
        let snap = self.reader.foreground(self.max_nodes).map_err(|e| e.to_string())?;
        let pid = snap.tree.process_id;
        self.info = WindowInfo {
            title: snap.tree.title.clone(),
            process_name: process_name(pid).unwrap_or_default(),
            elevated: ultron_safety::elevation::is_process_elevated_or_unknown(pid),
        };
        let mut ctx = PlanContext::from_tree(&snap.tree).with_process(self.info.process_name.clone());
        self.mapping = None;
        if screenshot {
            let hwnd = ultron_input::foreground_window();
            let shot = ultron_capture::capture(Target::Window(hwnd), Backend::Auto)
                .and_then(|f| f.into_screenshot(self.max_width));
            match shot {
                Ok(shot) => match shot.to_jpeg(JPEG_QUALITY) {
                    Ok(bytes) => {
                        self.mapping = Some(shot.mapping);
                        ctx = ctx.with_screenshot(Image { bytes });
                    }
                    Err(e) => tracing::warn!("screenshot encode: {e}"),
                },
                Err(e) => tracing::warn!("screenshot: {e}"),
            }
        }
        self.snapshot = Some(snap);
        Ok(ctx)
    }

    fn target_node(&self, id: Option<&str>) -> Option<UiNode> {
        let tree = &self.snapshot.as_ref()?.tree;
        match id {
            Some(id) => tree.find(id).cloned(),
            None => tree.iter().into_iter().find(|n| n.focused).cloned(),
        }
    }

    fn window_info(&self) -> WindowInfo {
        self.info.clone()
    }

    fn act(&mut self, cmd: &Command) -> Result<String, String> {
        let input_err = |e: ultron_input::InputError| e.to_string();
        match cmd {
            Command::Open { app } => self.launch(app),
            Command::Click { target } => self.click_element(target),
            Command::Double { target } => {
                ultron_input::double_click(self.center(target)?, MouseButton::Left).map_err(input_err)?;
                Ok("double-clicked".into())
            }
            Command::Type { target, text } => {
                if target.is_none() {
                    self.ensure_same_window()?;
                }
                if let Some(id) = target {
                    if self.snap()?.focus(id).is_err() {
                        ultron_input::click(self.center(id)?, MouseButton::Left).map_err(input_err)?;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                ultron_input::type_text(text).map_err(input_err)?;
                Ok("typed".into())
            }
            Command::Press { keys } => {
                if !is_global_key(keys) {
                    self.ensure_same_window()?;
                }
                ultron_input::press(keys).map_err(input_err)?;
                Ok("pressed".into())
            }
            Command::Scroll { target, dir, amount } => {
                if let Some(id) = target {
                    match self.snap()?.scroll(id, *dir, *amount) {
                        Ok(()) => return Ok("scrolled".into()),
                        Err(UiError::Unsupported(_)) => {
                            let at = self.center(id)?;
                            ultron_input::scroll(Some(at), Wheel::from(*dir), *amount).map_err(input_err)?;
                            return Ok("scrolled".into());
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                }
                ultron_input::scroll(None, Wheel::from(*dir), *amount).map_err(input_err)?;
                Ok("scrolled".into())
            }
            Command::Wait { ms } => {
                std::thread::sleep(Duration::from_millis(*ms));
                Ok(String::new())
            }
            Command::ClickXy { x, y } => {
                let mapping = self.mapping.as_ref().ok_or("no screenshot was sent")?;
                let (sx, sy) = mapping.to_screen(i64::from(*x), i64::from(*y)).ok_or("point is outside the screenshot")?;
                ultron_input::click(Point::new(sx, sy), MouseButton::Left).map_err(input_err)?;
                Ok("clicked".into())
            }
            Command::Say { .. } | Command::Done => Ok(String::new()),
        }
    }

    fn launch(&mut self, app: &str) -> Result<String, String> {
        let before = ultron_input::foreground_window();
        let launched = ultron_input::launch_app(app).map_err(|e| e.to_string())?;
        // Give the new window time to come up and take the foreground, so the
        // next step doesn't land in the window that was in front before.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while ultron_input::foreground_window() == before && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        if ultron_input::foreground_window() == before && !matches!(launched.method, ultron_input::LaunchMethod::Url(_)) {
            // Already running but nothing came up: it's behind other windows or
            // hidden in the tray (Discord, Steam...). Bring it forward.
            if let Some(how) = self.bring_forward(app) {
                tracing::info!(app, how, "app was already running");
            }
        }
        std::thread::sleep(Duration::from_millis(400));
        let what = match &launched.method {
            ultron_input::LaunchMethod::Url(url) => format!("opened {url} in the browser"),
            _ => format!("opened {app}"),
        };
        Ok(if let Some(pid) = launched.pid { format!("{what} (pid {pid})") } else { what })
    }


    fn focus_app(&mut self, app: &str) -> Result<String, String> {
        let windows = self.reader.top_level_windows().map_err(|e| e.to_string())?;
        let best = windows
            .iter()
            .map(|(title, pid, hwnd)| {
                let exe = process_name(*pid).unwrap_or_default();
                (window_match_score(app, title, &exe), title, *hwnd)
            })
            .filter(|(score, _, _)| *score > 0)
            .max_by_key(|(score, _, _)| *score);
        let (_, title, hwnd) = best.ok_or_else(|| format!("no open window matches {app:?}"))?;
        ultron_input::focus_window(hwnd).map_err(|e| e.to_string())?;
        Ok(format!("switched to {title}"))
    }
}

#[cfg(test)]
mod tests {
    use super::window_match_score;

    #[test]
    fn exe_name_wins() {
        assert_eq!(window_match_score("spotify", "Spotify Premium", "Spotify.exe"), 100);
    }

    #[test]
    fn title_suffix_matches_app_name() {
        assert_eq!(window_match_score("notepad", "Untitled - Notepad", "notepad.exe"), 100);
        assert_eq!(window_match_score("outlook", "Inbox - Outlook", "OLK.exe"), 90);
    }

    #[test]
    fn prefixes_and_contains() {
        assert_eq!(window_match_score("chrome", "New Tab - Google Chrome", "chrome.exe"), 100);
        assert!(window_match_score("code", "main.rs - ultron - Visual Studio Code", "Code.exe") >= 90);
        assert_eq!(window_match_score("ultron", "main.rs - ultron - Visual Studio Code", "Code.exe"), 60);
    }

    #[test]
    fn no_match() {
        assert_eq!(window_match_score("spotify", "Untitled - Notepad", "notepad.exe"), 0);
        assert_eq!(window_match_score("  ", "x", "x.exe"), 0);
    }

    #[test]
    fn global_keys_skip_the_window_check() {
        use super::is_global_key;
        for k in ["volumeup", "VolumeDown", "volumemute", "mediaplaypause", "playpause", "nexttrack"] {
            assert!(is_global_key(k), "{k}");
        }
        for k in ["enter", "ctrl+l", "alt+f4", "ctrl+v"] {
            assert!(!is_global_key(k), "{k}");
        }
    }

}
