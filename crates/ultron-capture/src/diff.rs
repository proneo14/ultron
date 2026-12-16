//! Cheap change detection between frames.
//!
//! A frame is reduced to a [`Signature`]: the image is split into
//! `cols` x `rows` tiles, and each tile into `cells` x `cells` cells holding the
//! mean luma of their pixels. Two signatures are compared tile by tile with the
//! mean absolute difference of their cells (0..=255). A tile whose difference
//! exceeds `tile_threshold` counts as changed. Only the small signature has to
//! be kept between frames.

use image::RgbaImage;

/// Change-detection settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiffConfig {
    /// Tile columns.
    pub cols: u32,
    /// Tile rows.
    pub rows: u32,
    /// Cells per tile side (each tile stores `cells * cells` luma means).
    pub cells: u32,
    /// Mean absolute luma difference (0..=255) above which a tile changed.
    pub tile_threshold: f32,
    /// Only every `stride`-th pixel in each direction is sampled (>= 1).
    pub stride: u32,
}

impl Default for DiffConfig {
    fn default() -> Self {
        Self {
            cols: 16,
            rows: 9,
            cells: 4,
            tile_threshold: 4.0,
            stride: 2,
        }
    }
}

impl DiffConfig {
    fn sanitized(self) -> Self {
        Self {
            cols: self.cols.max(1),
            rows: self.rows.max(1),
            cells: self.cells.max(1),
            tile_threshold: self.tile_threshold.max(0.0),
            stride: self.stride.max(1),
        }
    }
}

/// Compact fingerprint of a frame for change detection.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    width: u32,
    height: u32,
    config: DiffConfig,
    /// Mean luma per cell, row-major over the whole `cols*cells` x
    /// `rows*cells` grid.
    cells: Vec<f32>,
}

impl Signature {
    /// Compute the signature of `image`.
    pub fn from_image(image: &RgbaImage, config: DiffConfig) -> Self {
        let config = config.sanitized();
        let (w, h) = image.dimensions();
        let gw = config.cols * config.cells;
        let gh = config.rows * config.cells;
        let n = (gw as usize) * (gh as usize);
        let mut sum = vec![0u64; n];
        let mut count = vec![0u32; n];
        if w > 0 && h > 0 {
            let raw = image.as_raw();
            for y in (0..h).step_by(config.stride as usize) {
                let gy = (u64::from(y) * u64::from(gh) / u64::from(h)) as usize;
                let row = (y as usize) * (w as usize) * 4;
                for x in (0..w).step_by(config.stride as usize) {
                    let gx = (u64::from(x) * u64::from(gw) / u64::from(w)) as usize;
                    let i = row + (x as usize) * 4;
                    let (r, g, b) = (
                        u32::from(raw[i]),
                        u32::from(raw[i + 1]),
                        u32::from(raw[i + 2]),
                    );
                    // Integer BT.601 luma.
                    let luma = (299 * r + 587 * g + 114 * b) / 1000;
                    let c = gy * (gw as usize) + gx;
                    sum[c] += u64::from(luma);
                    count[c] += 1;
                }
            }
        }
        let cells = sum
            .iter()
            .zip(&count)
            .map(|(&s, &c)| if c == 0 { 0.0 } else { s as f32 / c as f32 })
            .collect();
        Self {
            width: w,
            height: h,
            config,
            cells,
        }
    }

    /// Settings this signature was computed with.
    pub fn config(&self) -> DiffConfig {
        self.config
    }

    /// Compare with an earlier signature. If sizes or grids differ, every
    /// tile counts as changed.
    pub fn compare(&self, previous: &Signature) -> ChangeReport {
        let c = self.config;
        let total = (c.cols * c.rows) as usize;
        let comparable = self.width == previous.width
            && self.height == previous.height
            && c.cols == previous.config.cols
            && c.rows == previous.config.rows
            && c.cells == previous.config.cells
            && self.cells.len() == previous.cells.len();
        if !comparable {
            let all = (0..c.rows)
                .flat_map(|r| (0..c.cols).map(move |col| (col, r)))
                .collect();
            return ChangeReport {
                changed: true,
                changed_tiles: all,
                total_tiles: total,
                max_diff: 255.0,
            };
        }
        let gw = (c.cols * c.cells) as usize;
        let per_tile = (c.cells * c.cells) as f32;
        let mut changed_tiles = Vec::new();
        let mut max_diff = 0.0f32;
        for tr in 0..c.rows {
            for tc in 0..c.cols {
                let mut acc = 0.0f32;
                for cy in 0..c.cells {
                    let gy = (tr * c.cells + cy) as usize;
                    for cx in 0..c.cells {
                        let gx = (tc * c.cells + cx) as usize;
                        let i = gy * gw + gx;
                        acc += (self.cells[i] - previous.cells[i]).abs();
                    }
                }
                let d = acc / per_tile;
                max_diff = max_diff.max(d);
                if d > c.tile_threshold {
                    changed_tiles.push((tc, tr));
                }
            }
        }
        ChangeReport {
            changed: !changed_tiles.is_empty(),
            changed_tiles,
            total_tiles: total,
            max_diff,
        }
    }
}

/// Result of comparing two frames.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeReport {
    /// Whether any tile changed beyond the threshold.
    pub changed: bool,
    /// Changed tiles as `(col, row)`, row-major order.
    pub changed_tiles: Vec<(u32, u32)>,
    /// Number of tiles in the grid.
    pub total_tiles: usize,
    /// Largest per-tile mean absolute luma difference seen (0..=255).
    pub max_diff: f32,
}

impl ChangeReport {
    /// Fraction of tiles that changed (0.0..=1.0).
    pub fn changed_fraction(&self) -> f32 {
        if self.total_tiles == 0 {
            0.0
        } else {
            self.changed_tiles.len() as f32 / self.total_tiles as f32
        }
    }
}

/// Keeps the previous frame's signature and reports changes frame to frame.
#[derive(Debug, Clone)]
pub struct ChangeDetector {
    config: DiffConfig,
    last: Option<Signature>,
}

impl ChangeDetector {
    /// New detector with the given settings.
    pub fn new(config: DiffConfig) -> Self {
        Self { config, last: None }
    }

    /// Feed a frame. The first frame always reports a change.
    pub fn update(&mut self, image: &RgbaImage) -> ChangeReport {
        let sig = Signature::from_image(image, self.config);
        let report = match &self.last {
            Some(prev) => sig.compare(prev),
            None => {
                let c = sig.config();
                let all = (0..c.rows)
                    .flat_map(|r| (0..c.cols).map(move |col| (col, r)))
                    .collect();
                ChangeReport {
                    changed: true,
                    changed_tiles: all,
                    total_tiles: (c.cols * c.rows) as usize,
                    max_diff: 255.0,
                }
            }
        };
        self.last = Some(sig);
        report
    }

    /// Forget the previous frame.
    pub fn reset(&mut self) {
        self.last = None;
    }
}

impl Default for ChangeDetector {
    fn default() -> Self {
        Self::new(DiffConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn solid(w: u32, h: u32, v: u8) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([v, v, v, 255]))
    }

    fn noisy(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let v = ((x * 31 + y * 17) % 200) as u8;
            Rgba([v, v / 2, 255 - v, 255])
        })
    }

    fn fill(img: &mut RgbaImage, x0: u32, y0: u32, w: u32, h: u32, v: u8) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                img.put_pixel(x, y, Rgba([v, v, v, 255]));
            }
        }
    }

    #[test]
    fn identical_frames_unchanged() {
        let a = noisy(320, 180);
        let cfg = DiffConfig::default();
        let r = Signature::from_image(&a, cfg).compare(&Signature::from_image(&a.clone(), cfg));
        assert!(!r.changed);
        assert!(r.changed_tiles.is_empty());
        assert_eq!(r.total_tiles, 16 * 9);
        assert_eq!(r.max_diff, 0.0);
        assert_eq!(r.changed_fraction(), 0.0);
    }

    #[test]
    fn whole_frame_change_flags_every_tile() {
        let cfg = DiffConfig::default();
        let r = Signature::from_image(&solid(320, 180, 200), cfg)
            .compare(&Signature::from_image(&solid(320, 180, 20), cfg));
        assert!(r.changed);
        assert_eq!(r.changed_tiles.len(), 16 * 9);
        assert!((r.max_diff - 180.0).abs() < 1.0);
        assert_eq!(r.changed_fraction(), 1.0);
    }

    #[test]
    fn local_change_flags_only_that_tile() {
        // 160x90 with 16x9 tiles -> each tile is 10x10 pixels.
        let cfg = DiffConfig {
            stride: 1,
            ..DiffConfig::default()
        };
        let a = solid(160, 90, 50);
        let mut b = a.clone();
        fill(&mut b, 30, 40, 10, 10, 250); // tile (3, 4)
        let r = Signature::from_image(&b, cfg).compare(&Signature::from_image(&a, cfg));
        assert!(r.changed);
        assert_eq!(r.changed_tiles, vec![(3, 4)]);
    }

    #[test]
    fn change_spanning_tiles_flags_both() {
        let cfg = DiffConfig {
            stride: 1,
            ..DiffConfig::default()
        };
        let a = solid(160, 90, 0);
        let mut b = a.clone();
        fill(&mut b, 5, 0, 10, 10, 255); // straddles tiles (0,0) and (1,0)
        let r = Signature::from_image(&b, cfg).compare(&Signature::from_image(&a, cfg));
        assert_eq!(r.changed_tiles, vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn small_noise_below_threshold_is_ignored() {
        let cfg = DiffConfig::default();
        let a = solid(320, 180, 100);
        let b = solid(320, 180, 102);
        let r = Signature::from_image(&b, cfg).compare(&Signature::from_image(&a, cfg));
        assert!(!r.changed);
        assert!(r.max_diff > 1.0 && r.max_diff < 3.0);
    }

    #[test]
    fn tiny_change_detected_with_zero_threshold() {
        let cfg = DiffConfig {
            tile_threshold: 0.0,
            stride: 1,
            ..DiffConfig::default()
        };
        let a = solid(160, 90, 100);
        let mut b = a.clone();
        b.put_pixel(155, 85, Rgba([255, 255, 255, 255]));
        let r = Signature::from_image(&b, cfg).compare(&Signature::from_image(&a, cfg));
        assert_eq!(r.changed_tiles, vec![(15, 8)]);
    }

    #[test]
    fn size_mismatch_counts_as_full_change() {
        let cfg = DiffConfig::default();
        let r = Signature::from_image(&solid(320, 180, 0), cfg)
            .compare(&Signature::from_image(&solid(321, 180, 0), cfg));
        assert!(r.changed);
        assert_eq!(r.changed_tiles.len(), r.total_tiles);
    }

    #[test]
    fn grid_mismatch_counts_as_full_change() {
        let a = solid(320, 180, 0);
        let r = Signature::from_image(&a, DiffConfig::default()).compare(&Signature::from_image(
            &a,
            DiffConfig {
                cols: 8,
                ..DiffConfig::default()
            },
        ));
        assert!(r.changed);
    }

    #[test]
    fn image_smaller_than_grid_does_not_panic() {
        let cfg = DiffConfig::default();
        let a = solid(3, 2, 0);
        let b = solid(3, 2, 255);
        let r = Signature::from_image(&b, cfg).compare(&Signature::from_image(&a, cfg));
        assert!(r.changed);
        let empty = RgbaImage::new(0, 0);
        let r = Signature::from_image(&empty, cfg).compare(&Signature::from_image(&empty, cfg));
        assert!(!r.changed);
    }

    #[test]
    fn zero_config_values_are_sanitized() {
        let cfg = DiffConfig {
            cols: 0,
            rows: 0,
            cells: 0,
            tile_threshold: -1.0,
            stride: 0,
        };
        let sig = Signature::from_image(&solid(10, 10, 9), cfg);
        assert_eq!(sig.config().cols, 1);
        assert_eq!(sig.config().stride, 1);
        assert!(!sig.compare(&sig.clone()).changed);
    }

    #[test]
    fn detector_first_frame_changed_then_stable() {
        let mut d = ChangeDetector::default();
        let a = noisy(320, 180);
        assert!(d.update(&a).changed);
        assert!(!d.update(&a).changed);
        let mut b = a.clone();
        fill(&mut b, 0, 0, 40, 40, 255);
        let r = d.update(&b);
        assert!(r.changed);
        assert!(r.changed_tiles.contains(&(0, 0)));
        assert!(!r.changed_tiles.contains(&(15, 8)));
        assert!(!d.update(&b).changed);
        d.reset();
        assert!(d.update(&b).changed);
    }
}
