//! Energy-based voice activity detection used to trim leading and trailing
//! silence from a push-to-talk recording before it goes to the recogniser.

use std::ops::Range;

/// Tuning for [`speech_bounds`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    /// Analysis frame length in milliseconds.
    pub frame_ms: u32,
    /// A frame is speech if its level is this many dB above the noise floor
    /// (the 10th percentile frame level).
    pub threshold_above_floor_db: f32,
    /// ...and at least this loud, in dBFS. Keeps a dead-quiet recording's
    /// faint hiss from counting as speech.
    pub min_level_dbfs: f32,
    /// Speech must last at least this long to count (filters clicks).
    pub min_speech_ms: u32,
    /// Audio kept before the first and after the last speech frame, so soft
    /// onsets and word endings are not clipped.
    pub padding_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            frame_ms: 20,
            threshold_above_floor_db: 12.0,
            min_level_dbfs: -50.0,
            min_speech_ms: 60,
            padding_ms: 200,
        }
    }
}

/// Level of each frame in dBFS (RMS; a full-scale sine is about -3 dBFS).
pub fn frame_levels_db(samples: &[f32], frame_len: usize) -> Vec<f32> {
    if frame_len == 0 {
        return Vec::new();
    }
    samples
        .chunks(frame_len)
        .map(|f| {
            let ms = f.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / f.len() as f64;
            (10.0 * (ms + 1e-12).log10()) as f32
        })
        .collect()
}

/// Sample range that contains speech, padded, or `None` if nothing in the
/// recording rises above the threshold for long enough.
pub fn speech_bounds(samples: &[f32], sample_rate: u32, cfg: &VadConfig) -> Option<Range<usize>> {
    let frame_len = (sample_rate as usize * cfg.frame_ms as usize / 1000).max(1);
    let levels = frame_levels_db(samples, frame_len);
    if levels.is_empty() {
        return None;
    }

    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[sorted.len() / 10];
    let peak = sorted[sorted.len() - 1];
    // If the whole clip is speech the "floor" is speech too; never demand more
    // than `threshold` below the peak in that case.
    let threshold = (floor + cfg.threshold_above_floor_db)
        .min(peak - cfg.threshold_above_floor_db)
        .max(cfg.min_level_dbfs);

    let min_frames = (cfg.min_speech_ms.div_ceil(cfg.frame_ms.max(1)) as usize).max(1);
    let runs = speech_runs(&levels, threshold, min_frames);
    let first = runs.first()?.start;
    let last = runs.last()?.end; // exclusive, in frames

    let pad = sample_rate as usize * cfg.padding_ms as usize / 1000;
    let start = (first * frame_len).saturating_sub(pad);
    let end = (last * frame_len + pad).min(samples.len());
    Some(start..end)
}

/// Runs of at least `min_frames` consecutive frames above `threshold`.
fn speech_runs(levels: &[f32], threshold: f32, min_frames: usize) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    let mut start = None;
    for (i, &l) in levels.iter().chain(std::iter::once(&f32::NEG_INFINITY)).enumerate() {
        match (l > threshold, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= min_frames {
                    runs.push(s..i);
                }
                start = None;
            }
            _ => {}
        }
    }
    runs
}

/// `samples` with leading and trailing silence removed. Empty if no speech.
pub fn trim_silence<'a>(samples: &'a [f32], sample_rate: u32, cfg: &VadConfig) -> &'a [f32] {
    match speech_bounds(samples, sample_rate, cfg) {
        Some(r) => &samples[r],
        None => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const SR: u32 = 16_000;

    fn tone(secs: f32, amp: f32) -> Vec<f32> {
        let n = (SR as f32 * secs) as usize;
        (0..n).map(|i| amp * (2.0 * PI * 300.0 * i as f32 / SR as f32).sin()).collect()
    }

    /// Deterministic pseudo-random noise in [-amp, amp].
    fn noise(secs: f32, amp: f32, seed: u32) -> Vec<f32> {
        let mut s = seed.wrapping_mul(2_654_435_761).max(1);
        let n = (SR as f32 * secs) as usize;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    fn cat(parts: &[Vec<f32>]) -> Vec<f32> {
        parts.concat()
    }

    #[test]
    fn trims_digital_silence() {
        let x = cat(&[vec![0.0; 16_000], tone(0.5, 0.3), vec![0.0; 16_000]]);
        let cfg = VadConfig::default();
        let r = speech_bounds(&x, SR, &cfg).expect("speech");
        let pad = 3_200; // 200 ms
        assert!((r.start as i64 - (16_000 - pad) as i64).abs() <= 320, "{r:?}");
        assert!((r.end as i64 - (24_000 + pad) as i64).abs() <= 320, "{r:?}");
        assert_eq!(trim_silence(&x, SR, &cfg).len(), r.len());
    }

    #[test]
    fn trims_over_noise_floor() {
        let x = cat(&[noise(0.8, 0.003, 1), tone(0.4, 0.2), noise(0.8, 0.003, 2)]);
        let cfg = VadConfig { padding_ms: 0, ..VadConfig::default() };
        let r = speech_bounds(&x, SR, &cfg).expect("speech");
        assert!((r.start as i64 - 12_800).abs() <= 320, "{r:?}");
        assert!((r.end as i64 - 19_200).abs() <= 320, "{r:?}");
    }

    #[test]
    fn keeps_gap_between_words() {
        let x = cat(&[vec![0.0; 8_000], tone(0.3, 0.3), vec![0.0; 6_000], tone(0.3, 0.3), vec![0.0; 8_000]]);
        let cfg = VadConfig { padding_ms: 0, ..VadConfig::default() };
        let r = speech_bounds(&x, SR, &cfg).expect("speech");
        assert!(r.start.abs_diff(8_000) <= 320 && r.end.abs_diff(23_600) <= 320, "{r:?}");
    }

    #[test]
    fn silence_and_quiet_noise_have_no_speech() {
        let cfg = VadConfig::default();
        assert_eq!(speech_bounds(&vec![0.0; 16_000], SR, &cfg), None);
        assert_eq!(speech_bounds(&noise(1.0, 0.001, 7), SR, &cfg), None);
        assert_eq!(speech_bounds(&[], SR, &cfg), None);
        assert!(trim_silence(&vec![0.0; 1_000], SR, &cfg).is_empty());
    }

    #[test]
    fn ignores_short_click() {
        let mut x = vec![0.0; 16_000];
        for v in &mut x[8_000..8_200] {
            *v = 0.5; // 12.5 ms
        }
        assert_eq!(speech_bounds(&x, SR, &VadConfig::default()), None);
    }

    #[test]
    fn all_speech_is_kept() {
        let x = tone(1.0, 0.3);
        let r = speech_bounds(&x, SR, &VadConfig::default()).expect("speech");
        assert_eq!(r, 0..x.len());
    }

    #[test]
    fn levels_in_dbfs() {
        let l = frame_levels_db(&[1.0; 320], 320);
        assert!(l[0].abs() < 1e-3);
        let l = frame_levels_db(&[0.1; 320], 320);
        assert!((l[0] + 20.0).abs() < 1e-3);
        assert!(frame_levels_db(&[1.0], 0).is_empty());
    }
}
