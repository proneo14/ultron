//! Transcribe the SAPI-generated command phrases in tests/fixtures/audio and
//! check the word error rate. Needs the model from
//! `scripts/fetch-models.ps1`; skips (passes with a message) when it is absent.
//! Override the model folder with `ULTRON_STT_MODEL_DIR`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use ultron_stt::wer::WerStats;
use ultron_stt::{load_wav_16k_mono, trim_silence, Transcriber, VadConfig, DEFAULT_MODEL_DIR_NAME};

/// Max allowed WER over all fixtures. SAPI voices are clean, so this is strict.
const MAX_WER: f64 = 0.10;

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ULTRON_STT_MODEL_DIR") {
        return Some(PathBuf::from(dir));
    }
    let dir = manifest().join("../../models").join(DEFAULT_MODEL_DIR_NAME);
    dir.join("tokens.txt").is_file().then_some(dir)
}

fn fixtures() -> Vec<(PathBuf, String)> {
    let dir = manifest().join("tests/fixtures/audio");
    let list = std::fs::read_to_string(dir.join("transcripts.txt")).expect("read transcripts.txt");
    list.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let (file, text) = l.split_once('|').expect("file|text");
            (dir.join(file.trim()), text.trim().to_string())
        })
        .collect()
}

#[test]
fn fixtures_are_present_and_loadable() {
    let fx = fixtures();
    assert!(fx.len() >= 8, "expected at least 8 fixtures, got {}", fx.len());
    for (path, _) in &fx {
        let audio = load_wav_16k_mono(path).expect("load fixture");
        assert_eq!(audio.sample_rate, 16_000);
        assert!(audio.seconds() > 0.3, "{} is too short", path.display());
        let speech = trim_silence(&audio.samples, 16_000, &VadConfig::default());
        assert!(!speech.is_empty(), "VAD found no speech in {}", path.display());
    }
}

#[test]
fn transcribes_fixtures_under_wer_threshold() {
    let Some(dir) = model_dir() else {
        eprintln!(
            "SKIPPED: STT model not found in models/{DEFAULT_MODEL_DIR_NAME}. \
             Run `powershell -ExecutionPolicy Bypass -File crates/ultron-stt/scripts/fetch-models.ps1` \
             (or set ULTRON_STT_MODEL_DIR) to enable this test."
        );
        return;
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(4) as u32);
    let t0 = Instant::now();
    let stt = Transcriber::new(&dir, threads).expect("load model");
    eprintln!("model loaded from {} in {:.2?}", dir.display(), t0.elapsed());

    let mut stats = WerStats::default();
    let mut total_audio = 0.0f64;
    let mut total_decode = 0.0f64;
    for (path, reference) in fixtures() {
        let audio = load_wav_16k_mono(&path).expect("load");
        let t = Instant::now();
        let hyp = stt.transcribe(&audio.samples).expect("transcribe");
        let secs = t.elapsed().as_secs_f64();
        total_audio += f64::from(audio.seconds());
        total_decode += secs;
        let wer = stats.add(&reference, &hyp);
        eprintln!(
            "{:<22} {:>5.2}s audio {:>6.0} ms  wer {:.2}  ref {:?}  hyp {:?}",
            file_name(&path),
            audio.seconds(),
            secs * 1000.0,
            wer,
            reference,
            hyp
        );
    }
    eprintln!(
        "TOTAL wer {:.3} ({} edits / {} words), decode {:.0} ms for {:.1} s audio (RTF {:.3})",
        stats.wer(),
        stats.edits,
        stats.reference_words,
        total_decode * 1000.0,
        total_audio,
        total_decode / total_audio
    );
    assert!(stats.wer() <= MAX_WER, "WER {:.3} above {MAX_WER}", stats.wer());
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
