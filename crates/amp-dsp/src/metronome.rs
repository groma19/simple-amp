//! Metronome: a short sine "tick" on every beat, mixed on top of the amp output.

use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::params::Params;

const CLICK_HZ: f32 = 1500.0;
/// The first beat of each bar is higher.
const ACCENT_HZ: f32 = 2250.0;
const CLICK_LEVEL: f32 = 0.25;
/// Time constant of the click's exponential decay.
const DECAY_SECS: f32 = 0.012;

pub struct Metronome {
    fs: f32,
    params: Arc<Params>,
    /// Position within the beat, in beats. `f64` so the tempo doesn't drift.
    beat: f64,
    running: bool,
    /// Beats since the start of the bar.
    bar_beat: u32,
    /// Recording count-in in progress, and how many of its clicks are still to come.
    counting: bool,
    count_left: u32,
    /// Click envelope (0 = silent) and oscillator phase.
    env: f32,
    phase: f32,
    hz: f32,
    decay: f32,
}

impl Metronome {
    pub fn new(fs: f32, params: Arc<Params>) -> Self {
        let decay = (-1.0 / (DECAY_SECS * fs)).exp();
        Self {
            fs,
            params,
            beat: 0.0,
            running: false,
            bar_beat: 0,
            counting: false,
            count_left: 0,
            env: 0.0,
            phase: 0.0,
            hz: CLICK_HZ,
            decay,
        }
    }

    /// Add the click to a mono buffer.
    ///
    /// While `count_in` is set, clicks out one bar even if the metronome is off. Returns the
    /// index of the sample where that bar ends: the downbeat on which recording starts.
    pub fn mix_into(&mut self, buf: &mut [f32], count_in: bool) -> Option<usize> {
        let on = self.params.metronome();
        let beats = self.params.time_sig().beats();
        let count_starts = count_in && !self.counting;
        if count_starts || (on && !self.running) {
            self.beat = 1.0; // First click right away, on beat 1.
            self.bar_beat = 0;
        }
        if count_starts {
            self.count_left = beats;
        }
        self.running = on || count_in;
        self.counting = count_in;
        // Tempo changes only alter the speed, so the current beat stretches instead of restarting.
        let step = self.params.bpm() as f64 / 60.0 / self.fs as f64;

        let mut downbeat = None;
        for (n, s) in buf.iter_mut().enumerate() {
            if on || (count_in && downbeat.is_none()) {
                if self.beat >= 1.0 {
                    self.beat -= 1.0;
                    let mut audible = on;
                    if count_in && downbeat.is_none() {
                        self.params.count_in.store(self.count_left, Ordering::Relaxed);
                        if self.count_left == 0 {
                            downbeat = Some(n);
                            self.bar_beat = 0;
                        } else {
                            self.count_left -= 1;
                            audible = true;
                        }
                    }
                    if self.bar_beat >= beats {
                        self.bar_beat = 0;
                    }
                    if audible {
                        self.env = 1.0;
                        self.phase = 0.0;
                        self.hz = if self.bar_beat == 0 { ACCENT_HZ } else { CLICK_HZ };
                    }
                    self.bar_beat += 1;
                }
                self.beat += step;
            }
            if self.env > 0.0 {
                // Switching off lets the current click decay, so it never cuts off harshly.
                *s = (*s + CLICK_LEVEL * self.env * (TAU * self.phase).sin()).clamp(-1.0, 1.0);
                self.phase = (self.phase + self.hz / self.fs).fract();
                self.env *= self.decay;
                if self.env < 1e-4 {
                    self.env = 0.0;
                }
            }
        }
        downbeat
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::TimeSig;

    const FS: usize = 48_000;

    fn render(m: &mut Metronome, samples: usize) -> Vec<f32> {
        let mut buf = vec![0.0; samples];
        for c in buf.chunks_mut(100) {
            m.mix_into(c, false);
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

    /// Run a count-in; returns the audio up to the downbeat's block, and the downbeat position.
    fn count_in(m: &mut Metronome) -> (Vec<f32>, usize) {
        let mut audio = Vec::new();
        loop {
            let mut c = vec![0.0; 100];
            let hit = m.mix_into(&mut c, true);
            audio.extend(c);
            if let Some(n) = hit {
                let at = audio.len() - 100 + n;
                return (audio, at);
            }
            assert!(audio.len() < 60 * FS, "count-in never ended");
        }
    }

    #[test]
    fn count_in_lasts_one_bar() {
        for name in ["1/4", "4/4", "7/8", "13/16", "32/32"] {
            let sig = TimeSig::parse(name).unwrap();
            let beats = sig.beats();
            let p = Arc::new(Params::default());
            p.set_time_sig(sig);
            let mut m = Metronome::new(FS as f32, p.clone());
            let (audio, at) = count_in(&mut m);
            assert_eq!(onsets(&audio).len(), beats as usize, "{name}");
            let want = beats as usize * FS / 2; // 120 BPM
            assert!(at.abs_diff(want) <= 2, "{name}: downbeat at {at}, want {want}");
            assert_eq!(p.count_in.load(Ordering::Relaxed), 0);
            // Metronome is off: silent afterwards.
            assert!(render(&mut m, FS)[FS / 4..].iter().all(|v| *v == 0.0));
        }
    }

    #[test]
    fn count_in_restarts_and_the_metronome_carries_on() {
        let p = Arc::new(Params::default());
        p.set_metronome(true);
        let mut m = Metronome::new(FS as f32, p.clone());
        render(&mut m, 10_000); // mid-beat
        let (_, at) = count_in(&mut m);
        assert!(at.abs_diff(2 * FS) <= 2);
        assert_eq!(m.hz, ACCENT_HZ, "the downbeat is accented");
        // Cancelling and starting again counts a full bar.
        m.mix_into(&mut [0.0; 100], false);
        m.mix_into(&mut [0.0; 30_000], true);
        m.mix_into(&mut [0.0; 100], false);
        assert!(count_in(&mut m).1.abs_diff(2 * FS) <= 2);
    }

    #[test]
    fn first_beat_of_each_bar_is_accented() {
        let p = Arc::new(Params::default());
        p.set_time_sig(TimeSig::parse("3/4").unwrap());
        p.set_metronome(true);
        let mut m = Metronome::new(FS as f32, p);
        for beat in 0..9 {
            m.mix_into(&mut vec![0.0; FS / 4], false); // half a beat: past the click
            assert_eq!(m.hz == ACCENT_HZ, beat % 3 == 0, "beat {beat}");
            m.mix_into(&mut vec![0.0; FS / 4], false);
        }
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
