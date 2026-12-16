//! Coordinate math: virtual-desktop normalization for `SendInput`, DPI scaling,
//! screenshot-to-screen mapping, wheel deltas and drag paths.
//!
//! Screen coordinates in this crate are *physical* pixels on the virtual
//! desktop (what a per-monitor DPI aware process sees). Call
//! [`crate::make_dpi_aware`] at startup so Windows reports them that way.

use crate::error::{InputError, Result};

/// The normalized coordinate range `SendInput` uses with `MOUSEEVENTF_ABSOLUTE`.
pub const ABSOLUTE_MAX: i32 = 65_535;
/// The DPI at 100 % scaling.
pub const BASE_DPI: u32 = 96;
/// One wheel notch (`WHEEL_DELTA`).
pub const WHEEL_DELTA: i32 = 120;

/// A screen point in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Point { x, y }
    }
}

/// A rectangle given by its top-left corner and size, in physical pixels.
/// Used for the virtual desktop (which can start at negative coordinates
/// when a monitor sits left of or above the primary one).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Rect {
            left,
            top,
            width,
            height,
        }
    }

    /// True if the point lies inside (right and bottom edges excluded).
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.left
            && p.y >= self.top
            && (p.x as i64) < self.left as i64 + self.width as i64
            && (p.y as i64) < self.top as i64 + self.height as i64
    }

    /// Clamp a point to lie inside the rectangle.
    pub fn clamp(&self, p: Point) -> Point {
        let max_x = self.left.saturating_add(self.width.max(1) - 1);
        let max_y = self.top.saturating_add(self.height.max(1) - 1);
        Point::new(p.x.clamp(self.left, max_x), p.y.clamp(self.top, max_y))
    }
}

/// Map one axis from pixels to the 0..=65535 range.
///
/// Windows converts back with `pixel = origin + floor(n * size / 65536)`, so
/// this rounds up: `ceil(offset * 65536 / size)`. That makes the round trip
/// land on exactly the requested pixel for any size up to 65536.
pub fn normalize_axis(value: i32, origin: i32, size: i32) -> Result<i32> {
    if size <= 0 {
        return Err(InputError::InvalidArgument(format!("screen size {size}")));
    }
    let offset = (value as i64 - origin as i64).clamp(0, size as i64 - 1);
    let n = (offset * 65_536 + size as i64 - 1) / size as i64;
    Ok(n.min(ABSOLUTE_MAX as i64) as i32)
}

/// The pixel Windows will move to for a normalized value (inverse of
/// [`normalize_axis`]); used to test the mapping.
pub fn denormalize_axis(n: i32, origin: i32, size: i32) -> i32 {
    (origin as i64 + (n as i64 * size as i64) / 65_536) as i32
}

/// Normalize a physical screen point for `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`.
/// Points outside the desktop are clamped to its edge.
pub fn normalize_point(p: Point, desktop: Rect) -> Result<(i32, i32)> {
    Ok((
        normalize_axis(p.x, desktop.left, desktop.width)?,
        normalize_axis(p.y, desktop.top, desktop.height)?,
    ))
}

/// Scale a logical (96-DPI) length to physical pixels at `dpi`, rounding to nearest.
pub fn logical_to_physical(v: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { BASE_DPI } else { dpi };
    ((v as i64 * dpi as i64 + if v >= 0 { 48 } else { -48 }) / BASE_DPI as i64) as i32
}

/// Scale a physical length at `dpi` back to logical (96-DPI) pixels, rounding to nearest.
pub fn physical_to_logical(v: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { BASE_DPI } else { dpi } as i64;
    let half = dpi / 2;
    ((v as i64 * BASE_DPI as i64 + if v >= 0 { half } else { -half }) / dpi) as i32
}

/// Scale factor in percent for a DPI (96 -> 100, 144 -> 150).
pub fn scale_percent(dpi: u32) -> u32 {
    (dpi * 100 + BASE_DPI / 2) / BASE_DPI
}

/// Map a point in a (possibly downscaled) screenshot of `area` back to physical
/// screen pixels. `shot_w`/`shot_h` are the screenshot's size in pixels.
pub fn screenshot_to_screen(x: u32, y: u32, shot_w: u32, shot_h: u32, area: Rect) -> Result<Point> {
    if shot_w == 0 || shot_h == 0 || area.width <= 0 || area.height <= 0 {
        return Err(InputError::InvalidArgument(
            "empty screenshot or area".into(),
        ));
    }
    if x >= shot_w || y >= shot_h {
        return Err(InputError::InvalidArgument(format!(
            "point ({x},{y}) outside {shot_w}x{shot_h} screenshot"
        )));
    }
    // Use the centre of the screenshot pixel so downscaled clicks land mid-cell.
    let sx = ((2 * x as i64 + 1) * area.width as i64) / (2 * shot_w as i64);
    let sy = ((2 * y as i64 + 1) * area.height as i64) / (2 * shot_h as i64);
    Ok(Point::new(area.left + sx as i32, area.top + sy as i32))
}

/// Scroll direction for the mouse wheel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wheel {
    Up,
    Down,
    Left,
    Right,
}

impl From<ultron_core::ScrollDir> for Wheel {
    fn from(d: ultron_core::ScrollDir) -> Self {
        match d {
            ultron_core::ScrollDir::Up => Wheel::Up,
            ultron_core::ScrollDir::Down => Wheel::Down,
            ultron_core::ScrollDir::Left => Wheel::Left,
            ultron_core::ScrollDir::Right => Wheel::Right,
        }
    }
}

/// `(horizontal, mouseData)` for scrolling `notches` wheel clicks.
/// Up and right are positive, down and left negative.
pub fn wheel_delta(dir: Wheel, notches: u32) -> (bool, i32) {
    let amount = (notches.min(1_000) as i32) * WHEEL_DELTA;
    match dir {
        Wheel::Up => (false, amount),
        Wheel::Down => (false, -amount),
        Wheel::Right => (true, amount),
        Wheel::Left => (true, -amount),
    }
}

/// Intermediate points for a drag from `from` to `to` in `steps` moves
/// (excluding `from`, ending exactly at `to`).
pub fn drag_path(from: Point, to: Point, steps: u32) -> Vec<Point> {
    let steps = steps.max(1) as i64;
    (1..=steps)
        .map(|i| {
            let x = from.x as i64 + (to.x as i64 - from.x as i64) * i / steps;
            let y = from.y as i64 + (to.y as i64 - from.y as i64) * i / steps;
            Point::new(x as i32, y as i32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_of_single_monitor() {
        let d = Rect::new(0, 0, 1920, 1080);
        assert_eq!(normalize_point(Point::new(0, 0), d).unwrap(), (0, 0));
        let (x, y) = normalize_point(Point::new(1919, 1079), d).unwrap();
        assert!(x <= ABSOLUTE_MAX && y <= ABSOLUTE_MAX);
        assert_eq!(denormalize_axis(x, 0, 1920), 1919);
        assert_eq!(denormalize_axis(y, 0, 1080), 1079);
    }

    #[test]
    fn round_trip_every_pixel_common_sizes() {
        for size in [800, 1080, 1366, 1440, 1920, 2160, 2560, 3840, 5120, 7680] {
            for v in 0..size {
                let n = normalize_axis(v, 0, size).unwrap();
                assert!((0..=ABSOLUTE_MAX).contains(&n));
                assert_eq!(denormalize_axis(n, 0, size), v, "size {size} pixel {v}");
            }
        }
    }

    #[test]
    fn negative_origin_multi_monitor() {
        // Second monitor left of the primary: desktop spans -1920..1920.
        let d = Rect::new(-1920, 0, 3840, 1080);
        let (x, _) = normalize_point(Point::new(-1920, 0), d).unwrap();
        assert_eq!(x, 0);
        let (x, _) = normalize_point(Point::new(0, 0), d).unwrap();
        assert_eq!(denormalize_axis(x, -1920, 3840), 0);
        let (x, _) = normalize_point(Point::new(100, 0), d).unwrap();
        assert_eq!(denormalize_axis(x, -1920, 3840), 100);
    }

    #[test]
    fn out_of_range_clamped() {
        let d = Rect::new(0, 0, 1920, 1080);
        assert_eq!(normalize_point(Point::new(-50, -50), d).unwrap(), (0, 0));
        let (x, y) = normalize_point(Point::new(99_999, 99_999), d).unwrap();
        assert_eq!(denormalize_axis(x, 0, 1920), 1919);
        assert_eq!(denormalize_axis(y, 0, 1080), 1079);
    }

    #[test]
    fn zero_size_rejected() {
        assert!(normalize_axis(0, 0, 0).is_err());
        assert!(normalize_point(Point::new(0, 0), Rect::new(0, 0, 0, 10)).is_err());
    }

    #[test]
    fn dpi_scaling() {
        assert_eq!(logical_to_physical(100, 96), 100);
        assert_eq!(logical_to_physical(100, 144), 150);
        assert_eq!(logical_to_physical(100, 120), 125);
        assert_eq!(logical_to_physical(1280, 192), 2560);
        assert_eq!(logical_to_physical(-100, 144), -150);
        assert_eq!(physical_to_logical(150, 144), 100);
        assert_eq!(physical_to_logical(2560, 192), 1280);
        assert_eq!(physical_to_logical(-150, 144), -100);
        assert_eq!(logical_to_physical(10, 0), 10);
        assert_eq!(scale_percent(96), 100);
        assert_eq!(scale_percent(120), 125);
        assert_eq!(scale_percent(144), 150);
    }

    #[test]
    fn dpi_round_trip_stays_within_a_pixel() {
        for dpi in [96, 120, 144, 168, 192] {
            for v in [0, 1, 7, 333, 1279, 1919] {
                let back = physical_to_logical(logical_to_physical(v, dpi), dpi);
                assert_eq!(back, v, "dpi {dpi} v {v}");
            }
        }
    }

    #[test]
    fn scaled_desktop_normalization() {
        // 1920x1080 logical at 150 % is 2880x1620 physical.
        let d = Rect::new(
            0,
            0,
            logical_to_physical(1920, 144),
            logical_to_physical(1080, 144),
        );
        assert_eq!(d.width, 2880);
        let p = Point::new(logical_to_physical(960, 144), logical_to_physical(540, 144));
        let (x, y) = normalize_point(p, d).unwrap();
        assert_eq!(denormalize_axis(x, 0, d.width), 1440);
        assert_eq!(denormalize_axis(y, 0, d.height), 810);
        // Centre of the screen is about half of 65536 either way.
        assert!((x - 32_768).abs() <= 1 && (y - 32_768).abs() <= 1);
    }

    #[test]
    fn screenshot_mapping() {
        // 2560x1440 monitor captured at 1280x720.
        let area = Rect::new(0, 0, 2560, 1440);
        assert_eq!(
            screenshot_to_screen(0, 0, 1280, 720, area).unwrap(),
            Point::new(1, 1)
        );
        assert_eq!(
            screenshot_to_screen(640, 360, 1280, 720, area).unwrap(),
            Point::new(1281, 721)
        );
        assert_eq!(
            screenshot_to_screen(1279, 719, 1280, 720, area).unwrap(),
            Point::new(2559, 1439)
        );
        // Same size: identity.
        let area = Rect::new(100, 50, 800, 600);
        assert_eq!(
            screenshot_to_screen(10, 20, 800, 600, area).unwrap(),
            Point::new(110, 70)
        );
        assert!(screenshot_to_screen(800, 0, 800, 600, area).is_err());
        assert!(screenshot_to_screen(0, 0, 0, 600, area).is_err());
    }

    #[test]
    fn wheel_signs() {
        assert_eq!(wheel_delta(Wheel::Up, 3), (false, 360));
        assert_eq!(wheel_delta(Wheel::Down, 1), (false, -120));
        assert_eq!(wheel_delta(Wheel::Right, 2), (true, 240));
        assert_eq!(wheel_delta(Wheel::Left, 2), (true, -240));
        assert_eq!(Wheel::from(ultron_core::ScrollDir::Left), Wheel::Left);
    }

    #[test]
    fn drag_path_ends_at_target() {
        let path = drag_path(Point::new(0, 0), Point::new(100, -50), 4);
        assert_eq!(path.len(), 4);
        assert_eq!(path[0], Point::new(25, -12));
        assert_eq!(*path.last().unwrap(), Point::new(100, -50));
        assert_eq!(
            drag_path(Point::new(5, 5), Point::new(9, 9), 0),
            vec![Point::new(9, 9)]
        );
    }

    #[test]
    fn rect_contains_and_clamp() {
        let r = Rect::new(-10, -10, 20, 20);
        assert!(r.contains(Point::new(-10, -10)));
        assert!(r.contains(Point::new(9, 9)));
        assert!(!r.contains(Point::new(10, 0)));
        assert_eq!(r.clamp(Point::new(50, -50)), Point::new(9, -10));
    }
}
