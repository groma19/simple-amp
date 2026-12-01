//! Mono room reverb: Schroeder/Moorer topology as in Freeverb (8 damped combs → 4 allpasses).
//! All buffers are allocated in `new`, so `process` is real-time safe.

/// Freeverb's delay lengths at 44.1 kHz; scaled to the actual sample rate.
const COMB_TUNING: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNING: [usize; 4] = [556, 441, 341, 225];

const FEEDBACK: f32 = 0.82; // decay time (~1.5 s)
const DAMP: f32 = 0.3; // high-frequency absorption in the tail
const INPUT_GAIN: f32 = 0.015;
const WET_GAIN: f32 = 1.6;

/// Values this small are flushed to zero so decaying tails don't hit slow denormal math.
const DENORMAL: f32 = 1e-15;

struct Comb {
    buf: Vec<f32>,
    pos: usize,
    lp: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len.max(1)], pos: 0, lp: 0.0 }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.buf[self.pos];
        self.lp = y + DAMP * (self.lp - y);
        if self.lp.abs() < DENORMAL {
            self.lp = 0.0;
        }
        self.buf[self.pos] = x + FEEDBACK * self.lp;
        self.pos = if self.pos + 1 == self.buf.len() { 0 } else { self.pos + 1 };
        y
    }
}

struct Allpass {
    buf: Vec<f32>,
    pos: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len.max(1)], pos: 0 }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.pos];
        let b = if b.abs() < DENORMAL { 0.0 } else { b };
        self.buf[self.pos] = x + 0.5 * b;
        self.pos = if self.pos + 1 == self.buf.len() { 0 } else { self.pos + 1 };
        b - x
    }
}

pub struct Reverb {
    combs: [Comb; 8],
    allpasses: [Allpass; 4],
}

impl Reverb {
    pub fn new(fs: f32) -> Self {
        let scale = |n: usize| ((n as f32) * fs / 44_100.0).round() as usize;
        Self {
            combs: COMB_TUNING.map(|n| Comb::new(scale(n))),
            allpasses: ALLPASS_TUNING.map(|n| Allpass::new(scale(n))),
        }
    }

    pub fn reset(&mut self) {
        for c in &mut self.combs {
            c.buf.fill(0.0);
            c.lp = 0.0;
        }
        for a in &mut self.allpasses {
            a.buf.fill(0.0);
        }
    }

    /// Returns the wet signal only (add it to the dry signal).
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let input = x * INPUT_GAIN;
        let mut y = 0.0;
        for c in &mut self.combs {
            y += c.process(input);
        }
        for a in &mut self.allpasses {
            y = a.process(y);
        }
        y * WET_GAIN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_stays_silent() {
        let mut r = Reverb::new(48_000.0);
        assert!((0..48_000).all(|_| r.process(0.0) == 0.0));
    }

    #[test]
    fn impulse_has_a_tail_that_decays() {
        let mut r = Reverb::new(48_000.0);
        let out: Vec<f32> = (0..48_000 * 4).map(|n| r.process(if n == 0 { 1.0 } else { 0.0 })).collect();
        let energy = |a: usize, b: usize| out[a..b].iter().map(|v| v * v).sum::<f32>();
        let early = energy(2_400, 26_400); // 50–550 ms
        let late = energy(144_000, 168_000); // 3.0–3.5 s
        assert!(early > 1e-6, "no tail");
        assert!(late < early * 1e-3, "tail doesn't decay: early {early} late {late}");
        assert!(out.iter().all(|v| v.is_finite() && v.abs() < 1.0));
    }
}
