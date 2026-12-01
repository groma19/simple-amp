//! Bass / Middle / Treble and the cabinet simulator.

use crate::biquad::{Biquad, Coeffs};

pub const BASS_HZ: f32 = 120.0;
pub const MID_HZ: f32 = 700.0;
pub const MID_Q: f32 = 0.8;
pub const TREBLE_HZ: f32 = 3_200.0;

pub struct ToneStack {
    fs: f32,
    bass: Biquad,
    mid: Biquad,
    treble: Biquad,
    last: [f32; 3],
}

impl ToneStack {
    pub fn new(fs: f32) -> Self {
        let mut t = Self {
            fs,
            bass: Biquad::default(),
            mid: Biquad::default(),
            treble: Biquad::default(),
            last: [f32::NAN; 3],
        };
        t.set(0.0, 0.0, 0.0);
        t
    }

    /// Gains in dB. Recomputes coefficients only when something changed.
    pub fn set(&mut self, bass_db: f32, mid_db: f32, treble_db: f32) {
        let fs = self.fs;
        if bass_db != self.last[0] {
            self.bass.c = Coeffs::low_shelf(fs, BASS_HZ, bass_db);
        }
        if mid_db != self.last[1] {
            self.mid.c = Coeffs::peaking(fs, MID_HZ, MID_Q, mid_db);
        }
        if treble_db != self.last[2] {
            self.treble.c = Coeffs::high_shelf(fs, TREBLE_HZ, treble_db);
        }
        self.last = [bass_db, mid_db, treble_db];
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        self.treble.process(self.mid.process(self.bass.process(x)))
    }

    pub fn reset(&mut self) {
        self.bass.reset();
        self.mid.reset();
        self.treble.reset();
    }
}

/// A rough 1×12" guitar cabinet: no lows below ~80 Hz, a low resonance, slight mid scoop,
/// presence bump and a steep roll-off above ~5 kHz (speakers don't reproduce fizz).
pub struct Cab {
    stages: [Biquad; 6],
}

impl Cab {
    pub fn new(fs: f32) -> Self {
        let sqrt_half = std::f32::consts::FRAC_1_SQRT_2;
        Self {
            stages: [
                Biquad::new(Coeffs::highpass(fs, 80.0, sqrt_half)),
                Biquad::new(Coeffs::peaking(fs, 110.0, 1.2, 3.0)),
                Biquad::new(Coeffs::peaking(fs, 500.0, 1.0, -3.0)),
                Biquad::new(Coeffs::peaking(fs, 2_500.0, 1.2, 2.5)),
                // 4th-order Butterworth low-pass = two biquads with these Qs.
                Biquad::new(Coeffs::lowpass(fs, 5_000.0, 0.541_196)),
                Biquad::new(Coeffs::lowpass(fs, 5_000.0, 1.306_563)),
            ],
        }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        self.stages.iter_mut().fold(x, |acc, s| s.process(acc))
    }

    pub fn reset(&mut self) {
        self.stages.iter_mut().for_each(Biquad::reset);
    }

    /// Combined magnitude response in dB (for tests / plots).
    pub fn magnitude_db(&self, fs: f32, f: f32) -> f32 {
        self.stages.iter().map(|s| s.c.magnitude_db(fs, f)).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FS: f32 = 48_000.0;

    #[test]
    fn flat_tone_stack_is_flat() {
        let t = ToneStack::new(FS);
        for f in [50.0, 300.0, 1000.0, 5000.0, 15000.0] {
            let db = t.bass.c.magnitude_db(FS, f) + t.mid.c.magnitude_db(FS, f) + t.treble.c.magnitude_db(FS, f);
            assert!(db.abs() < 0.01, "{f} Hz: {db} dB");
        }
    }

    #[test]
    fn cab_cuts_lows_and_highs() {
        let c = Cab::new(FS);
        assert!(c.magnitude_db(FS, 30.0) < -15.0);
        assert!(c.magnitude_db(FS, 12_000.0) < -25.0);
        assert!(c.magnitude_db(FS, 1_000.0).abs() < 3.0);
    }
}
