//! JPEG / PNG encoding and base64.

use std::io::Cursor;

use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, RgbaImage};

use crate::Result;

/// Default JPEG quality for screenshots sent to the model.
pub const DEFAULT_JPEG_QUALITY: u8 = 80;

/// Encode as JPEG (alpha dropped). `quality` is clamped to 1..=100.
pub fn encode_jpeg(image: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    let rgb: Vec<u8> = image.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::with_capacity(rgb.len() / 8);
    let enc = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    enc.write_image(&rgb, image.width(), image.height(), ExtendedColorType::Rgb8)?;
    Ok(out)
}

/// Encode as PNG (RGBA).
pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    PngEncoder::new(&mut out).write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        ExtendedColorType::Rgba8,
    )?;
    Ok(out.into_inner())
}

/// Standard base64 (with padding), as Ollama expects for `images`.
pub fn to_base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn gradient(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            Rgba([(x * 255 / w) as u8, (y * 255 / h) as u8, 128, 255])
        })
    }

    #[test]
    fn jpeg_has_magic_and_decodes() {
        let img = gradient(64, 48);
        let jpg = encode_jpeg(&img, 80).unwrap();
        assert_eq!(&jpg[..3], &[0xFF, 0xD8, 0xFF]);
        let back = image::load_from_memory(&jpg).unwrap();
        assert_eq!((back.width(), back.height()), (64, 48));
    }

    #[test]
    fn jpeg_quality_affects_size() {
        let img = RgbaImage::from_fn(256, 256, |x, y| {
            Rgba([
                ((x * 7 + y * 13) % 256) as u8,
                ((x ^ y) % 256) as u8,
                ((x * y) % 256) as u8,
                255,
            ])
        });
        let lo = encode_jpeg(&img, 10).unwrap();
        let hi = encode_jpeg(&img, 95).unwrap();
        assert!(lo.len() < hi.len());
    }

    #[test]
    fn jpeg_quality_zero_is_clamped() {
        assert!(encode_jpeg(&gradient(8, 8), 0).is_ok());
    }

    #[test]
    fn png_round_trips_exactly() {
        let img = gradient(33, 17);
        let png = encode_png(&img).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let back = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(back, img);
    }

    #[test]
    fn base64_standard_with_padding() {
        assert_eq!(to_base64(b""), "");
        assert_eq!(to_base64(b"f"), "Zg==");
        assert_eq!(to_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(to_base64(&[0xFF, 0xFE]), "//4=");
    }
}
