//! Pure keyboard logic for the low-level hook: push-to-talk, double-Esc and
//! "the user touched the keyboard or mouse" detection. The Win32 hook in
//! `gui` feeds events in and acts on the returned [`HookAction`].

use ultron_safety::DoublePress;

/// Virtual-key codes the hook cares about.
pub mod vk {
    pub const SPACE: u32 = 0x20;
    pub const ESCAPE: u32 = 0x1B;
    pub const CONTROL: u32 = 0x11;
    pub const LCONTROL: u32 = 0xA2;
    pub const RCONTROL: u32 = 0xA3;
}

/// A keyboard or mouse event as the hook saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    KeyDown(u32),
    KeyUp(u32),
    /// Click or wheel.
    Mouse,
}

/// What the hook should do with an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookAction {
    /// Let it through.
    Pass,
    /// Swallow it (push-to-talk keys).
    Swallow,
    /// Start recording, and swallow.
    StartTalking,
    /// Stop recording and transcribe, and swallow.
    StopTalking,
    /// Stop the current run; let the event through.
    Kill,
}

/// Hook state. `running` is whether a request is being carried out.
#[derive(Debug)]
pub struct HotkeyState {
    ctrl_down: bool,
    talking: bool,
    esc: DoublePress,
}

impl HotkeyState {
    pub fn new(double_press_ms: u64) -> Self {
        Self { ctrl_down: false, talking: false, esc: DoublePress::new(double_press_ms) }
    }

    pub fn is_talking(&self) -> bool {
        self.talking
    }

    /// Handle one event from the user (events Ultron injected must be filtered out before).
    pub fn on_event(&mut self, ev: InputEvent, now_ms: u64, running: bool) -> HookAction {
        match ev {
            InputEvent::KeyDown(k) if is_ctrl(k) => {
                self.ctrl_down = true;
                HookAction::Pass
            }
            InputEvent::KeyUp(k) if is_ctrl(k) => {
                self.ctrl_down = false;
                // Releasing Ctrl first also ends push-to-talk.
                if self.talking {
                    self.talking = false;
                    return HookAction::StopTalking;
                }
                HookAction::Pass
            }
            InputEvent::KeyDown(vk::SPACE) if self.talking => HookAction::Swallow, // auto-repeat
            InputEvent::KeyDown(vk::SPACE) if self.ctrl_down => {
                self.talking = true;
                HookAction::StartTalking
            }
            InputEvent::KeyUp(vk::SPACE) if self.talking => {
                self.talking = false;
                HookAction::StopTalking
            }
            InputEvent::KeyDown(vk::ESCAPE) => {
                if self.esc.press(now_ms) || running {
                    // While running a single Esc stops too; double Esc always does.
                    HookAction::Kill
                } else {
                    HookAction::Pass
                }
            }
            InputEvent::KeyDown(_) | InputEvent::Mouse if running => HookAction::Kill,
            _ => HookAction::Pass,
        }
    }
}

fn is_ctrl(k: u32) -> bool {
    matches!(k, vk::CONTROL | vk::LCONTROL | vk::RCONTROL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use InputEvent::*;

    #[test]
    fn ctrl_space_push_to_talk() {
        let mut s = HotkeyState::new(500);
        assert_eq!(s.on_event(KeyDown(vk::LCONTROL), 0, false), HookAction::Pass);
        assert_eq!(s.on_event(KeyDown(vk::SPACE), 10, false), HookAction::StartTalking);
        assert!(s.is_talking());
        assert_eq!(s.on_event(KeyDown(vk::SPACE), 40, false), HookAction::Swallow);
        assert_eq!(s.on_event(KeyUp(vk::SPACE), 900, false), HookAction::StopTalking);
        assert!(!s.is_talking());
        assert_eq!(s.on_event(KeyUp(vk::LCONTROL), 950, false), HookAction::Pass);
    }

    #[test]
    fn releasing_ctrl_first_stops_talking() {
        let mut s = HotkeyState::new(500);
        s.on_event(KeyDown(vk::RCONTROL), 0, false);
        s.on_event(KeyDown(vk::SPACE), 5, false);
        assert_eq!(s.on_event(KeyUp(vk::RCONTROL), 500, false), HookAction::StopTalking);
        // The space release afterwards is a plain key-up.
        assert_eq!(s.on_event(KeyUp(vk::SPACE), 510, false), HookAction::Pass);
    }

    #[test]
    fn plain_space_passes() {
        let mut s = HotkeyState::new(500);
        assert_eq!(s.on_event(KeyDown(vk::SPACE), 0, false), HookAction::Pass);
        assert_eq!(s.on_event(KeyUp(vk::SPACE), 5, false), HookAction::Pass);
    }

    #[test]
    fn double_escape_kills_when_idle() {
        let mut s = HotkeyState::new(500);
        assert_eq!(s.on_event(KeyDown(vk::ESCAPE), 0, false), HookAction::Pass);
        assert_eq!(s.on_event(KeyDown(vk::ESCAPE), 300, false), HookAction::Kill);
    }

    #[test]
    fn slow_double_escape_does_not_kill_when_idle() {
        let mut s = HotkeyState::new(500);
        s.on_event(KeyDown(vk::ESCAPE), 0, false);
        assert_eq!(s.on_event(KeyDown(vk::ESCAPE), 2000, false), HookAction::Pass);
    }

    #[test]
    fn any_user_input_stops_a_run() {
        let mut s = HotkeyState::new(500);
        assert_eq!(s.on_event(KeyDown(0x41), 0, true), HookAction::Kill);
        assert_eq!(s.on_event(Mouse, 0, true), HookAction::Kill);
        assert_eq!(s.on_event(KeyDown(vk::ESCAPE), 0, true), HookAction::Kill);
        assert_eq!(s.on_event(KeyDown(0x41), 0, false), HookAction::Pass);
        assert_eq!(s.on_event(Mouse, 0, false), HookAction::Pass);
    }

    #[test]
    fn push_to_talk_still_works_while_running() {
        let mut s = HotkeyState::new(500);
        // Ctrl alone doesn't stop a run (it starts push-to-talk).
        assert_eq!(s.on_event(KeyDown(vk::LCONTROL), 0, true), HookAction::Pass);
        assert_eq!(s.on_event(KeyDown(vk::SPACE), 5, true), HookAction::StartTalking);
    }
}
