//! First-order filters and a parameter smoother.

use std::f32::consts::PI;

/// One-pole low-pass: y += a (x − y).
#[derive(Clone, Copy, Debug, Default)]
pub struct OnePoleLp {
    a: f32,
    y: f32,
}

impl OnePoleLp {
    pub fn new(fs: f32, f: f32) -> Self {
        let mut s = Self::default();
        s.set(fs, f);
        s
    }
    pub fn set(&mut self, fs: f32, f: f32) {
        self.a = 1.0 - (-2.0 * PI * f / fs).exp();
    }
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        self.y += self.a * (x - self.y);
        self.y
    }
    pub fn reset(&mut self) {
        self.y = 0.0;
    }
}

/// One-pole high-pass (also a DC blocker at low cutoffs), bilinear-transformed.
#[derive(Clone, Copy, Debug, Default)]
pub struct OnePoleHp {
    b: f32,
    a: f32,
    x1: f32,
    y1: f32,
}

impl OnePoleHp {
    pub fn new(fs: f32, f: f32) -> Self {
        let mut s = Self::default();
        s.set(fs, f);
        s
    }
    pub fn set(&mut self, fs: f32, f: f32) {
        let k = (PI * (f / fs).clamp(1e-6, 0.49)).tan();
        self.b = 1.0 / (1.0 + k);
        self.a = (1.0 - k) / (1.0 + k);
    }
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b * (x - self.x1) + self.a * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }
}

/// Exponential smoother that glides a value toward a target (~`time_ms` to 63%).
#[derive(Clone, Copy, Debug)]
pub struct Smoother {
    coef: f32,
    pub value: f32,
}

impl Smoother {
    pub fn new(fs: f32, time_ms: f32, initial: f32) -> Self {
        Self { coef: 1.0 - (-1.0 / (time_ms * 0.001 * fs)).exp(), value: initial }
    }
    #[inline]
    pub fn next(&mut self, target: f32) -> f32 {
        self.value += self.coef * (target - self.value);
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dc_blocker_removes_dc() {
        let mut hp = OnePoleHp::new(48_000.0, 10.0);
        let mut y = 1.0;
        for _ in 0..48_000 {
            y = hp.process(1.0);
        }
        assert!(y.abs() < 1e-3);
    }

    #[test]
    fn smoother_converges() {
        let mut s = Smoother::new(48_000.0, 10.0, 0.0);
        for _ in 0..4800 {
            s.next(1.0);
        }
        assert!((s.value - 1.0).abs() < 1e-3);
    }
}
