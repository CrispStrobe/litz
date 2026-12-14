//! Deterministic FFT / THD spectral analysis and waveform math expressions.
//!
//! Operates directly on [`crate::probe::Series`] step-held `(Tick, f64)`
//! voltage/current waveforms without external dependencies, so both the CLI,
//! editor, and WASM hosts share identical spectral and math results.

use litz_core::{TICKS_PER_SEC, Tick};

/// Binary/unary math operations supported on analog probe traces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathOp {
    Add,
    Sub,
    Mul,
    Div,
    Abs,
}

impl MathOp {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "add" | "+" => Ok(Self::Add),
            "sub" | "-" => Ok(Self::Sub),
            "mul" | "*" => Ok(Self::Mul),
            "div" | "/" => Ok(Self::Div),
            "abs" => Ok(Self::Abs),
            other => Err(format!("unknown math op {other:?}; expected add/sub/mul/div/abs")),
        }
    }
}

/// Summary statistics over a step-held `(Tick, f64)` waveform.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TraceStats {
    pub count: usize,
    pub min: f64,
    pub max: f64,
    pub peak_to_peak: f64,
    pub mean: f64,
    pub rms: f64,
    /// Time-weighted integral in `value * seconds`.
    pub integral: f64,
}

/// One frequency bin from a real-input FFT.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectrumBin {
    pub hz: f64,
    pub mag_volts: f64,
    pub mag_dbv: f64,
    pub phase_deg: f64,
}

/// Full FFT + Total Harmonic Distortion (THD) report for an analog trace.
#[derive(Clone, Debug, PartialEq)]
pub struct SpectrumReport {
    pub sample_rate_hz: f64,
    pub fft_size: usize,
    pub dc_volts: f64,
    pub rms_volts: f64,
    pub fundamental_hz: f64,
    pub fundamental_mag_db: f64,
    pub thd_percent: f64,
    pub thd_db: f64,
    pub bins: Vec<SpectrumBin>,
}

/// Evaluate a pointwise math operation across two step-held waveforms.
///
/// The resulting time axis is the sorted union of both waveforms' timestamps,
/// holding each trace's most recent value between samples. Multiplying a
/// voltage trace by a current trace produces instantaneous power `V(t) * I(t)`.
pub fn eval_math_trace(
    left: &[(Tick, f64)],
    right: &[(Tick, f64)],
    op: MathOp,
) -> Vec<(Tick, f64)> {
    if left.is_empty() {
        return Vec::new();
    }
    if matches!(op, MathOp::Abs) {
        return left.iter().map(|&(t, v)| (t, v.abs())).collect();
    }
    if right.is_empty() {
        return Vec::new();
    }
    let mut times = Vec::with_capacity(left.len() + right.len());
    times.extend(left.iter().map(|&(t, _)| t));
    times.extend(right.iter().map(|&(t, _)| t));
    times.sort_unstable();
    times.dedup();

    let mut out = Vec::with_capacity(times.len());
    let mut li = 0usize;
    let mut ri = 0usize;
    for t in times {
        while li + 1 < left.len() && left[li + 1].0 <= t {
            li += 1;
        }
        while ri + 1 < right.len() && right[ri + 1].0 <= t {
            ri += 1;
        }
        if left[li].0 > t || right[ri].0 > t {
            continue;
        }
        let a = left[li].1;
        let b = right[ri].1;
        let val = match op {
            MathOp::Add => a + b,
            MathOp::Sub => a - b,
            MathOp::Mul => a * b,
            MathOp::Div => {
                if b.abs() > 1e-15 {
                    a / b
                } else {
                    0.0
                }
            }
            MathOp::Abs => a.abs(),
        };
        out.push((t, val));
    }
    out
}

/// Compute time-weighted summary statistics over a step-held waveform.
pub fn trace_stats(samples: &[(Tick, f64)]) -> TraceStats {
    if samples.is_empty() {
        return TraceStats::default();
    }
    let mut min = samples[0].1;
    let mut max = samples[0].1;
    for &(_, v) in &samples[1..] {
        min = min.min(v);
        max = max.max(v);
    }
    let total_ticks = samples
        .last()
        .unwrap()
        .0
        .saturating_sub(samples.first().unwrap().0);
    if total_ticks == 0 || samples.len() == 1 {
        let sum: f64 = samples.iter().map(|&(_, v)| v).sum();
        let sq_sum: f64 = samples.iter().map(|&(_, v)| v * v).sum();
        let n = samples.len() as f64;
        return TraceStats {
            count: samples.len(),
            min,
            max,
            peak_to_peak: max - min,
            mean: sum / n,
            rms: (sq_sum / n).sqrt(),
            integral: 0.0,
        };
    }

    let mut integral = 0.0;
    let mut sq_integral = 0.0;
    for pair in samples.windows(2) {
        let dt = pair[1].0.saturating_sub(pair[0].0) as f64 / TICKS_PER_SEC as f64;
        let v = pair[0].1;
        integral += v * dt;
        sq_integral += v * v * dt;
    }
    let duration_s = total_ticks as f64 / TICKS_PER_SEC as f64;
    TraceStats {
        count: samples.len(),
        min,
        max,
        peak_to_peak: max - min,
        mean: integral / duration_s,
        rms: (sq_integral / duration_s).sqrt(),
        integral,
    }
}

/// Resample a step-held `(Tick, f64)` series onto `n` uniform samples.
pub fn resample_uniform(samples: &[(Tick, f64)], n: usize) -> Result<(Vec<f64>, f64), String> {
    if samples.len() < 2 {
        return Err("need at least 2 analog samples for FFT".to_string());
    }
    if !n.is_power_of_two() || !(8..=65536).contains(&n) {
        return Err(format!("fft_size {n} must be a power of 2 in 8..=65536"));
    }
    let t0 = samples.first().unwrap().0;
    let t1 = samples.last().unwrap().0;
    if t1 <= t0 {
        return Err("waveform span is zero; cannot compute FFT".to_string());
    }
    let span_s = (t1 - t0) as f64 / TICKS_PER_SEC as f64;
    let sample_rate_hz = n as f64 / span_s;

    let mut out = Vec::with_capacity(n);
    let mut idx = 0usize;
    for k in 0..n {
        let target = t0 + ((u128::from(k as u64) * u128::from(t1 - t0)) / u128::from(n as u64)) as Tick;
        while idx + 1 < samples.len() && samples[idx + 1].0 <= target {
            idx += 1;
        }
        out.push(samples[idx].1);
    }
    Ok((out, sample_rate_hz))
}

/// Pure-Rust iterative Cooley-Tukey radix-2 FFT returning `(re, im)` pairs.
pub fn fft_radix2(input: &[f64]) -> Vec<(f64, f64)> {
    let n = input.len();
    assert!(n.is_power_of_two(), "FFT length must be a power of 2");
    let mut data: Vec<(f64, f64)> = input.iter().map(|&x| (x, 0.0)).collect();

    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            data.swap(i, j);
        }
    }

    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let angle_step = -std::f64::consts::TAU / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..half {
                let angle = angle_step * k as f64;
                let (sin_a, cos_a) = angle.sin_cos();
                let (tr, ti) = data[start + k + half];
                let wr = tr * cos_a - ti * sin_a;
                let wi = tr * sin_a + ti * cos_a;
                let (ur, ui) = data[start + k];
                data[start + k] = (ur + wr, ui + wi);
                data[start + k + half] = (ur - wr, ui - wi);
            }
        }
        len <<= 1;
    }
    data
}

/// Compute FFT spectrum and THD over a step-held analog waveform.
pub fn analyze_series(
    samples: &[(Tick, f64)],
    fft_size: usize,
    hann_window: bool,
) -> Result<SpectrumReport, String> {
    let (uniform, sample_rate_hz) = resample_uniform(samples, fft_size)?;
    let stats = trace_stats(samples);
    let dc_volts = uniform.iter().sum::<f64>() / fft_size as f64;

    let mut windowed = Vec::with_capacity(fft_size);
    let mut coherent_gain = 0.0;
    for (i, &v) in uniform.iter().enumerate() {
        let w = if hann_window {
            0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / fft_size as f64).cos())
        } else {
            1.0
        };
        coherent_gain += w;
        // Remove DC before windowing so spectral leakage from DC does not mask low-frequency tones.
        windowed.push((v - dc_volts) * w);
    }
    coherent_gain /= fft_size as f64;

    let spectrum = fft_radix2(&windowed);
    let half = fft_size / 2;
    let freq_res = sample_rate_hz / fft_size as f64;

    let mut bins = Vec::with_capacity(half + 1);
    for (k, &(re, im)) in spectrum.iter().take(half + 1).enumerate() {
        let raw_mag = (re * re + im * im).sqrt();
        let scale = if k == 0 || k == half {
            1.0 / (fft_size as f64 * coherent_gain)
        } else {
            2.0 / (fft_size as f64 * coherent_gain)
        };
        let mag_volts = if k == 0 {
            dc_volts.abs()
        } else {
            raw_mag * scale
        };
        let mag_dbv = 20.0 * mag_volts.max(1e-12).log10();
        let phase_deg = im.atan2(re).to_degrees();
        bins.push(SpectrumBin {
            hz: k as f64 * freq_res,
            mag_volts,
            mag_dbv,
            phase_deg,
        });
    }

    // Locate fundamental peak (excluding DC bin 0).
    let (fund_bin, fund_mag) = bins
        .iter()
        .enumerate()
        .skip(1)
        .max_by(|a, b| a.1.mag_volts.total_cmp(&b.1.mag_volts))
        .map(|(idx, bin)| (idx, bin.mag_volts))
        .unwrap_or((1, 0.0));

    let fundamental_hz = bins.get(fund_bin).map_or(0.0, |b| b.hz);
    let fundamental_mag_db = bins.get(fund_bin).map_or(-240.0, |b| b.mag_dbv);

    // Sum harmonics 2..=10 around exact integer multiples of fund_bin.
    let mut harm_sq = 0.0;
    if fund_mag > 1e-12 && fund_bin > 0 {
        for h in 2..=10usize {
            let target = fund_bin * h;
            if target > half {
                break;
            }
            // Pick local max within +/-1 bin to accommodate slight windowing spread.
            let lo = target.saturating_sub(1).max(1);
            let hi = (target + 1).min(half);
            let peak = bins[lo..=hi]
                .iter()
                .map(|b| b.mag_volts)
                .fold(0.0f64, f64::max);
            harm_sq += peak * peak;
        }
    }

    let thd_ratio = if fund_mag > 1e-12 {
        harm_sq.sqrt() / fund_mag
    } else {
        0.0
    };
    let thd_percent = thd_ratio * 100.0;
    let thd_db = 20.0 * thd_ratio.max(1e-12).log10();

    Ok(SpectrumReport {
        sample_rate_hz,
        fft_size,
        dc_volts,
        rms_volts: stats.rms,
        fundamental_hz,
        fundamental_mag_db,
        thd_percent,
        thd_db,
        bins,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_detects_1khz_sine_fundamental_and_low_thd() {
        // 16 ms window -> 16 cycles of 1 kHz, 1024 samples -> fs = 64 kHz.
        let mut samples = Vec::new();
        let total_ticks: Tick = 16_000_000;
        let steps = 1024u64;
        for i in 0..=steps {
            let t = i * total_ticks / steps;
            let secs = t as f64 / TICKS_PER_SEC as f64;
            let v = 1.65 + 1.0 * (std::f64::consts::TAU * 1_000.0 * secs).sin();
            samples.push((t, v));
        }
        let report = analyze_series(&samples, 1024, false).unwrap();
        assert!((report.dc_volts - 1.65).abs() < 0.02, "dc={}", report.dc_volts);
        assert!(
            (report.fundamental_hz - 1_000.0).abs() < 10.0,
            "f0={}",
            report.fundamental_hz
        );
        assert!(report.thd_percent < 1.0, "thd={}%", report.thd_percent);
    }

    #[test]
    fn math_mul_computes_instantaneous_power() {
        let v = vec![(0, 5.0), (100, 10.0)];
        let i = vec![(0, 0.2), (50, 0.5)];
        let p = eval_math_trace(&v, &i, MathOp::Mul);
        assert_eq!(p, vec![(0, 1.0), (50, 2.5), (100, 5.0)]);
        let stats = trace_stats(&p);
        assert!((stats.min - 1.0).abs() < 1e-9);
        assert!((stats.max - 5.0).abs() < 1e-9);
    }
}
