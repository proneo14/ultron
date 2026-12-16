//! Frames, downscaling and screenshot <-> screen coordinate mapping.

use image::RgbaImage;

use crate::{CaptureError, Result};

/// Default maximum screenshot width sent to the model.
pub const DEFAULT_MAX_WIDTH: u32 = 1280;

/// What to capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The primary monitor.
    PrimaryMonitor,
    /// A monitor by index, in the order returned by [`crate::monitors`].
    Monitor(usize),
    /// A single top-level window, by its HWND value.
    Window(isize),
}

/// Which capture API to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backend {
    /// Windows.Graphics.Capture, falling back to GDI if it fails.
    #[default]
    Auto,
    /// Windows.Graphics.Capture only.
    Wgc,
    /// GDI BitBlt (monitors) / PrintWindow (windows) only.
    Gdi,
}

/// One monitor, in physical pixels on the virtual desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    /// Index usable with [`Target::Monitor`].
    pub index: usize,
    /// Left edge (may be negative on multi-monitor setups).
    pub x: i32,
    /// Top edge (may be negative).
    pub y: i32,
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
    /// DPI scale (1.0 = 96 DPI, 1.5 = 144 DPI).
    pub dpi_scale: f32,
    /// Whether this is the primary monitor.
    pub primary: bool,
}

/// A captured frame at full (physical pixel) resolution.
#[derive(Debug, Clone)]
pub struct Frame {
    /// RGBA pixels; its size is the captured area in physical pixels.
    pub image: RgbaImage,
    /// Screen x of the frame's top-left pixel (virtual desktop coordinates).
    pub origin_x: i32,
    /// Screen y of the frame's top-left pixel.
    pub origin_y: i32,
    /// DPI scale of the monitor the frame is on (1.0 = 96 DPI).
    pub dpi_scale: f32,
    /// Which backend produced it ([`Backend::Wgc`] or [`Backend::Gdi`]).
    pub backend: Backend,
}

impl Frame {
    /// Width in physical pixels.
    pub fn width(&self) -> u32 {
        self.image.width()
    }

    /// Height in physical pixels.
    pub fn height(&self) -> u32 {
        self.image.height()
    }

    /// Downscale to at most `max_width` pixels wide (aspect ratio kept; never
    /// upscales) and return the screenshot with its coordinate mapping.
    pub fn downscale(&self, max_width: u32) -> Result<Screenshot> {
        let (iw, ih) = scaled_size(self.width(), self.height(), max_width)?;
        let image = if (iw, ih) == (self.width(), self.height()) {
            self.image.clone()
        } else {
            image::imageops::thumbnail(&self.image, iw, ih)
        };
        self.wrap(image)
    }

    /// Like [`Frame::downscale`] but consumes the frame, avoiding a copy when
    /// it is already small enough.
    pub fn into_screenshot(self, max_width: u32) -> Result<Screenshot> {
        let (iw, ih) = scaled_size(self.width(), self.height(), max_width)?;
        if (iw, ih) == (self.width(), self.height()) {
            let mapping = Mapping::new(self.origin_x, self.origin_y, iw, ih, iw, ih)?;
            return Ok(Screenshot {
                image: self.image,
                mapping,
                dpi_scale: self.dpi_scale,
            });
        }
        self.downscale(max_width)
    }

    fn wrap(&self, image: RgbaImage) -> Result<Screenshot> {
        let mapping = Mapping::new(
            self.origin_x,
            self.origin_y,
            self.width(),
            self.height(),
            image.width(),
            image.height(),
        )?;
        Ok(Screenshot {
            image,
            mapping,
            dpi_scale: self.dpi_scale,
        })
    }
}

/// Size after fitting `w`x`h` into `max_width` (aspect kept, no upscale).
pub(crate) fn scaled_size(w: u32, h: u32, max_width: u32) -> Result<(u32, u32)> {
    if w == 0 || h == 0 {
        return Err(CaptureError::InvalidArgument("frame has zero size"));
    }
    if max_width == 0 {
        return Err(CaptureError::InvalidArgument("max_width is zero"));
    }
    if w <= max_width {
        return Ok((w, h));
    }
    let nh = (u64::from(h) * u64::from(max_width) + u64::from(w) / 2) / u64::from(w);
    let nh = u32::try_from(nh.max(1)).unwrap_or(u32::MAX);
    Ok((max_width, nh))
}

/// A (possibly downscaled) screenshot ready to send to the model.
#[derive(Debug, Clone)]
pub struct Screenshot {
    /// RGBA pixels, at most `max_width` wide.
    pub image: RgbaImage,
    /// Maps screenshot pixels to screen pixels and back.
    pub mapping: Mapping,
    /// DPI scale of the source monitor.
    pub dpi_scale: f32,
}

impl Screenshot {
    /// JPEG-encode (quality 1..=100).
    pub fn to_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        crate::encode_jpeg(&self.image, quality)
    }

    /// PNG-encode.
    pub fn to_png(&self) -> Result<Vec<u8>> {
        crate::encode_png(&self.image)
    }

    /// JPEG-encode and base64 it (the form Ollama's `images` field wants).
    pub fn to_jpeg_base64(&self, quality: u8) -> Result<String> {
        Ok(crate::to_base64(&self.to_jpeg(quality)?))
    }

    /// Map a screenshot pixel to a screen pixel. See [`Mapping::to_screen`].
    pub fn to_screen(&self, x: i64, y: i64) -> Option<(i32, i32)> {
        self.mapping.to_screen(x, y)
    }

    /// Map a screen pixel to a screenshot pixel. See [`Mapping::to_image`].
    pub fn to_image(&self, x: i32, y: i32) -> Option<(u32, u32)> {
        self.mapping.to_image(x, y)
    }
}

/// Linear mapping between a screen rectangle (physical pixels, virtual
/// desktop coordinates, origin may be negative) and an image of possibly
/// different size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mapping {
    origin_x: i32,
    origin_y: i32,
    screen_width: u32,
    screen_height: u32,
    image_width: u32,
    image_height: u32,
}

impl Mapping {
    /// Build a mapping. All sizes must be non-zero.
    pub fn new(
        origin_x: i32,
        origin_y: i32,
        screen_width: u32,
        screen_height: u32,
        image_width: u32,
        image_height: u32,
    ) -> Result<Self> {
        if screen_width == 0 || screen_height == 0 || image_width == 0 || image_height == 0 {
            return Err(CaptureError::InvalidArgument(
                "mapping sizes must be non-zero",
            ));
        }
        Ok(Self {
            origin_x,
            origin_y,
            screen_width,
            screen_height,
            image_width,
            image_height,
        })
    }

    /// Screen origin (top-left) of the mapped area.
    pub fn origin(&self) -> (i32, i32) {
        (self.origin_x, self.origin_y)
    }

    /// Screen size of the mapped area, physical pixels.
    pub fn screen_size(&self) -> (u32, u32) {
        (self.screen_width, self.screen_height)
    }

    /// Image size.
    pub fn image_size(&self) -> (u32, u32) {
        (self.image_width, self.image_height)
    }

    /// Image pixels per screen pixel, horizontally (<= 1 when downscaled).
    pub fn scale_x(&self) -> f64 {
        f64::from(self.image_width) / f64::from(self.screen_width)
    }

    /// Image pixels per screen pixel, vertically.
    pub fn scale_y(&self) -> f64 {
        f64::from(self.image_height) / f64::from(self.screen_height)
    }

    /// Map image pixel `(x, y)` to the screen pixel at the centre of the area
    /// it covers. `None` if the point is outside the image.
    pub fn to_screen(&self, x: i64, y: i64) -> Option<(i32, i32)> {
        let sx = axis_to_screen(x, self.image_width, self.screen_width)?;
        let sy = axis_to_screen(y, self.image_height, self.screen_height)?;
        let sx = i64::from(self.origin_x) + sx;
        let sy = i64::from(self.origin_y) + sy;
        Some((i32::try_from(sx).ok()?, i32::try_from(sy).ok()?))
    }

    /// Map screen pixel `(x, y)` to the image pixel containing it. `None` if
    /// the point is outside the mapped screen area.
    pub fn to_image(&self, x: i32, y: i32) -> Option<(u32, u32)> {
        let dx = i64::from(x) - i64::from(self.origin_x);
        let dy = i64::from(y) - i64::from(self.origin_y);
        let ix = axis_to_image(dx, self.screen_width, self.image_width)?;
        let iy = axis_to_image(dy, self.screen_height, self.image_height)?;
        Some((ix, iy))
    }
}

/// Screen pixel for image pixel `p`: the middle of the screen pixels that map
/// back to `p` (so `to_image(to_screen(p)) == p` when downscaled), or the
/// pixel under its centre when the image is upscaled.
fn axis_to_screen(p: i64, image: u32, screen: u32) -> Option<i64> {
    if p < 0 || p >= i64::from(image) {
        return None;
    }
    let (i, s) = (i64::from(image), i64::from(screen));
    let lo = (p * s + i - 1) / i; // ceil(p * s / i)
    let hi = ((p + 1) * s + i - 1) / i - 1; // ceil((p + 1) * s / i) - 1
    if hi >= lo {
        Some((lo + hi) / 2)
    } else {
        Some(((2 * p + 1) * s) / (2 * i))
    }
}

/// Image pixel containing screen offset `d`: floor(d * i / s).
fn axis_to_image(d: i64, screen: u32, image: u32) -> Option<u32> {
    if d < 0 || d >= i64::from(screen) {
        return None;
    }
    u32::try_from(d * i64::from(image) / i64::from(screen)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn frame(w: u32, h: u32, ox: i32, oy: i32) -> Frame {
        let image = RgbaImage::from_fn(w, h, |x, y| {
            Rgba([(x % 256) as u8, (y % 256) as u8, 0, 255])
        });
        Frame {
            image,
            origin_x: ox,
            origin_y: oy,
            dpi_scale: 1.0,
            backend: Backend::Gdi,
        }
    }

    #[test]
    fn scaled_size_keeps_aspect() {
        assert_eq!(scaled_size(1920, 1080, 1280).unwrap(), (1280, 720));
        assert_eq!(scaled_size(2560, 1440, 1280).unwrap(), (1280, 720));
        assert_eq!(scaled_size(3840, 2160, 1280).unwrap(), (1280, 720));
        assert_eq!(scaled_size(1366, 768, 1280).unwrap(), (1280, 720));
        assert_eq!(scaled_size(2560, 1080, 1280).unwrap(), (1280, 540));
    }

    #[test]
    fn scaled_size_never_upscales() {
        assert_eq!(scaled_size(800, 600, 1280).unwrap(), (800, 600));
        assert_eq!(scaled_size(1280, 1024, 1280).unwrap(), (1280, 1024));
    }

    #[test]
    fn scaled_size_tiny_height_at_least_one() {
        assert_eq!(scaled_size(10_000, 1, 100).unwrap(), (100, 1));
    }

    #[test]
    fn scaled_size_rejects_zero() {
        assert!(scaled_size(0, 10, 100).is_err());
        assert!(scaled_size(10, 0, 100).is_err());
        assert!(scaled_size(10, 10, 0).is_err());
    }

    #[test]
    fn downscale_produces_expected_size_and_mapping() {
        let f = frame(1920, 1080, 0, 0);
        let s = f.downscale(1280).unwrap();
        assert_eq!(s.image.dimensions(), (1280, 720));
        assert_eq!(s.mapping.image_size(), (1280, 720));
        assert_eq!(s.mapping.screen_size(), (1920, 1080));
        assert!((s.mapping.scale_x() - 2.0 / 3.0).abs() < 1e-9);
        assert!((s.mapping.scale_y() - 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn downscale_preserves_content_roughly() {
        // Left half black, right half white.
        let image = RgbaImage::from_fn(2000, 1000, |x, _| {
            if x < 1000 {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([255, 255, 255, 255])
            }
        });
        let f = Frame {
            image,
            origin_x: 0,
            origin_y: 0,
            dpi_scale: 1.0,
            backend: Backend::Gdi,
        };
        let s = f.downscale(500).unwrap();
        assert_eq!(s.image.dimensions(), (500, 250));
        assert_eq!(s.image.get_pixel(10, 10)[0], 0);
        assert_eq!(s.image.get_pixel(490, 10)[0], 255);
    }

    #[test]
    fn into_screenshot_small_frame_is_identity() {
        let f = frame(800, 600, -800, 0);
        let s = f.into_screenshot(1280).unwrap();
        assert_eq!(s.image.dimensions(), (800, 600));
        assert_eq!(s.to_screen(0, 0), Some((-800, 0)));
        assert_eq!(s.to_screen(799, 599), Some((-1, 599)));
        assert_eq!(s.to_image(-800, 0), Some((0, 0)));
    }

    #[test]
    fn into_screenshot_large_frame_downscales() {
        let s = frame(2560, 1440, 0, 0).into_screenshot(1280).unwrap();
        assert_eq!(s.image.dimensions(), (1280, 720));
    }

    #[test]
    fn mapping_identity() {
        let m = Mapping::new(0, 0, 100, 50, 100, 50).unwrap();
        for (x, y) in [(0, 0), (99, 49), (42, 17)] {
            assert_eq!(m.to_screen(x, y), Some((x as i32, y as i32)));
            assert_eq!(m.to_image(x as i32, y as i32), Some((x as u32, y as u32)));
        }
    }

    #[test]
    fn mapping_half_scale() {
        // 2000x1000 screen shown as 1000x500 image.
        let m = Mapping::new(0, 0, 2000, 1000, 1000, 500).unwrap();
        assert_eq!(m.to_screen(0, 0), Some((0, 0)));
        assert_eq!(m.to_screen(500, 250), Some((1000, 500)));
        assert_eq!(m.to_screen(999, 499), Some((1998, 998)));
        assert_eq!(m.to_image(0, 0), Some((0, 0)));
        assert_eq!(m.to_image(1, 1), Some((0, 0)));
        assert_eq!(m.to_image(2, 3), Some((1, 1)));
        assert_eq!(m.to_image(1999, 999), Some((999, 499)));
    }

    #[test]
    fn mapping_1080p_to_720p() {
        let m = Mapping::new(0, 0, 1920, 1080, 1280, 720).unwrap();
        assert_eq!(m.to_screen(640, 360), Some((960, 540)));
        assert_eq!(m.to_screen(1279, 719), Some((1919, 1079)));
        assert_eq!(m.to_image(960, 540), Some((640, 360)));
    }

    #[test]
    fn mapping_negative_origin_left_monitor() {
        // Secondary 1920x1080 monitor to the left of the primary.
        let m = Mapping::new(-1920, 0, 1920, 1080, 1280, 720).unwrap();
        assert_eq!(m.to_screen(0, 0), Some((-1920, 0)));
        assert_eq!(m.to_screen(640, 360), Some((-960, 540)));
        assert_eq!(m.to_screen(1279, 719), Some((-1, 1079)));
        assert_eq!(m.to_image(-1920, 0), Some((0, 0)));
        assert_eq!(m.to_image(-960, 540), Some((640, 360)));
        assert_eq!(m.to_image(-1, 1079), Some((1279, 719)));
        // The primary monitor is outside this mapping.
        assert_eq!(m.to_image(0, 0), None);
    }

    #[test]
    fn mapping_negative_origin_above_and_left() {
        // 4K monitor above-left of primary at (-3840, -2160).
        let m = Mapping::new(-3840, -2160, 3840, 2160, 1280, 720).unwrap();
        assert_eq!(m.to_screen(0, 0), Some((-3839, -2159)));
        assert_eq!(m.to_screen(1279, 719), Some((-2, -2)));
        assert_eq!(m.to_image(-3840, -2160), Some((0, 0)));
        assert_eq!(m.to_image(-1, -1), Some((1279, 719)));
        assert_eq!(m.to_image(0, -1), None);
        assert_eq!(m.to_image(-1, 0), None);
    }

    #[test]
    fn mapping_window_offset() {
        // A 1000x800 window at (300, 200) shown as 500x400.
        let m = Mapping::new(300, 200, 1000, 800, 500, 400).unwrap();
        assert_eq!(m.to_screen(0, 0), Some((300, 200)));
        assert_eq!(m.to_screen(250, 200), Some((800, 600)));
        assert_eq!(m.to_image(300, 200), Some((0, 0)));
        assert_eq!(m.to_image(299, 200), None);
        assert_eq!(m.to_image(1300, 200), None);
    }

    #[test]
    fn mapping_out_of_range_image_coords() {
        let m = Mapping::new(0, 0, 1920, 1080, 1280, 720).unwrap();
        assert_eq!(m.to_screen(-1, 0), None);
        assert_eq!(m.to_screen(0, -1), None);
        assert_eq!(m.to_screen(1280, 0), None);
        assert_eq!(m.to_screen(0, 720), None);
        assert_eq!(m.to_screen(i64::MAX, 0), None);
    }

    #[test]
    fn mapping_round_trip_image_screen_image() {
        for (ox, oy, sw, sh, iw, ih) in [
            (0, 0, 1920, 1080, 1280, 720),
            (-1920, -300, 2560, 1440, 1280, 720),
            (-1366, 0, 1366, 768, 1280, 720),
            (100, -50, 3000, 2000, 1280, 853),
        ] {
            let m = Mapping::new(ox, oy, sw, sh, iw, ih).unwrap();
            for x in (0..iw).step_by(37).chain([iw - 1]) {
                for y in (0..ih).step_by(41).chain([ih - 1]) {
                    let (sx, sy) = m.to_screen(i64::from(x), i64::from(y)).unwrap();
                    assert!(sx >= ox && sx < ox + sw as i32);
                    assert!(sy >= oy && sy < oy + sh as i32);
                    assert_eq!(
                        m.to_image(sx, sy),
                        Some((x, y)),
                        "mapping {m:?} at ({x},{y})"
                    );
                }
            }
        }
    }

    #[test]
    fn mapping_upscaled_image() {
        // 100x100 screen area shown as a 300x300 image.
        let m = Mapping::new(10, -10, 100, 100, 300, 300).unwrap();
        assert_eq!(m.to_screen(0, 0), Some((10, -10)));
        assert_eq!(m.to_screen(4, 4), Some((11, -9)));
        assert_eq!(m.to_screen(299, 299), Some((109, 89)));
        assert_eq!(m.to_image(11, -9), Some((3, 3)));
    }

    #[test]
    fn mapping_rejects_zero_sizes() {
        assert!(Mapping::new(0, 0, 0, 1, 1, 1).is_err());
        assert!(Mapping::new(0, 0, 1, 1, 1, 0).is_err());
    }
}
