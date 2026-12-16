//! What the low-level hook does with an event. The hook is only installed
//! while you're holding Ctrl+Space or while a request is running, so Ultron
//! watches no input at all when idle (other tools such as the Snipping Tool
//! are unaffected). Push-to-talk itself is a normal registered hotkey.

/// Virtual-key codes the hook cares about.
pub mod vk {
    pub const SPACE: u32 = 0x20;
    pub const ESCAPE: u32 = 0x1B;
    pub const SHIFT: u32 = 0x10;
    pub const CONTROL: u32 = 0x11;
    pub const MENU: u32 = 0x12;
    pub const LSHIFT: u32 = 0xA0;
    pub const RSHIFT: u32 = 0xA1;
    pub const LCONTROL: u32 = 0xA2;
    pub const RCONTROL: u32 = 0xA3;
    pub const LMENU: u32 = 0xA4;
    pub const RMENU: u32 = 0xA5;
    pub const LWIN: u32 = 0x5B;
    pub const RWIN: u32 = 0x5C;
}

/// A keyboard or mouse event from the user (Ultron's own input is filtered out first).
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
    /// Swallow it (Space auto-repeat while push-to-talk is held).
    Swallow,
    /// Stop the current run; let the event through.
    Kill,
}

fn is_modifier(k: u32) -> bool {
    use vk::*;
    matches!(k, SHIFT | CONTROL | MENU | LSHIFT | RSHIFT | LCONTROL | RCONTROL | LMENU | RMENU | LWIN | RWIN)
}

/// Decide what to do with one user event.
///
/// - While push-to-talk is held, Space is swallowed so auto-repeat doesn't type spaces.
/// - While a request runs, Esc, any non-modifier key, a click or the wheel stops it.
/// - Everything else passes untouched.
pub fn action(ev: InputEvent, talking: bool, running: bool) -> HookAction {
    match ev {
        InputEvent::KeyDown(vk::SPACE) | InputEvent::KeyUp(vk::SPACE) if talking => HookAction::Swallow,
        InputEvent::KeyDown(k) if running && !is_modifier(k) => HookAction::Kill,
        InputEvent::Mouse if running => HookAction::Kill,
        _ => HookAction::Pass,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InputEvent::*;

    #[test]
    fn space_is_swallowed_while_talking() {
        assert_eq!(action(KeyDown(vk::SPACE), true, false), HookAction::Swallow);
        assert_eq!(action(KeyUp(vk::SPACE), true, false), HookAction::Swallow);
        assert_eq!(action(KeyDown(0x41), true, false), HookAction::Pass);
    }

    #[test]
    fn idle_passes_everything() {
        for ev in [KeyDown(vk::SPACE), KeyDown(vk::ESCAPE), KeyDown(0x53), KeyUp(0x53), Mouse] {
            assert_eq!(action(ev, false, false), HookAction::Pass, "{ev:?}");
        }
    }

    #[test]
    fn user_input_stops_a_run() {
        assert_eq!(action(KeyDown(vk::ESCAPE), false, true), HookAction::Kill);
        assert_eq!(action(KeyDown(0x41), false, true), HookAction::Kill);
        assert_eq!(action(Mouse, false, true), HookAction::Kill);
    }

    #[test]
    fn modifiers_and_key_ups_do_not_stop_a_run() {
        for k in [vk::LCONTROL, vk::RCONTROL, vk::LSHIFT, vk::LMENU, vk::LWIN, vk::CONTROL] {
            assert_eq!(action(KeyDown(k), false, true), HookAction::Pass, "{k:#x}");
        }
        assert_eq!(action(KeyUp(0x41), false, true), HookAction::Pass);
    }
}
