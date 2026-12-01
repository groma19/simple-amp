//! RBJ "Audio EQ Cookbook" biquads, transposed direct form II.

use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coeffs {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl Coeffs {
    pub const IDENTITY: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    fn norm(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }

    fn w0(fs: f32, f: f32) -> (f32, f32) {
        let w0 = 2.0 * PI * (f / fs).clamp(1e-5, 0.49);
        (w0.cos(), w0.sin())
    }

    pub fn lowpass(fs: f32, f: f32, q: f32) -> Self {
        let (c, s) = Self::w0(fs, f);
        let alpha = s / (2.0 * q);
        Self::norm((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    pub fn highpass(fs: f32, f: f32, q: f32) -> Self {
        let (c, s) = Self::w0(fs, f);
        let alpha = s / (2.0 * q);
        Self::norm((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha)
    }

    pub fn peaking(fs: f32, f: f32, q: f32, db: f32) -> Self {
        let (c, s) = Self::w0(fs, f);
        let a = 10f32.powf(db / 40.0);
        let alpha = s / (2.0 * q);
        Self::norm(
            1.0 + alpha * a,
            -2.0 * c,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * c,
            1.0 - alpha / a,
        )
    }

    /// Low shelf with slope S = 1.
    pub fn low_shelf(fs: f32, f: f32, db: f32) -> Self {
        let (c, s) = Self::w0(fs, f);
        let a = 10f32.powf(db / 40.0);
        let alpha = s / 2.0 * 2f32.sqrt();
        let sa = 2.0 * a.sqrt() * alpha;
        Self::norm(
            a * ((a + 1.0) - (a - 1.0) * c + sa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - sa),
            (a + 1.0) + (a - 1.0) * c + sa,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - sa,
        )
    }

    /// High shelf with slope S = 1.
    pub fn high_shelf(fs: f32, f: f32, db: f32) -> Self {
        let (c, s) = Self::w0(fs, f);
        let a = 10f32.powf(db / 40.0);
        let alpha = s / 2.0 * 2f32.sqrt();
        let sa = 2.0 * a.sqrt() * alpha;
        Self::norm(
            a * ((a + 1.0) + (a - 1.0) * c + sa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - sa),
            (a + 1.0) - (a - 1.0) * c + sa,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - sa,
        )
    }

    /// Magnitude response in dB at frequency `f` (for tests and plotting).
    pub fn magnitude_db(&self, fs: f32, f: f32) -> f32 {
        let w = 2.0 * std::f64::consts::PI * f as f64 / fs as f64;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let (b0, b1, b2) = (self.b0 as f64, self.b1 as f64, self.b2 as f64);
        let (a1, a2) = (self.a1 as f64, self.a2 as f64);
        let nr = b0 + b1 * c1 + b2 * c2;
        let ni = -(b1 * s1 + b2 * s2);
        let dr = 1.0 + a1 * c1 + a2 * c2;
        let di = -(a1 * s1 + a2 * s2);
        (10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()) as f32
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    pub c: Coeffs,
    z1: f32,
    z2: f32,
}

impl Default for Biquad {
    fn default() -> Self {
        Self::new(Coeffs::IDENTITY)
    }
}

impl Biquad {
    pub fn new(c: Coeffs) -> Self {
        Self { c, z1: 0.0, z2: 0.0 }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let c = &self.c;
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FS: f32 = 48_000.0;

    #[test]
    fn peaking_hits_target_gain_at_center() {
        let c = Coeffs::peaking(FS, 700.0, 0.8, 9.0);
        assert!((c.magnitude_db(FS, 700.0) - 9.0).abs() < 0.05);
        assert!(c.magnitude_db(FS, 20.0).abs() < 0.3);
    }

    #[test]
    fn shelves_reach_their_gain() {
        let lo = Coeffs::low_shelf(FS, 120.0, -12.0);
        assert!((lo.magnitude_db(FS, 20.0) + 12.0).abs() < 0.6);
        assert!(lo.magnitude_db(FS, 5000.0).abs() < 0.1);
        let hi = Coeffs::high_shelf(FS, 3200.0, 12.0);
        assert!((hi.magnitude_db(FS, 18000.0) - 12.0).abs() < 0.6);
        assert!(hi.magnitude_db(FS, 100.0).abs() < 0.1);
    }

    #[test]
    fn lowpass_and_highpass_are_minus_3db_at_cutoff() {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        assert!((Coeffs::lowpass(FS, 5000.0, q).magnitude_db(FS, 5000.0) + 3.01).abs() < 0.05);
        assert!((Coeffs::highpass(FS, 80.0, q).magnitude_db(FS, 80.0) + 3.01).abs() < 0.05);
    }

    #[test]
    fn processing_matches_magnitude() {
        // Drive a 1 kHz sine through a +6 dB peak and measure the steady-state amplitude.
        let mut bq = Biquad::new(Coeffs::peaking(FS, 1000.0, 1.0, 6.0));
        let mut peak = 0f32;
        for n in 0..48_000 {
            let y = bq.process((2.0 * PI * 1000.0 * n as f32 / FS).sin());
            if n > 24_000 {
                peak = peak.max(y.abs());
            }
        }
        assert!((20.0 * peak.log10() - 6.0).abs() < 0.1, "peak {peak}");
    }
}
