//! Preamp drive: two asymmetric soft-clip stages running at 4× sample rate.

use crate::onepole::OnePoleLp;
use crate::oversample::{FACTOR, Oversampler};

/// Asymmetric soft clipper. The bias shifts the operating point like a tube biased off-center,
/// producing even harmonics; subtracting `tanh(bias)` keeps silence at zero.
#[inline]
pub fn soft_clip(x: f32, bias: f32) -> f32 {
    fast_tanh(x + bias) - fast_tanh(bias)
}

/// Rational tanh approximation (max error ~2e-4 within ±4.97, exact clamp beyond).
#[inline]
pub fn fast_tanh(x: f32) -> f32 {
    let x = x.clamp(-4.97, 4.97);
    let x2 = x * x;
    let num = x * (135_135.0 + x2 * (17_325.0 + x2 * (378.0 + x2)));
    let den = 135_135.0 + x2 * (62_370.0 + x2 * (3_150.0 + x2 * 28.0));
    num / den
}

const BIAS_1: f32 = 0.25;
const BIAS_2: f32 = 0.1;

pub struct Drive {
    os: Oversampler,
    interstage: OnePoleLp,
}

impl Drive {
    pub fn new(fs: f32) -> Self {
        Self { os: Oversampler::new(), interstage: OnePoleLp::new(fs * FACTOR as f32, 7_500.0) }
    }

    pub fn reset(&mut self) {
        self.os.reset();
        self.interstage.reset();
    }

    /// `g1`, `g2`: linear gains in front of stage 1 and stage 2.
    #[inline]
    pub fn process(&mut self, x: f32, g1: f32, g2: f32) -> f32 {
        let mut z = self.os.upsample(x);
        for s in &mut z {
            let a = soft_clip(*s * g1, BIAS_1);
            let a = self.interstage.process(a);
            *s = soft_clip(a * g2, BIAS_2);
        }
        self.os.downsample(z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_tanh_is_close() {
        for i in -800..=800 {
            let x = i as f32 / 100.0;
            assert!((fast_tanh(x) - x.tanh()).abs() < 1e-3, "x={x}");
        }
    }

    #[test]
    fn silence_stays_silent() {
        let mut d = Drive::new(48_000.0);
        for _ in 0..1000 {
            assert!(d.process(0.0, 100.0, 10.0).abs() < 1e-6);
        }
    }

    #[test]
    fn output_is_bounded() {
        let mut d = Drive::new(48_000.0);
        for n in 0..48_000 {
            let x = (n as f32 * 0.05).sin();
            assert!(d.process(x, 200.0, 20.0).abs() < 1.5);
        }
    }
}
