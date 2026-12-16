//! Mouse event plans: the `MOUSEINPUT` records (flags, dx, dy, data) for moves,
//! clicks and wheel scrolls, built without touching Win32 so they can be tested.

use crate::coords::{normalize_point, wheel_delta, Point, Rect, Wheel};
use crate::error::Result;

/// `MOUSEEVENTF_*` flag values.
pub mod flags {
    pub const MOVE: u32 = 0x0001;
    pub const LEFTDOWN: u32 = 0x0002;
    pub const LEFTUP: u32 = 0x0004;
    pub const RIGHTDOWN: u32 = 0x0008;
    pub const RIGHTUP: u32 = 0x0010;
    pub const MIDDLEDOWN: u32 = 0x0020;
    pub const MIDDLEUP: u32 = 0x0040;
    pub const WHEEL: u32 = 0x0800;
    pub const HWHEEL: u32 = 0x1000;
    pub const VIRTUALDESK: u32 = 0x4000;
    pub const ABSOLUTE: u32 = 0x8000;
}

/// Which mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

impl MouseButton {
    /// `(down, up)` flags for the button.
    pub fn flags(self) -> (u32, u32) {
        match self {
            MouseButton::Left => (flags::LEFTDOWN, flags::LEFTUP),
            MouseButton::Right => (flags::RIGHTDOWN, flags::RIGHTUP),
            MouseButton::Middle => (flags::MIDDLEDOWN, flags::MIDDLEUP),
        }
    }
}

/// One `MOUSEINPUT` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    pub flags: u32,
    pub dx: i32,
    pub dy: i32,
    /// `mouseData`: wheel delta (as two's complement) or 0.
    pub data: i32,
}

/// Absolute move to a physical screen point on the virtual desktop.
pub fn move_event(p: Point, desktop: Rect) -> Result<MouseEvent> {
    let (dx, dy) = normalize_point(p, desktop)?;
    Ok(MouseEvent {
        flags: flags::MOVE | flags::ABSOLUTE | flags::VIRTUALDESK,
        dx,
        dy,
        data: 0,
    })
}

/// Button press or release at the current position.
pub fn button_event(button: MouseButton, up: bool) -> MouseEvent {
    let (down_f, up_f) = button.flags();
    MouseEvent {
        flags: if up { up_f } else { down_f },
        dx: 0,
        dy: 0,
        data: 0,
    }
}

/// Move to `p` then click `count` times (1 = click, 2 = double click).
pub fn click_events(
    p: Point,
    desktop: Rect,
    button: MouseButton,
    count: u32,
) -> Result<Vec<MouseEvent>> {
    let mut out = vec![move_event(p, desktop)?];
    for _ in 0..count.clamp(1, 3) {
        out.push(button_event(button, false));
        out.push(button_event(button, true));
    }
    Ok(out)
}

/// Wheel scroll by `notches` in `dir` at the current position.
pub fn wheel_event(dir: Wheel, notches: u32) -> MouseEvent {
    let (horizontal, data) = wheel_delta(dir, notches);
    MouseEvent {
        flags: if horizontal {
            flags::HWHEEL
        } else {
            flags::WHEEL
        },
        dx: 0,
        dy: 0,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESK: Rect = Rect::new(0, 0, 1920, 1080);

    #[test]
    fn move_is_absolute_virtual_desk() {
        let e = move_event(Point::new(0, 0), DESK).unwrap();
        assert_eq!(e.flags, 0x0001 | 0x8000 | 0x4000);
        assert_eq!((e.dx, e.dy), (0, 0));
    }

    #[test]
    fn click_sequences() {
        let ev = click_events(Point::new(10, 10), DESK, MouseButton::Right, 1).unwrap();
        assert_eq!(ev.len(), 3);
        assert_eq!(ev[1].flags, flags::RIGHTDOWN);
        assert_eq!(ev[2].flags, flags::RIGHTUP);
        let ev = click_events(Point::new(10, 10), DESK, MouseButton::Left, 2).unwrap();
        let fl: Vec<u32> = ev.iter().skip(1).map(|e| e.flags).collect();
        assert_eq!(
            fl,
            vec![
                flags::LEFTDOWN,
                flags::LEFTUP,
                flags::LEFTDOWN,
                flags::LEFTUP
            ]
        );
        let ev = click_events(Point::new(1, 1), DESK, MouseButton::Middle, 0).unwrap();
        assert_eq!(ev[1].flags, flags::MIDDLEDOWN);
    }

    #[test]
    fn wheel_events() {
        let e = wheel_event(Wheel::Down, 3);
        assert_eq!((e.flags, e.data), (flags::WHEEL, -360));
        let e = wheel_event(Wheel::Right, 1);
        assert_eq!((e.flags, e.data), (flags::HWHEEL, 120));
        // mouseData is a DWORD; negative deltas must survive the cast.
        assert_eq!(wheel_event(Wheel::Down, 1).data as u32, 0xFFFF_FF88);
    }
}
