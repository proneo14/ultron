//! Microphone capture and on-device speech-to-text.
//!
//! - [`Transcriber`]: offline recognition with sherpa-onnx (Parakeet TDT v3).
//! - [`load_wav_16k_mono`]: read a WAV file into recogniser-ready samples.
//! - [`resample`], [`downmix_to_mono`]: sample-rate and channel conversion.
//! - [`vad`]: energy-based trimming of leading and trailing silence.
//! - [`wer`]: word error rate for evaluating transcripts.
//! - [`mic`]: cpal push-to-talk capture (default input device -> 16 kHz mono).

mod error;
pub mod mic;
mod resample;
mod transcriber;
pub mod vad;
mod wav;
pub mod wer;

pub use error::SttError;
pub use mic::{Microphone, PushToTalkBuffer, Recording};
pub use resample::{downmix_to_mono, resample};
pub use transcriber::{ModelFiles, Transcriber, DEFAULT_MODEL_DIR_NAME};
pub use vad::{speech_bounds, trim_silence, VadConfig};
pub use wav::{load_wav_16k_mono, Audio};

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-stt";

/// Sample rate the recogniser expects.
pub const SAMPLE_RATE: u32 = 16_000;

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-stt");
    }
}
