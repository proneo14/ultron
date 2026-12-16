//! Capture the screen (or a window) and save it as JPEG or PNG. Read-only.
//!
//! ```text
//! cargo run -p ultron-capture --example grab -- --out shot.jpg
//!     [--monitor N | --window HWND] [--backend auto|wgc|gdi]
//!     [--max-width 1280] [--quality 80] [--repeat N] [--list]
//! ```

use std::time::Instant;

use anyhow::{bail, Context, Result};
use ultron_capture::{capture, monitors, Backend, Target, DEFAULT_JPEG_QUALITY, DEFAULT_MAX_WIDTH};

fn parse_hwnd(s: &str) -> Result<isize> {
    let v = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => isize::from_str_radix(hex, 16)?,
        None => s.parse()?,
    };
    Ok(v)
}

fn main() -> Result<()> {
    let mut out = String::from("shot.jpg");
    let mut target = Target::PrimaryMonitor;
    let mut backend = Backend::Auto;
    let mut max_width = DEFAULT_MAX_WIDTH;
    let mut quality = DEFAULT_JPEG_QUALITY;
    let mut list = false;
    let mut repeat = 1u32;

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--out" => out = val()?,
            "--monitor" => target = Target::Monitor(val()?.parse()?),
            "--window" => target = Target::Window(parse_hwnd(&val()?)?),
            "--backend" => {
                backend = match val()?.as_str() {
                    "auto" => Backend::Auto,
                    "wgc" => Backend::Wgc,
                    "gdi" => Backend::Gdi,
                    other => bail!("unknown backend {other}"),
                }
            }
            "--max-width" => max_width = val()?.parse()?,
            "--quality" => quality = val()?.parse()?,
            "--list" => list = true,
            "--repeat" => repeat = val()?.parse::<u32>()?.max(1),
            other => bail!("unknown argument {other}"),
        }
    }

    if list {
        for m in monitors()? {
            println!("{m:?}");
        }
        return Ok(());
    }

    // Extra grabs (timing only) before the one that is saved.
    for i in 1..repeat {
        let t = Instant::now();
        let f = capture(target, backend)?;
        println!("grab {i}: {:?} in {:?}", f.backend, t.elapsed());
    }
    let t = Instant::now();
    let frame = capture(target, backend)?;
    let grab = t.elapsed();
    let (w, h, ox, oy) = (
        frame.width(),
        frame.height(),
        frame.origin_x,
        frame.origin_y,
    );
    let (used, dpi) = (frame.backend, frame.dpi_scale);
    let shot = frame.into_screenshot(max_width)?;
    let bytes = if out.to_ascii_lowercase().ends_with(".png") {
        shot.to_png()?
    } else {
        shot.to_jpeg(quality)?
    };
    let total = t.elapsed();
    std::fs::write(&out, &bytes).with_context(|| format!("writing {out}"))?;
    println!(
        "{used:?}: {w}x{h} at ({ox},{oy}), dpi scale {dpi}, saved {}x{} to {out} ({} KiB); grab {grab:?}, total {total:?}",
        shot.image.width(),
        shot.image.height(),
        bytes.len() / 1024
    );
    Ok(())
}
