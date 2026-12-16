//! Turning model-free instant commands into low-level steps.

use ultron_brain::{InstantAction, MediaKey, VolumeChange};

/// Each volume key press moves Windows' volume by 2 points.
const VOLUME_STEP: u32 = 2;
/// Default change for a bare "volume up".
const DEFAULT_VOLUME_CHANGE: u32 = 10;

/// One low-level step of an instant command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Launch (or bring up) an app by spoken name.
    Launch(String),
    /// Bring a running app's window to the front, matched by name.
    Focus(String),
    /// Press a key chord; goes through the safety gate.
    Press(String),
    /// Stop the current run.
    Kill,
}

fn presses(key: &str, n: u32) -> Vec<Step> {
    (0..n).map(|_| Step::Press(key.to_owned())).collect()
}

fn volume_presses(points: u32) -> u32 {
    points.min(100).div_ceil(VOLUME_STEP).max(1)
}

/// Browser executables (lower-case, without `.exe`).
const BROWSERS: &[&str] = &["msedge", "chrome", "firefox", "brave", "opera", "vivaldi", "arc", "iexplore"];

/// Spoken names of those browsers.
const BROWSER_NAMES: &[&str] = &[
    "edge", "microsoft edge", "chrome", "google chrome", "firefox", "mozilla firefox", "brave", "opera", "vivaldi",
    "arc", "browser", "web browser", "internet explorer",
];

/// Keys that close `spoken` once its window is in front. If the window is a
/// browser that matched by its title (the active tab: "close gmail"), close
/// only that tab with Ctrl+W, never the whole browser with all its tabs.
pub fn close_keys(spoken: &str, process_name: &str) -> &'static str {
    let exe = process_name.trim().to_lowercase();
    let exe = exe.strip_suffix(".exe").unwrap_or(&exe);
    let spoken = spoken.trim().to_lowercase();
    if BROWSERS.contains(&exe) && !BROWSER_NAMES.contains(&spoken.as_str()) && spoken != exe {
        "ctrl+w"
    } else {
        "alt+f4"
    }
}

/// Expand an instant action into steps.
pub fn steps(action: &InstantAction) -> Vec<Step> {
    let focus_then = |app: &Option<String>, key: &str| {
        let mut v: Vec<Step> = app.iter().map(|a| Step::Focus(a.clone())).collect();
        v.push(Step::Press(key.to_owned()));
        v
    };
    match action {
        InstantAction::Open { app } => vec![Step::Launch(app.clone())],
        InstantAction::SwitchTo { app } => vec![Step::Focus(app.clone())],
        InstantAction::Close { app } => focus_then(app, "alt+f4"),
        InstantAction::Minimize { app } => focus_then(app, "win+down"),
        InstantAction::Maximize { app } => focus_then(app, "win+up"),
        InstantAction::Volume(VolumeChange::Up(n)) => {
            presses("volumeup", volume_presses(n.unwrap_or(DEFAULT_VOLUME_CHANGE)))
        }
        InstantAction::Volume(VolumeChange::Down(n)) => {
            presses("volumedown", volume_presses(n.unwrap_or(DEFAULT_VOLUME_CHANGE)))
        }
        InstantAction::Volume(VolumeChange::Set(n)) => {
            // Go to zero, then up to the target.
            let mut v = presses("volumedown", 50);
            if *n > 0 {
                v.extend(presses("volumeup", volume_presses(*n)));
            }
            v
        }
        // Windows only has a mute toggle.
        InstantAction::Volume(VolumeChange::Mute | VolumeChange::Unmute) => presses("volumemute", 1),
        InstantAction::Media(key) => presses(
            match key {
                MediaKey::PlayPause => "playpause",
                MediaKey::Next => "nexttrack",
                MediaKey::Previous => "prevtrack",
                MediaKey::Stop => "mediastop",
            },
            1,
        ),
        InstantAction::Kill => vec![Step::Kill],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_launches() {
        assert_eq!(steps(&InstantAction::Open { app: "spotify".into() }), vec![Step::Launch("spotify".into())]);
    }

    #[test]
    fn close_named_app_focuses_first() {
        assert_eq!(
            steps(&InstantAction::Close { app: Some("notepad".into()) }),
            vec![Step::Focus("notepad".into()), Step::Press("alt+f4".into())]
        );
        assert_eq!(steps(&InstantAction::Close { app: None }), vec![Step::Press("alt+f4".into())]);
    }

    #[test]
    fn volume_amounts() {
        assert_eq!(steps(&InstantAction::Volume(VolumeChange::Up(None))).len(), 5);
        assert_eq!(steps(&InstantAction::Volume(VolumeChange::Down(Some(20)))).len(), 10);
        assert_eq!(steps(&InstantAction::Volume(VolumeChange::Up(Some(3)))).len(), 2);
        assert_eq!(steps(&InstantAction::Volume(VolumeChange::Up(Some(500)))).len(), 50);
        assert_eq!(steps(&InstantAction::Volume(VolumeChange::Up(Some(0)))).len(), 1);
    }

    #[test]
    fn volume_set_goes_to_zero_then_up() {
        let s = steps(&InstantAction::Volume(VolumeChange::Set(30)));
        assert_eq!(s.iter().filter(|x| **x == Step::Press("volumedown".into())).count(), 50);
        assert_eq!(s.iter().filter(|x| **x == Step::Press("volumeup".into())).count(), 15);
        assert_eq!(steps(&InstantAction::Volume(VolumeChange::Set(0))).len(), 50);
    }

    #[test]
    fn media_keys_parse_as_chords() {
        for key in [MediaKey::PlayPause, MediaKey::Next, MediaKey::Previous, MediaKey::Stop] {
            for step in steps(&InstantAction::Media(key)) {
                let Step::Press(k) = step else { panic!("expected press") };
                ultron_input::parse_chord(&k).unwrap_or_else(|e| panic!("{k}: {e}"));
            }
        }
    }

    #[test]
    fn every_press_parses() {
        let actions = [
            InstantAction::Close { app: None },
            InstantAction::Minimize { app: None },
            InstantAction::Maximize { app: None },
            InstantAction::Volume(VolumeChange::Mute),
            InstantAction::Volume(VolumeChange::Up(None)),
            InstantAction::Volume(VolumeChange::Down(None)),
        ];
        for a in &actions {
            for s in steps(a) {
                if let Step::Press(k) = s {
                    ultron_input::parse_chord(&k).unwrap_or_else(|e| panic!("{k}: {e}"));
                }
            }
        }
    }

    #[test]
    fn kill() {
        assert_eq!(steps(&InstantAction::Kill), vec![Step::Kill]);
    }

    #[test]
    fn closing_a_site_closes_only_its_tab() {
        assert_eq!(close_keys("gmail", "msedge.exe"), "ctrl+w");
        assert_eq!(close_keys("YouTube", "chrome"), "ctrl+w");
        assert_eq!(close_keys("edge", "msedge.exe"), "alt+f4");
        assert_eq!(close_keys("chrome", "chrome.exe"), "alt+f4");
        assert_eq!(close_keys("browser", "firefox.exe"), "alt+f4");
        assert_eq!(close_keys("notepad", "notepad.exe"), "alt+f4");
        assert_eq!(close_keys("spotify", "Spotify.exe"), "alt+f4");
    }

}
