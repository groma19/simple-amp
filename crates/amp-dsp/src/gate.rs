//! Simple noise gate with hysteresis and hold, keyed from the clean input.

use crate::params::map::db_to_lin;

pub struct Gate {
    fs: f32,
    env: f32,
    env_release: f32,
    gain: f32,
    open_coef: f32,
    close_coef: f32,
    hold_samples: u32,
    hold_left: u32,
    open: bool,
}

const HYSTERESIS_DB: f32 = 6.0;

impl Gate {
    pub fn new(fs: f32) -> Self {
        let coef = |ms: f32| 1.0 - (-1.0 / (ms * 0.001 * fs)).exp();
        Self {
            fs,
            env: 0.0,
            env_release: coef(30.0),
            gain: 1.0,
            open_coef: coef(0.5),
            close_coef: coef(60.0),
            hold_samples: (0.05 * fs) as u32,
            hold_left: 0,
            open: true,
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.fs
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// Returns the gate gain to apply to this sample. `threshold_db = None` → bypassed.
    #[inline]
    pub fn process(&mut self, x: f32, threshold_db: Option<f32>) -> f32 {
        let Some(thr_db) = threshold_db else {
            self.gain = 1.0;
            self.open = true;
            return 1.0;
        };
        // Peak envelope: instant attack, smooth release.
        let a = x.abs();
        self.env = if a > self.env { a } else { self.env + self.env_release * (a - self.env) };

        let open_thr = db_to_lin(thr_db);
        let close_thr = db_to_lin(thr_db - HYSTERESIS_DB);
        if self.env >= open_thr {
            self.open = true;
            self.hold_left = self.hold_samples;
        } else if self.env < close_thr {
            if self.hold_left > 0 {
                self.hold_left -= 1;
            } else {
                self.open = false;
            }
        }
        let (target, coef) = if self.open { (1.0, self.open_coef) } else { (0.0, self.close_coef) };
        self.gain += coef * (target - self.gain);
        self.gain
    }
}
