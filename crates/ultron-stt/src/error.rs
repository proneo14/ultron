use std::path::PathBuf;

/// Errors from capture and recognition.
#[derive(Debug, thiserror::Error)]
pub enum SttError {
    /// Reading or decoding a WAV file failed.
    #[error("wav {path}: {source}")]
    Wav {
        path: PathBuf,
        #[source]
        source: hound::Error,
    },
    /// The WAV file has a layout we do not handle.
    #[error("wav {path}: unsupported format ({detail})")]
    WavFormat { path: PathBuf, detail: String },
    /// No usable model was found in the given folder.
    #[error("no speech model found in {path}: {detail}")]
    ModelNotFound { path: PathBuf, detail: String },
    /// sherpa-onnx refused the model configuration.
    #[error("sherpa-onnx could not load the model in {0}")]
    ModelLoad(PathBuf),
    /// Decoding produced no result.
    #[error("recogniser returned no result")]
    NoResult,
    /// Audio device problem (no input device, unsupported format, stream error).
    #[error("audio device: {0}")]
    Device(String),
}
