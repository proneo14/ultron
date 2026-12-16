//! WAV loading (hound) into 16 kHz mono f32, ready for the recogniser.

use std::path::Path;

use crate::resample::{downmix_to_mono, resample};
use crate::{SttError, SAMPLE_RATE};

/// Decoded audio: mono f32 samples in [-1, 1] at `sample_rate`.
#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl Audio {
    /// Duration in seconds.
    pub fn seconds(&self) -> f32 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.samples.len() as f32 / self.sample_rate as f32
        }
    }
}

/// Read a PCM (8/16/24/32-bit int) or float WAV, down-mix to mono and resample
/// to 16 kHz.
pub fn load_wav_16k_mono(path: impl AsRef<Path>) -> Result<Audio, SttError> {
    let path = path.as_ref();
    let wav_err = |source| SttError::Wav { path: path.to_path_buf(), source };
    let mut reader = hound::WavReader::open(path).map_err(wav_err)?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels);
    if channels == 0 {
        return Err(SttError::WavFormat { path: path.to_path_buf(), detail: "0 channels".into() });
    }
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>().map_err(wav_err)?,
        hound::SampleFormat::Int => {
            if !(1..=32).contains(&spec.bits_per_sample) {
                return Err(SttError::WavFormat {
                    path: path.to_path_buf(),
                    detail: format!("{} bits per sample", spec.bits_per_sample),
                });
            }
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()
                .map_err(wav_err)?
        }
    };
    let mono = downmix_to_mono(&interleaved, channels);
    Ok(Audio { samples: resample(&mono, spec.sample_rate, SAMPLE_RATE), sample_rate: SAMPLE_RATE })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path, spec: hound::WavSpec, frames: usize) {
        let mut w = hound::WavWriter::create(path, spec).expect("create");
        for i in 0..frames * usize::from(spec.channels) {
            let v = ((i % 100) as f32 / 100.0) - 0.5;
            match spec.sample_format {
                hound::SampleFormat::Float => w.write_sample(v).expect("w"),
                hound::SampleFormat::Int => w.write_sample((v * 32767.0) as i16).expect("w"),
            }
        }
        w.finalize().expect("finalize");
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("ultron-stt-{}-{name}", std::process::id()))
    }

    #[test]
    fn loads_16k_mono_i16_unchanged_length() {
        let p = tmp("a.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        write_wav(&p, spec, 1_600);
        let a = load_wav_16k_mono(&p).expect("load");
        std::fs::remove_file(&p).ok();
        assert_eq!(a.sample_rate, 16_000);
        assert_eq!(a.samples.len(), 1_600);
        assert!((a.seconds() - 0.1).abs() < 1e-6);
        assert!(a.samples.iter().all(|v| (-1.0..=1.0).contains(v)));
        assert!((a.samples[0] + 0.5).abs() < 1e-3);
    }

    #[test]
    fn converts_stereo_48k_float() {
        let p = tmp("b.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        write_wav(&p, spec, 4_800);
        let a = load_wav_16k_mono(&p).expect("load");
        std::fs::remove_file(&p).ok();
        assert_eq!(a.samples.len(), 1_600);
    }

    #[test]
    fn missing_file_is_error() {
        assert!(matches!(load_wav_16k_mono(tmp("does-not-exist.wav")), Err(SttError::Wav { .. })));
    }
}
