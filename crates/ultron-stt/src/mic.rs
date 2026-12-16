//! Push-to-talk microphone capture.
//!
//! [`PushToTalkBuffer`] is the pure part: it collects interleaved device
//! samples while recording, down-mixes to mono, caps the length, and on stop
//! resamples to 16 kHz. [`Microphone`] wires it to the default cpal input
//! device; the stream only runs between `start` and `stop`, so the Windows
//! "microphone in use" indicator is off while idle.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

use crate::resample::resample;
use crate::vad::{trim_silence, VadConfig};
use crate::{SttError, SAMPLE_RATE};

/// Default cap on one push-to-talk recording.
pub const DEFAULT_MAX_DURATION: Duration = Duration::from_secs(30);

/// A finished recording, 16 kHz mono.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    /// Samples in [-1, 1] at 16 kHz.
    pub samples: Vec<f32>,
    /// True if the user held the key past the max duration and audio was dropped.
    pub truncated: bool,
}

impl Recording {
    /// Duration of the recording.
    pub fn duration(&self) -> Duration {
        Duration::from_secs_f64(self.samples.len() as f64 / f64::from(SAMPLE_RATE))
    }

    /// The samples with leading and trailing silence removed (empty if the
    /// recording holds no speech).
    pub fn trimmed(&self, cfg: &VadConfig) -> &[f32] {
        trim_silence(&self.samples, SAMPLE_RATE, cfg)
    }
}

/// Collects audio between `start` and `stop`.
#[derive(Debug, Clone)]
pub struct PushToTalkBuffer {
    device_rate: u32,
    channels: usize,
    max_frames: usize,
    mono: Vec<f32>,
    recording: bool,
    truncated: bool,
}

impl PushToTalkBuffer {
    /// Buffer for a device delivering `channels` interleaved channels at
    /// `device_rate` Hz, keeping at most `max_duration` of audio.
    pub fn new(device_rate: u32, channels: u16, max_duration: Duration) -> Self {
        let max_frames = (max_duration.as_secs_f64() * f64::from(device_rate)) as usize;
        Self {
            device_rate,
            channels: usize::from(channels.max(1)),
            max_frames,
            mono: Vec::new(),
            recording: false,
            truncated: false,
        }
    }

    /// Begin a new recording, discarding any previous audio.
    pub fn start(&mut self) {
        self.mono.clear();
        self.mono.reserve(self.max_frames.min(self.device_rate as usize * 10));
        self.truncated = false;
        self.recording = true;
    }

    /// True between `start` and `stop`.
    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// Audio captured so far.
    pub fn duration(&self) -> Duration {
        if self.device_rate == 0 {
            return Duration::ZERO;
        }
        Duration::from_secs_f64(self.mono.len() as f64 / f64::from(self.device_rate))
    }

    /// Feed interleaved samples from the device. Ignored when not recording;
    /// anything past the max duration is dropped and flagged as truncated.
    pub fn push_interleaved(&mut self, data: &[f32]) {
        if !self.recording {
            return;
        }
        let scale = 1.0 / self.channels as f32;
        for frame in data.chunks_exact(self.channels) {
            if self.mono.len() >= self.max_frames {
                self.truncated = true;
                return;
            }
            self.mono.push(frame.iter().sum::<f32>() * scale);
        }
    }

    /// End the recording and return it resampled to 16 kHz mono.
    pub fn stop(&mut self) -> Recording {
        self.recording = false;
        let mono = std::mem::take(&mut self.mono);
        Recording { samples: resample(&mono, self.device_rate, SAMPLE_RATE), truncated: self.truncated }
    }
}

fn lock(buf: &Mutex<PushToTalkBuffer>) -> MutexGuard<'_, PushToTalkBuffer> {
    // A panic while holding the lock can only leave a partly filled buffer,
    // which is still safe to use.
    buf.lock().unwrap_or_else(|e| e.into_inner())
}

/// The default input device, captured push-to-talk style.
///
/// `cpal::Stream` is not `Send` on every platform, so keep the `Microphone`
/// on the thread that created it (the app's audio/hotkey thread).
pub struct Microphone {
    stream: cpal::Stream,
    buffer: Arc<Mutex<PushToTalkBuffer>>,
    device_name: String,
    device_rate: u32,
    channels: u16,
}

impl std::fmt::Debug for Microphone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Microphone")
            .field("device_name", &self.device_name)
            .field("device_rate", &self.device_rate)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

impl Microphone {
    /// Open the default input device in its default format. Nothing is
    /// recorded until [`Microphone::start`].
    pub fn open_default(max_duration: Duration) -> Result<Self, SttError> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| SttError::Device("no default input device".into()))?;
        let device_name = device.name().unwrap_or_else(|_| "<unknown>".into());
        let supported = device
            .default_input_config()
            .map_err(|e| SttError::Device(format!("{device_name}: {e}")))?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let buffer = Arc::new(Mutex::new(PushToTalkBuffer::new(config.sample_rate.0, config.channels, max_duration)));

        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, &config, &buffer),
            SampleFormat::I16 => build::<i16>(&device, &config, &buffer),
            SampleFormat::U16 => build::<u16>(&device, &config, &buffer),
            SampleFormat::I32 => build::<i32>(&device, &config, &buffer),
            SampleFormat::I8 => build::<i8>(&device, &config, &buffer),
            SampleFormat::U8 => build::<u8>(&device, &config, &buffer),
            SampleFormat::F64 => build::<f64>(&device, &config, &buffer),
            other => return Err(SttError::Device(format!("{device_name}: unsupported sample format {other}"))),
        }
        .map_err(|e| SttError::Device(format!("{device_name}: {e}")))?;
        // Some backends start streams on creation; keep it idle until start().
        let _ = stream.pause();

        tracing::info!(device = %device_name, rate = config.sample_rate.0, channels = config.channels, "microphone ready");
        Ok(Self { stream, buffer, device_name, device_rate: config.sample_rate.0, channels: config.channels })
    }

    /// Name of the capture device.
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Device sample rate and channel count.
    pub fn device_format(&self) -> (u32, u16) {
        (self.device_rate, self.channels)
    }

    /// Start recording (hotkey down).
    pub fn start(&self) -> Result<(), SttError> {
        lock(&self.buffer).start();
        self.stream.play().map_err(|e| SttError::Device(e.to_string()))
    }

    /// True while recording.
    pub fn is_recording(&self) -> bool {
        lock(&self.buffer).is_recording()
    }

    /// Stop recording (hotkey up) and return the audio at 16 kHz mono.
    pub fn stop(&self) -> Result<Recording, SttError> {
        let paused = self.stream.pause();
        let rec = lock(&self.buffer).stop();
        paused.map_err(|e| SttError::Device(e.to_string()))?;
        Ok(rec)
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    buffer: &Arc<Mutex<PushToTalkBuffer>>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let buffer = Arc::clone(buffer);
    let mut scratch: Vec<f32> = Vec::new();
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            scratch.clear();
            scratch.extend(data.iter().map(|&s| f32::from_sample(s)));
            lock(&buffer).push_interleaved(&scratch);
        },
        |err| tracing::warn!(%err, "microphone stream error"),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_audio_when_not_recording() {
        let mut b = PushToTalkBuffer::new(16_000, 1, DEFAULT_MAX_DURATION);
        b.push_interleaved(&[0.5; 1_000]);
        assert!(!b.is_recording());
        b.start();
        assert!(b.is_recording());
        let r = b.stop();
        assert!(r.samples.is_empty());
        assert!(!r.truncated);
    }

    #[test]
    fn records_and_downmixes_stereo() {
        let mut b = PushToTalkBuffer::new(16_000, 2, DEFAULT_MAX_DURATION);
        b.start();
        b.push_interleaved(&[1.0, 0.0, 0.5, 0.5, -1.0, 0.0]);
        assert_eq!(b.duration(), Duration::from_secs_f64(3.0 / 16_000.0));
        let r = b.stop();
        assert_eq!(r.samples, vec![0.5, 0.5, -0.5]);
        assert!(!b.is_recording());
        b.push_interleaved(&[1.0, 1.0]);
        assert_eq!(b.duration(), Duration::ZERO);
    }

    #[test]
    fn resamples_48k_to_16k() {
        let mut b = PushToTalkBuffer::new(48_000, 1, DEFAULT_MAX_DURATION);
        b.start();
        for _ in 0..10 {
            b.push_interleaved(&[0.1; 4_800]);
        }
        let r = b.stop();
        assert_eq!(r.samples.len(), 16_000);
        assert!((r.duration().as_secs_f64() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn caps_at_max_duration() {
        let mut b = PushToTalkBuffer::new(16_000, 1, Duration::from_millis(500));
        b.start();
        for _ in 0..10 {
            b.push_interleaved(&[0.2; 1_600]);
        }
        let r = b.stop();
        assert_eq!(r.samples.len(), 8_000);
        assert!(r.truncated);
    }

    #[test]
    fn start_clears_previous_take() {
        let mut b = PushToTalkBuffer::new(16_000, 1, Duration::from_millis(100));
        b.start();
        b.push_interleaved(&[0.2; 5_000]);
        b.start();
        b.push_interleaved(&[0.2; 100]);
        let r = b.stop();
        assert_eq!(r.samples.len(), 100);
        assert!(!r.truncated);
    }

    #[test]
    fn recording_trim_uses_vad() {
        let mut samples = vec![0.0; 16_000];
        for (i, s) in samples[6_000..10_000].iter_mut().enumerate() {
            *s = 0.3 * (i as f32 * 0.1).sin();
        }
        let r = Recording { samples, truncated: false };
        let t = r.trimmed(&VadConfig { padding_ms: 0, ..VadConfig::default() });
        assert!(t.len().abs_diff(4_000) <= 640, "{}", t.len());
    }
}
