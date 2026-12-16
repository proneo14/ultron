//! Push-to-talk speech input: the microphone plus on-device transcription.

use std::path::Path;
use std::time::Duration;

/// Records while the hotkey is held and turns the audio into text.
/// Lives on one thread (cpal streams aren't `Send` everywhere).
pub trait Ears {
    /// Start recording.
    fn start(&mut self) -> Result<(), String>;
    /// Stop recording and return the transcript.
    fn stop(&mut self) -> Result<String, String>;
}

/// Used when speech can't be set up; explains why on every press.
pub struct NoEars(pub String);

impl Ears for NoEars {
    fn start(&mut self) -> Result<(), String> {
        Err(self.0.clone())
    }

    fn stop(&mut self) -> Result<String, String> {
        Err(self.0.clone())
    }
}

/// Default microphone + sherpa-onnx transcriber.
pub struct SttEars {
    mic: ultron_stt::Microphone,
    stt: ultron_stt::Transcriber,
    vad: ultron_stt::VadConfig,
}

impl SttEars {
    /// Open the default microphone and load the model from `model_dir`.
    pub fn new(model_dir: &Path, threads: u32) -> Result<Self, String> {
        let stt = ultron_stt::Transcriber::new(model_dir, threads).map_err(|e| {
            format!("speech model not found in {} ({e}); run crates/ultron-stt/scripts/fetch-models.ps1", model_dir.display())
        })?;
        let mic = ultron_stt::Microphone::open_default(Duration::from_secs(30)).map_err(|e| format!("microphone: {e}"))?;
        Ok(Self { mic, stt, vad: ultron_stt::VadConfig::default() })
    }
}

impl Ears for SttEars {
    fn start(&mut self) -> Result<(), String> {
        self.mic.start().map_err(|e| format!("microphone: {e}"))
    }

    fn stop(&mut self) -> Result<String, String> {
        let rec = self.mic.stop().map_err(|e| format!("microphone: {e}"))?;
        let speech = rec.trimmed(&self.vad);
        if speech.is_empty() {
            return Ok(String::new());
        }
        self.stt.transcribe(speech).map_err(|e| format!("speech: {e}"))
    }
}
