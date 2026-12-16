//! Push-to-talk speech input, behind a trait so the speech crate can be
//! plugged in when M8/M9 land.

/// Records while the hotkey is held and turns the audio into text.
pub trait Ears: Send {
    /// Start recording.
    fn start(&mut self) -> Result<(), String>;
    /// Stop recording and return the transcript.
    fn stop(&mut self) -> Result<String, String>;
}

/// Placeholder until the speech crate is merged.
pub struct NoEars;

impl Ears for NoEars {
    fn start(&mut self) -> Result<(), String> {
        Err("speech input isn't built yet".into())
    }

    fn stop(&mut self) -> Result<String, String> {
        Err("speech input isn't built yet".into())
    }
}
