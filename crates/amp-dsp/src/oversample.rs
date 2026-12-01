//! 4× oversampling with a Kaiser-windowed-sinc polyphase FIR.
//!
//! Distortion creates harmonics far above Nyquist; without oversampling they fold back as
//! inharmonic "fizz". We upsample 4×, clip at 192 kHz, low-pass, then decimate.

pub const FACTOR: usize = 4;
const TAPS: usize = 96;
const PHASE_TAPS: usize = TAPS / FACTOR;
/// Cutoff in cycles per oversampled sample (0.095 × 192 kHz ≈ 18 kHz).
const CUTOFF: f64 = 0.095;
const KAISER_BETA: f64 = 7.0;

/// Latency added by one upsample + downsample round trip, in base-rate samples.
pub const LATENCY_SAMPLES: usize = (TAPS - 1) / FACTOR;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

fn design_lowpass() -> [f32; TAPS] {
    let mut h = [0f64; TAPS];
    let mid = (TAPS - 1) as f64 / 2.0;
    for (i, v) in h.iter_mut().enumerate() {
        let t = i as f64 - mid;
        let x = 2.0 * CUTOFF * t;
        let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
        let r = 2.0 * i as f64 / (TAPS - 1) as f64 - 1.0;
        let w = bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(KAISER_BETA);
        *v = 2.0 * CUTOFF * sinc * w;
    }
    let sum: f64 = h.iter().sum();
    h.map(|v| (v / sum) as f32)
}

pub struct Oversampler {
    /// Polyphase upsampling taps, pre-multiplied by FACTOR to keep unity gain.
    up_phases: [[f32; PHASE_TAPS]; FACTOR],
    down_taps: [f32; TAPS],
    up_hist: [f32; 2 * PHASE_TAPS],
    up_pos: usize,
    down_hist: [f32; 2 * TAPS],
    down_pos: usize,
}

impl Default for Oversampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Oversampler {
    pub fn new() -> Self {
        let h = design_lowpass();
        let mut up_phases = [[0f32; PHASE_TAPS]; FACTOR];
        for (p, phase) in up_phases.iter_mut().enumerate() {
            for (k, tap) in phase.iter_mut().enumerate() {
                *tap = h[k * FACTOR + p] * FACTOR as f32;
            }
        }
        Self {
            up_phases,
            down_taps: h,
            up_hist: [0.0; 2 * PHASE_TAPS],
            up_pos: 0,
            down_hist: [0.0; 2 * TAPS],
            down_pos: 0,
        }
    }

    pub fn reset(&mut self) {
        self.up_hist = [0.0; 2 * PHASE_TAPS];
        self.down_hist = [0.0; 2 * TAPS];
    }

    /// One base-rate sample in, FACTOR oversampled samples out.
    #[inline]
    pub fn upsample(&mut self, x: f32) -> [f32; FACTOR] {
        self.up_pos = (self.up_pos + PHASE_TAPS - 1) % PHASE_TAPS;
        self.up_hist[self.up_pos] = x;
        self.up_hist[self.up_pos + PHASE_TAPS] = x;
        let hist = &self.up_hist[self.up_pos..self.up_pos + PHASE_TAPS];
        let mut out = [0f32; FACTOR];
        for (o, phase) in out.iter_mut().zip(&self.up_phases) {
            *o = dot(phase, hist);
        }
        out
    }

    /// FACTOR oversampled samples in, one base-rate sample out.
    #[inline]
    pub fn downsample(&mut self, z: [f32; FACTOR]) -> f32 {
        for v in z {
            self.down_pos = (self.down_pos + TAPS - 1) % TAPS;
            self.down_hist[self.down_pos] = v;
            self.down_hist[self.down_pos + TAPS] = v;
        }
        dot(&self.down_taps, &self.down_hist[self.down_pos..self.down_pos + TAPS])
    }
}

#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    // Four accumulators let the compiler vectorise.
    let mut acc = [0f32; 4];
    for (ca, cb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for i in 0..4 {
            acc[i] += ca[i] * cb[i];
        }
    }
    acc.iter().sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn round_trip_gain(freq: f32) -> f32 {
        let fs = 48_000.0;
        let mut os = Oversampler::new();
        let mut peak = 0f32;
        for n in 0..9600 {
            let x = (2.0 * PI * freq * n as f32 / fs).sin();
            let up = os.upsample(x);
            let y = os.downsample(up);
            if n > 4800 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn passband_is_flat() {
        for f in [100.0, 1000.0, 5000.0, 12000.0] {
            let g = round_trip_gain(f);
            assert!((g - 1.0).abs() < 0.02, "{f} Hz gain {g}");
        }
    }

    #[test]
    fn stopband_is_attenuated_at_oversampled_rate() {
        // A 40 kHz tone generated *at the oversampled rate* must not survive decimation.
        let mut os = Oversampler::new();
        let mut peak = 0f32;
        for n in 0..4800 {
            let z: [f32; FACTOR] =
                std::array::from_fn(|i| (2.0 * PI * 40_000.0 * (n * FACTOR + i) as f32 / 192_000.0).sin());
            let y = os.downsample(z);
            if n > 1000 {
                peak = peak.max(y.abs());
            }
        }
        assert!(peak < 0.001, "40 kHz leaked with amplitude {peak}");
    }
}
