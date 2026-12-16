//! Live microphone test. Ignored: it records from the real default input
//! device. Run only by hand with `ULTRON_LIVE_TESTS=1 cargo test -p ultron-stt
//! --test live_mic -- --ignored --nocapture` and speak during the 3 seconds.

use std::time::Duration;

use ultron_stt::{Microphone, VadConfig};

#[test]
#[ignore = "records from the real microphone; set ULTRON_LIVE_TESTS=1 and run with --ignored"]
fn records_three_seconds_from_default_mic() {
    if std::env::var("ULTRON_LIVE_TESTS").as_deref() != Ok("1") {
        eprintln!("skipping: ULTRON_LIVE_TESTS=1 not set");
        return;
    }
    let mic = Microphone::open_default(Duration::from_secs(30)).expect("open mic");
    eprintln!("recording from {:?} {:?} - speak now", mic.device_name(), mic.device_format());
    mic.start().expect("start");
    std::thread::sleep(Duration::from_secs(3));
    let rec = mic.stop().expect("stop");
    let trimmed = rec.trimmed(&VadConfig::default());
    eprintln!("captured {:?}, speech {:.2} s", rec.duration(), trimmed.len() as f32 / 16_000.0);
    assert!(rec.duration() > Duration::from_millis(2_500));

    let model_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models");
    if let Ok(t) = ultron_stt::Transcriber::new(&model_dir, 4) {
        eprintln!("transcript: {:?}", t.transcribe(trimmed).expect("transcribe"));
    }
}
