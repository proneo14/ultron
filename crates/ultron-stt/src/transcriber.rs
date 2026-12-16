//! Offline speech-to-text with sherpa-onnx.
//!
//! Engine: the official k2-fsa `sherpa-onnx` crate, statically linked against
//! the prebuilt Windows library that its build script downloads from the
//! k2-fsa GitHub releases (no CMake). Default model: NVIDIA Parakeet TDT 0.6B
//! v3 int8 (a NeMo transducer), fetched by `scripts/fetch-models.ps1`.
//! Whisper and zipformer transducer folders from the same releases are also
//! recognised.

use std::path::{Path, PathBuf};

use sherpa_onnx::{
    OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig, OfflineWhisperModelConfig,
};

use crate::{SttError, SAMPLE_RATE};

/// Folder name of the default model inside `models/`.
pub const DEFAULT_MODEL_DIR_NAME: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";

/// Which model family a folder holds, with resolved file paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelFiles {
    /// Encoder/decoder/joiner transducer (Parakeet when `nemo` is true, else zipformer).
    Transducer { encoder: PathBuf, decoder: PathBuf, joiner: PathBuf, tokens: PathBuf, nemo: bool },
    /// OpenAI Whisper exported by sherpa-onnx.
    Whisper { encoder: PathBuf, decoder: PathBuf, tokens: PathBuf },
}

impl ModelFiles {
    /// Inspect `dir`. If it is not a model folder itself, look one level down
    /// (so the config's `models/` parent works), preferring the default model.
    pub fn detect(dir: &Path) -> Result<Self, SttError> {
        if let Some(found) = Self::detect_here(dir) {
            return Ok(found);
        }
        let not_found = |detail: String| SttError::ModelNotFound { path: dir.to_path_buf(), detail };
        let entries = std::fs::read_dir(dir).map_err(|e| not_found(e.to_string()))?;
        let mut subdirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        // Default model first, then alphabetical for determinism.
        subdirs.sort_by_key(|p| (!p.ends_with(DEFAULT_MODEL_DIR_NAME), p.clone()));
        subdirs
            .iter()
            .find_map(|d| Self::detect_here(d))
            .ok_or_else(|| not_found("expected tokens.txt with encoder/decoder(/joiner) .onnx files; run crates/ultron-stt/scripts/fetch-models.ps1".into()))
    }

    fn detect_here(dir: &Path) -> Option<Self> {
        let files: Vec<String> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        let dir_name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_ascii_lowercase();
        let pick = |part: &str| pick_onnx(&files, part).map(|f| dir.join(f));

        if dir_name.contains("whisper") {
            let tokens = files.iter().find(|f| f.ends_with("tokens.txt"))?;
            return Some(Self::Whisper { encoder: pick("encoder")?, decoder: pick("decoder")?, tokens: dir.join(tokens) });
        }
        if !files.iter().any(|f| f == "tokens.txt") {
            return None;
        }
        Some(Self::Transducer {
            encoder: pick("encoder")?,
            decoder: pick("decoder")?,
            joiner: pick("joiner")?,
            tokens: dir.join("tokens.txt"),
            nemo: dir_name.contains("nemo") || dir_name.contains("parakeet"),
        })
    }
}

/// The `.onnx` file whose name contains `part`, preferring int8 weights.
fn pick_onnx<'a>(files: &'a [String], part: &str) -> Option<&'a str> {
    let mut matches: Vec<&String> = files.iter().filter(|f| f.ends_with(".onnx") && f.contains(part)).collect();
    matches.sort_by_key(|f| (!f.contains("int8"), f.len()));
    matches.first().map(|s| s.as_str())
}

fn path_string(p: &Path) -> Option<String> {
    Some(p.to_string_lossy().into_owned())
}

/// A loaded offline recogniser. Create once (loading takes a few seconds) and
/// reuse; `transcribe` may be called from any thread.
pub struct Transcriber {
    recognizer: OfflineRecognizer,
    model: ModelFiles,
}

impl std::fmt::Debug for Transcriber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transcriber").field("model", &self.model).finish_non_exhaustive()
    }
}

impl Transcriber {
    /// Load the model in `model_dir` (a model folder, or a parent such as
    /// `models/` holding one) on the CPU with `threads` threads.
    pub fn new(model_dir: impl AsRef<Path>, threads: u32) -> Result<Self, SttError> {
        let model_dir = model_dir.as_ref();
        let model = ModelFiles::detect(model_dir)?;
        let mut config = OfflineRecognizerConfig::default();
        let mc = &mut config.model_config;
        mc.num_threads = i32::try_from(threads.max(1)).unwrap_or(4);
        mc.provider = Some("cpu".into());
        mc.debug = false;
        match &model {
            ModelFiles::Transducer { encoder, decoder, joiner, tokens, nemo } => {
                mc.transducer = OfflineTransducerModelConfig {
                    encoder: path_string(encoder),
                    decoder: path_string(decoder),
                    joiner: path_string(joiner),
                };
                mc.tokens = path_string(tokens);
                if *nemo {
                    mc.model_type = Some("nemo_transducer".into());
                }
            }
            ModelFiles::Whisper { encoder, decoder, tokens } => {
                mc.whisper = OfflineWhisperModelConfig {
                    encoder: path_string(encoder),
                    decoder: path_string(decoder),
                    language: Some("en".into()),
                    task: Some("transcribe".into()),
                    ..OfflineWhisperModelConfig::default()
                };
                mc.tokens = path_string(tokens);
            }
        }
        config.decoding_method = Some("greedy_search".into());
        tracing::info!(?model, threads, "loading speech model");
        let recognizer = OfflineRecognizer::create(&config).ok_or_else(|| SttError::ModelLoad(model_dir.to_path_buf()))?;
        Ok(Self { recognizer, model })
    }

    /// The model files in use.
    pub fn model(&self) -> &ModelFiles {
        &self.model
    }

    /// Transcribe 16 kHz mono f32 samples in [-1, 1]. Returns the text as the
    /// model writes it (Parakeet adds casing and punctuation), trimmed.
    pub fn transcribe(&self, samples_16k_mono: &[f32]) -> Result<String, SttError> {
        if samples_16k_mono.is_empty() {
            return Ok(String::new());
        }
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(SAMPLE_RATE as i32, samples_16k_mono);
        self.recognizer.decode(&stream);
        let result = stream.get_result().ok_or(SttError::NoResult)?;
        Ok(result.text.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ultron-stt-model-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("mkdir");
        d
    }

    fn touch(dir: &Path, names: &[&str]) {
        for n in names {
            std::fs::write(dir.join(n), b"").expect("touch");
        }
    }

    #[test]
    fn detects_parakeet_in_parent_and_prefers_int8() {
        let root = tmpdir("parent");
        let m = root.join(DEFAULT_MODEL_DIR_NAME);
        std::fs::create_dir_all(&m).expect("mkdir");
        touch(&m, &["encoder.onnx", "encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"]);
        let found = ModelFiles::detect(&root).expect("detect");
        std::fs::remove_dir_all(&root).ok();
        match found {
            ModelFiles::Transducer { encoder, nemo, .. } => {
                assert!(nemo);
                assert!(encoder.ends_with("encoder.int8.onnx"));
            }
            other => panic!("wrong kind {other:?}"),
        }
    }

    #[test]
    fn detects_whisper() {
        let root = tmpdir("w");
        let m = root.join("sherpa-onnx-whisper-base.en");
        std::fs::create_dir_all(&m).expect("mkdir");
        touch(&m, &["base.en-encoder.int8.onnx", "base.en-decoder.int8.onnx", "base.en-tokens.txt"]);
        let found = ModelFiles::detect(&m).expect("detect");
        std::fs::remove_dir_all(&root).ok();
        assert!(matches!(found, ModelFiles::Whisper { .. }));
    }

    #[test]
    fn missing_model_is_clear_error() {
        let root = tmpdir("empty");
        let err = Transcriber::new(&root, 2).expect_err("no model");
        std::fs::remove_dir_all(&root).ok();
        assert!(matches!(err, SttError::ModelNotFound { .. }));
        assert!(err.to_string().contains("fetch-models.ps1"));
    }
}
