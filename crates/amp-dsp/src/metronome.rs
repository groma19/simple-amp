//! Metronome: a short sine "tick" on every beat, mixed on top of the amp output.

use std::f32::consts::TAU;
use std::sync::Arc;

use crate::params::Params;

const CLICK_HZ: f32 = 1500.0;
const CLICK_LEVEL: f32 = 0.25;
/// Time constant of the click's exponential decay.
const DECAY_SECS: f32 = 0.012;

pub struct Metronome {
    fs: f32,
    params: Arc<Params>,
    /// Position within the beat, in beats. `f64` so the tempo doesn't drift.
    beat: f64,
    running: bool,
    /// Click envelope (0 = silent) and oscillator phase.
    env: f32,
    phase: f32,
    decay: f32,
}

impl Metronome {
    pub fn new(fs: f32, params: Arc<Params>) -> Self {
        let decay = (-1.0 / (DECAY_SECS * fs)).exp();
        Self { fs, params, beat: 0.0, running: false, env: 0.0, phase: 0.0, decay }
    }

    /// Add the click to a mono buffer.
    pub fn mix_into(&mut self, buf: &mut [f32]) {
        let on = self.params.metronome();
        if on && !self.running {
            self.beat = 1.0; // First click right away.
        }
        self.running = on;
        // Tempo changes only alter the speed, so the current beat stretches instead of restarting.
        let step = self.params.bpm() as f64 / 60.0 / self.fs as f64;

        for s in buf {
            if on {
                if self.beat >= 1.0 {
                    self.beat -= 1.0;
                    self.env = 1.0;
                    self.phase = 0.0;
                }
                self.beat += step;
            }
            if self.env > 0.0 {
                // Switching off lets the current click decay, so it never cuts off harshly.
                *s = (*s + CLICK_LEVEL * self.env * (TAU * self.phase).sin()).clamp(-1.0, 1.0);
                self.phase = (self.phase + CLICK_HZ / self.fs).fract();
                self.env *= self.decay;
                if self.env < 1e-4 {
                    self.env = 0.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: usize = 48_000;

    fn render(m: &mut Metronome, samples: usize) -> Vec<f32> {
        let mut buf = vec![0.0; samples];
        for c in buf.chunks_mut(100) {
            m.mix_into(c);
        }
        buf
    }

    /// Sample positions where sound starts after at least 50 ms of silence.
    fn onsets(x: &[f32]) -> Vec<usize> {
        let mut out = Vec::new();
        let mut quiet = FS / 20;
        for (n, v) in x.iter().enumerate() {
            if v.abs() > 1e-3 {
                if quiet >= FS / 20 {
                    out.push(n);
                }
                quiet = 0;
            } else {
                quiet += 1;
            }
        }
        out
    }

    #[test]
    fn off_is_silent() {
        let mut m = Metronome::new(FS as f32, Arc::new(Params::default()));
        assert!(render(&mut m, FS).iter().all(|v| *v == 0.0));
    }

    #[test]
    fn clicks_at_the_set_tempo() {
        for bpm in [30, 97, 120, 300] {
            let p = Arc::new(Params::default());
            p.set_bpm(bpm);
            p.set_metronome(true);
            let on = onsets(&render(&mut Metronome::new(FS as f32, p), 10 * FS));
            assert!(on[0] < 10, "first click should be immediate");
            let interval = 60.0 * FS as f64 / bpm as f64;
            for (k, n) in on.iter().enumerate() {
                let want = on[0] as f64 + k as f64 * interval;
                assert!((*n as f64 - want).abs() <= 2.0, "{bpm} BPM: click {k} at {n}, want {want}");
            }
            assert_eq!(on.len(), (10.0 * FS as f64 / interval).ceil() as usize);
        }
    }

    #[test]
    fn switching_off_stops_the_clicks() {
        let p = Arc::new(Params::default());
        p.set_metronome(true);
        let mut m = Metronome::new(FS as f32, p.clone());
        render(&mut m, 100);
        p.set_metronome(false);
        assert!(render(&mut m, FS)[FS / 4..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn tempo_is_clamped() {
        let p = Params::default();
        p.set_bpm(0);
        assert_eq!(p.bpm(), crate::params::BPM_MIN);
        p.set_bpm(9999);
        assert_eq!(p.bpm(), crate::params::BPM_MAX);
    }
}
