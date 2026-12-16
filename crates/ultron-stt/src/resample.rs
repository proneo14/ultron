//! Band-limited sample-rate conversion and channel down-mixing.
//!
//! The resampler is a windowed-sinc (Blackman) interpolator. For rational
//! ratios with a small denominator (all the usual device rates: 48 k, 44.1 k,
//! 32 k, 22.05 k, 8 k -> 16 k) the filter is precomputed as a polyphase
//! table; other ratios compute the taps on the fly.

use std::f64::consts::PI;

/// Zero crossings of the sinc on each side of the centre tap (at the output
/// rate when down-sampling). More means a sharper anti-alias filter.
const ZERO_CROSSINGS: f64 = 16.0;
/// Cut-off as a fraction of the lower Nyquist frequency, leaving room for the
/// filter's transition band so little aliases back.
const ROLLOFF: f64 = 0.92;
/// Largest number of polyphase rows we are willing to precompute.
const MAX_PHASES: u64 = 4096;

/// Average interleaved frames down to mono. A trailing partial frame is dropped.
pub fn downmix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    let scale = 1.0 / channels as f32;
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() * scale)
        .collect()
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn blackman(u: f64) -> f64 {
    // u in [-1, 1]
    0.42 + 0.5 * (PI * u).cos() + 0.08 * (2.0 * PI * u).cos()
}

/// Low-pass kernel value at distance `x` input samples from the centre.
fn kernel(x: f64, cutoff: f64, half_width: f64) -> f64 {
    if x.abs() >= half_width {
        return 0.0;
    }
    let y = cutoff * x;
    let sinc = if y.abs() < 1e-12 { 1.0 } else { (PI * y).sin() / (PI * y) };
    cutoff * sinc * blackman(x / half_width)
}

/// Resample mono `input` from `from_hz` to `to_hz`.
///
/// Returns `ceil(len * to / from)` samples. Samples outside the input are
/// treated as zero. A zero rate yields an empty vector.
pub fn resample(input: &[f32], from_hz: u32, to_hz: u32) -> Vec<f32> {
    if from_hz == 0 || to_hz == 0 || input.is_empty() {
        return Vec::new();
    }
    if from_hz == to_hz {
        return input.to_vec();
    }
    let g = gcd(u64::from(from_hz), u64::from(to_hz));
    let up = u64::from(to_hz) / g; // L
    let down = u64::from(from_hz) / g; // M
    let out_len = (input.len() as u64 * up).div_ceil(down) as usize;

    let cutoff = ROLLOFF * (up as f64 / down as f64).min(1.0);
    let half_width = ZERO_CROSSINGS / cutoff;
    let reach = half_width.ceil() as i64; // taps cover offsets -(reach-1) ..= reach
    let taps = (2 * reach) as usize;

    let weights_for = |frac: f64, row: &mut [f64]| {
        let mut sum = 0.0;
        for (i, w) in row.iter_mut().enumerate() {
            let offset = i as i64 - (reach - 1);
            *w = kernel(offset as f64 - frac, cutoff, half_width);
            sum += *w;
        }
        // Normalise so DC passes with unity gain at every phase.
        if sum.abs() > 1e-12 {
            for w in row.iter_mut() {
                *w /= sum;
            }
        }
    };

    let table: Option<Vec<f64>> = (up <= MAX_PHASES).then(|| {
        let mut t = vec![0.0; up as usize * taps];
        for (p, row) in t.chunks_exact_mut(taps).enumerate() {
            weights_for(p as f64 / up as f64, row);
        }
        t
    });

    let mut scratch = vec![0.0; taps];
    let n = input.len() as i64;
    let mut out = Vec::with_capacity(out_len);
    for k in 0..out_len as u64 {
        let num = k * down;
        let base = (num / up) as i64;
        let phase = num % up;
        let row: &[f64] = match &table {
            Some(t) => &t[phase as usize * taps..(phase as usize + 1) * taps],
            None => {
                weights_for(phase as f64 / up as f64, &mut scratch);
                &scratch
            }
        };
        let first = base - (reach - 1);
        let mut acc = 0.0f64;
        for (i, w) in row.iter().enumerate() {
            let j = first + i as i64;
            if (0..n).contains(&j) {
                acc += f64::from(input[j as usize]) * w;
            }
        }
        out.push(acc as f32);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, rate: u32, secs: f64) -> Vec<f32> {
        let n = (f64::from(rate) * secs) as usize;
        (0..n)
            .map(|i| (2.0 * PI * freq * i as f64 / f64::from(rate)).sin() as f32 * 0.5)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// Max abs error vs. the ideal sine, ignoring filter edge effects.
    fn max_err_vs_ideal(out: &[f32], freq: f64, rate: u32) -> f32 {
        let ideal = sine(freq, rate, out.len() as f64 / f64::from(rate) + 0.01);
        let skip = (rate / 20) as usize; // 50 ms at each end
        out[skip..out.len() - skip]
            .iter()
            .zip(&ideal[skip..])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn identity_when_rates_match() {
        let x = sine(440.0, 16_000, 0.1);
        assert_eq!(resample(&x, 16_000, 16_000), x);
    }

    #[test]
    fn empty_and_zero_rate() {
        assert!(resample(&[], 48_000, 16_000).is_empty());
        assert!(resample(&[1.0], 0, 16_000).is_empty());
        assert!(resample(&[1.0], 48_000, 0).is_empty());
    }

    #[test]
    fn output_lengths() {
        assert_eq!(resample(&vec![0.0; 48_000], 48_000, 16_000).len(), 16_000);
        assert_eq!(resample(&vec![0.0; 44_100], 44_100, 16_000).len(), 16_000);
        assert_eq!(resample(&vec![0.0; 8_000], 8_000, 16_000).len(), 16_000);
        assert_eq!(resample(&[0.0; 4], 48_000, 16_000).len(), 2);
    }

    #[test]
    fn down_48k_keeps_in_band_sine() {
        let x = sine(1_000.0, 48_000, 0.5);
        let y = resample(&x, 48_000, 16_000);
        let err = max_err_vs_ideal(&y, 1_000.0, 16_000);
        assert!(err < 2e-3, "max error {err}");
    }

    #[test]
    fn down_44k1_keeps_in_band_sine() {
        let x = sine(3_000.0, 44_100, 0.5);
        let y = resample(&x, 44_100, 16_000);
        let err = max_err_vs_ideal(&y, 3_000.0, 16_000);
        assert!(err < 2e-3, "max error {err}");
    }

    #[test]
    fn up_8k_keeps_sine() {
        let x = sine(500.0, 8_000, 0.5);
        let y = resample(&x, 8_000, 16_000);
        let err = max_err_vs_ideal(&y, 500.0, 16_000);
        assert!(err < 2e-3, "max error {err}");
    }

    #[test]
    fn odd_ratio_uses_direct_path() {
        // 16001 / 16000 cannot be reduced: 16000 phases > MAX_PHASES.
        let x = sine(1_000.0, 16_001, 0.3);
        let y = resample(&x, 16_001, 16_000);
        let err = max_err_vs_ideal(&y, 1_000.0, 16_000);
        assert!(err < 2e-3, "max error {err}");
    }

    #[test]
    fn rejects_tone_above_new_nyquist() {
        // 12 kHz cannot exist at 16 kHz; it must be filtered, not aliased to 4 kHz.
        let x = sine(12_000.0, 48_000, 0.5);
        let y = resample(&x, 48_000, 16_000);
        let skip = 800;
        let r = rms(&y[skip..y.len() - skip]);
        assert!(r < 1e-3, "aliased rms {r}");
    }

    #[test]
    fn dc_passes() {
        let x = vec![0.25f32; 4_800];
        let y = resample(&x, 48_000, 16_000);
        for v in &y[100..y.len() - 100] {
            assert!((v - 0.25).abs() < 1e-5, "{v}");
        }
    }

    #[test]
    fn downmix() {
        assert_eq!(downmix_to_mono(&[1.0, 3.0, -1.0, 1.0, 9.0], 2), vec![2.0, 0.0]);
        assert_eq!(downmix_to_mono(&[0.5, 0.25], 1), vec![0.5, 0.25]);
        let m = downmix_to_mono(&[0.0, 0.3, 0.6], 3);
        assert_eq!(m.len(), 1);
        assert!((m[0] - 0.3).abs() < 1e-6);
    }
}
