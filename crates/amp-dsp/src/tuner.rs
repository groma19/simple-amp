//! Pitch detection for the tuner (YIN, de Cheveigné & Kawahara 2002).
//!
//! Not real-time-callback code: it costs O(window × max lag) per call, so run it on a
//! non-audio thread. Buffers are allocated once in `new`, so calling `detect` never allocates.

/// Lowest detectable pitch. Covers drop-D/C tunings (low C ≈ 65 Hz).
pub const MIN_HZ: f32 = 60.0;
/// Highest detectable pitch (well above the high-E string's 12th fret, 659 Hz).
pub const MAX_HZ: f32 = 1_200.0;

/// Cumulative-mean-normalized difference threshold; lower = stricter.
const THRESHOLD: f32 = 0.15;
/// Below this RMS the input counts as silence (≈ −55 dBFS).
const MIN_RMS: f32 = 0.0018;

pub struct PitchDetector {
    fs: f32,
    window: usize,
    tau_min: usize,
    tau_max: usize,
    cmnd: Vec<f32>,
}

impl PitchDetector {
    pub fn new(fs: f32) -> Self {
        let tau_max = (fs / MIN_HZ).ceil() as usize;
        let tau_min = ((fs / MAX_HZ).floor() as usize).max(2);
        // Integration window ≈ two periods of the lowest note.
        let window = 2 * tau_max;
        Self { fs, window, tau_min, tau_max, cmnd: vec![0.0; tau_max + 2] }
    }

    /// Samples `detect` needs; pass at least this many (extra older samples are ignored).
    pub fn required_len(&self) -> usize {
        self.window + self.tau_max + 2
    }

    /// Fundamental frequency in Hz of the newest `required_len()` samples, or `None` when the
    /// input is silent or not clearly pitched.
    pub fn detect(&mut self, samples: &[f32]) -> Option<f32> {
        let need = self.required_len();
        if samples.len() < need {
            return None;
        }
        let x = &samples[samples.len() - need..];
        let w = self.window;

        let rms = (x[..w].iter().map(|v| v * v).sum::<f32>() / w as f32).sqrt();
        if rms < MIN_RMS {
            return None;
        }

        // Difference function, then cumulative-mean normalization (steps 2–3 of YIN).
        self.cmnd[0] = 1.0;
        let mut running = 0.0f32;
        for tau in 1..=self.tau_max + 1 {
            let d: f32 = x[..w].iter().zip(&x[tau..tau + w]).map(|(a, b)| (a - b) * (a - b)).sum();
            running += d;
            self.cmnd[tau] = if running > 0.0 { d * tau as f32 / running } else { 1.0 };
        }

        // Step 4: first dip under the threshold, followed down to its local minimum.
        let mut best = None;
        let mut tau = self.tau_min;
        while tau <= self.tau_max {
            if self.cmnd[tau] < THRESHOLD {
                while tau < self.tau_max && self.cmnd[tau + 1] < self.cmnd[tau] {
                    tau += 1;
                }
                best = Some(tau);
                break;
            }
            tau += 1;
        }
        let tau = best?;

        // Step 5: parabolic interpolation for sub-sample accuracy.
        let (a, b, c) = (self.cmnd[tau - 1], self.cmnd[tau], self.cmnd[tau + 1]);
        let denom = a - 2.0 * b + c;
        let shift = if denom.abs() > 1e-12 { (0.5 * (a - c) / denom).clamp(-0.5, 0.5) } else { 0.0 };
        Some(self.fs / (tau as f32 + shift))
    }
}

const NAMES: [&str; 12] = ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"];

/// Nearest equal-tempered note to a frequency (A4 = 440 Hz).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// MIDI note number (A4 = 69, low E = 40).
    pub midi: i32,
    /// Deviation from that note, −50 ..= +50 cents.
    pub cents: f32,
}

impl Note {
    pub fn from_hz(hz: f32) -> Self {
        let m = midi_from_hz(hz);
        let midi = m.round() as i32;
        Self { midi, cents: (m - midi as f32) * 100.0 }
    }
    pub fn name(&self) -> &'static str {
        NAMES[self.midi.rem_euclid(12) as usize]
    }
    pub fn octave(&self) -> i32 {
        self.midi.div_euclid(12) - 1
    }
}

/// Fractional MIDI note number.
pub fn midi_from_hz(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const FS: f32 = 48_000.0;

    /// Guitar-like test tone: decaying harmonic series (strong 2nd harmonic).
    fn pluck(f: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| {
                let t = n as f32 / FS;
                [1.0, 0.8, 0.5, 0.3, 0.2].iter().enumerate().map(|(k, a)| a * (2.0 * PI * f * (k + 1) as f32 * t).sin()).sum::<f32>()
                    * 0.1
            })
            .collect()
    }

    #[test]
    fn detects_guitar_strings_within_one_cent() {
        let mut d = PitchDetector::new(FS);
        for f in [82.41, 110.0, 146.83, 196.0, 246.94, 329.63, 659.26, 73.42] {
            let got = d.detect(&pluck(f, d.required_len())).unwrap_or_else(|| panic!("no pitch for {f}"));
            let cents = 1200.0 * (got / f).log2();
            assert!(cents.abs() < 1.0, "{f} Hz → {got} Hz ({cents:+.2} c)");
        }
    }

    #[test]
    fn silence_has_no_pitch() {
        let mut d = PitchDetector::new(FS);
        assert_eq!(d.detect(&vec![0.0; d.required_len()]), None);
        assert_eq!(d.detect(&[0.1; 10]), None); // too short
    }

    #[test]
    fn noise_has_no_pitch() {
        let mut d = PitchDetector::new(FS);
        let mut seed = 1u32;
        let noise: Vec<f32> = (0..d.required_len())
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
            })
            .collect();
        assert_eq!(d.detect(&noise), None);
    }

    #[test]
    fn note_names() {
        let n = Note::from_hz(82.41);
        assert_eq!((n.name(), n.octave(), n.midi), ("E", 2, 40));
        assert!(n.cents.abs() < 1.0);
        let n = Note::from_hz(440.0 * 2f32.powf(0.2 / 12.0)); // A4 + 20 c
        assert_eq!((n.name(), n.octave()), ("A", 4));
        assert!((n.cents - 20.0).abs() < 0.1);
        let n = Note::from_hz(277.18);
        assert_eq!((n.name(), n.octave()), ("C♯", 4));
    }
}
