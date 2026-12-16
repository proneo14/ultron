//! Transcribe WAV files: `cargo run -p ultron-stt --release --example transcribe -- [--model DIR] a.wav b.wav`
//! The model folder defaults to `models/` (run scripts/fetch-models.ps1 first).

use std::time::Instant;

use ultron_stt::{load_wav_16k_mono, trim_silence, Transcriber, VadConfig};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut model = String::from("models");
    if args.first().map(String::as_str) == Some("--model") && args.len() >= 2 {
        model = args.remove(1);
        args.remove(0);
    }
    if args.is_empty() {
        eprintln!("usage: transcribe [--model DIR] FILE.wav...");
        std::process::exit(2);
    }
    let t = Instant::now();
    let stt = Transcriber::new(&model, 4)?;
    eprintln!("loaded {:?} in {:.2?}", stt.model(), t.elapsed());
    for path in args {
        let audio = load_wav_16k_mono(&path)?;
        let speech = trim_silence(&audio.samples, audio.sample_rate, &VadConfig::default());
        let t = Instant::now();
        let text = stt.transcribe(speech)?;
        println!("{path}\t{:.0} ms\t{text}", t.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(())
}
