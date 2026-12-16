//! Live screen capture. Read-only, but needs a desktop session.
//! Run with: `ULTRON_LIVE_TESTS=1 cargo test -p ultron-capture -- --ignored`

use std::time::Instant;

use ultron_capture::{capture, monitors, Backend, Target, DEFAULT_JPEG_QUALITY, DEFAULT_MAX_WIDTH};

fn live() -> bool {
    std::env::var("ULTRON_LIVE_TESTS").is_ok_and(|v| v == "1")
}

#[test]
#[ignore = "captures the real screen; set ULTRON_LIVE_TESTS=1"]
fn capture_primary_monitor_live() {
    if !live() {
        eprintln!("skipped: ULTRON_LIVE_TESTS != 1");
        return;
    }
    let mons = monitors().expect("monitors");
    let primary = mons
        .iter()
        .find(|m| m.primary)
        .expect("a primary monitor")
        .clone();
    eprintln!("monitors: {mons:?}");

    for backend in [Backend::Wgc, Backend::Gdi, Backend::Auto] {
        let t = Instant::now();
        let frame = match capture(Target::PrimaryMonitor, backend) {
            Ok(f) => f,
            Err(e) if backend == Backend::Wgc => {
                eprintln!("WGC unavailable: {e}");
                continue;
            }
            Err(e) => panic!("{backend:?} capture failed: {e}"),
        };
        let grab = t.elapsed();
        assert_eq!((frame.origin_x, frame.origin_y), (primary.x, primary.y));
        assert_eq!(
            (frame.width(), frame.height()),
            (primary.width, primary.height)
        );
        let t = Instant::now();
        let shot = frame.downscale(DEFAULT_MAX_WIDTH).expect("downscale");
        let scale = t.elapsed();
        let t = Instant::now();
        let jpg = shot.to_jpeg(DEFAULT_JPEG_QUALITY).expect("jpeg");
        let enc = t.elapsed();
        assert!(shot.image.width() <= DEFAULT_MAX_WIDTH);
        assert!(!jpg.is_empty());
        let (cx, cy) = shot
            .to_screen(
                i64::from(shot.image.width() / 2),
                i64::from(shot.image.height() / 2),
            )
            .expect("centre");
        assert!(cx >= primary.x && cx < primary.x + primary.width as i32);
        assert!(cy >= primary.y && cy < primary.y + primary.height as i32);
        eprintln!(
            "{backend:?} -> {:?}: {}x{} grab {grab:?}, downscale {scale:?}, jpeg {enc:?} ({} KiB)",
            frame.backend,
            frame.width(),
            frame.height(),
            jpg.len() / 1024
        );
    }
}
