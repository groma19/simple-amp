//! Simple Amp DSP. Pure Rust, no I/O, real-time safe: `Amp::process` never allocates or locks.

pub mod biquad;
pub mod drive;
pub mod gate;
pub mod metronome;
pub mod onepole;
pub mod oversample;
pub mod params;
pub mod reverb;
pub mod tonestack;
pub mod tuner;

use std::sync::Arc;

use drive::Drive;
use gate::Gate;
use onepole::{OnePoleHp, Smoother};
use params::{Params, map};
use reverb::Reverb;
use tonestack::{Cab, ToneStack};

pub use params::AtomicF32;

/// Controls are re-read (and filter coefficients updated) at least this often, in samples.
const CONTROL_BLOCK: usize = 64;

/// Fixed make-up gain after the cab sim so a clean, flat amp lands near unity loudness.
const OUTPUT_TRIM_DB: f32 = 4.0;

pub struct Amp {
    fs: f32,
    params: Arc<Params>,

    dc_in: OnePoleHp,
    gate: Gate,
    tight: OnePoleHp,
    drive: Drive,
    dc_out: OnePoleHp,
    tone: ToneStack,
    cab: Cab,
    reverb: Reverb,

    g1: Smoother,
    g2: Smoother,
    comp: Smoother,
    volume: Smoother,
    cab_mix: Smoother,
    reverb_send: Smoother,
    bypass_mix: Smoother,
    tone_db: [f32; 3],
    tight_hz: f32,
}

impl Amp {
    pub fn new(fs: f32, params: Arc<Params>) -> Self {
        let mut amp = Self {
            fs,
            dc_in: OnePoleHp::new(fs, 10.0),
            gate: Gate::new(fs),
            tight: OnePoleHp::new(fs, 20.0),
            drive: Drive::new(fs),
            dc_out: OnePoleHp::new(fs, 10.0),
            tone: ToneStack::new(fs),
            cab: Cab::new(fs),
            reverb: Reverb::new(fs),
            g1: Smoother::new(fs, 20.0, 1.0),
            g2: Smoother::new(fs, 20.0, 1.0),
            comp: Smoother::new(fs, 20.0, 1.0),
            volume: Smoother::new(fs, 20.0, 0.0),
            cab_mix: Smoother::new(fs, 10.0, 1.0),
            reverb_send: Smoother::new(fs, 10.0, 0.0),
            bypass_mix: Smoother::new(fs, 10.0, 0.0),
            tone_db: [0.0; 3],
            tight_hz: 20.0,
            params,
        };
        // Start smoothers at their targets so the first buffer doesn't swoop.
        let t = amp.targets();
        amp.g1.value = t.g1;
        amp.g2.value = t.g2;
        amp.comp.value = t.comp;
        amp.cab_mix.value = t.cab;
        amp.reverb_send.value = t.reverb;
        amp.bypass_mix.value = t.bypass;
        amp.tone_db = t.tone_db;
        amp.tone.set(t.tone_db[0], t.tone_db[1], t.tone_db[2]);
        amp
    }

    pub fn sample_rate(&self) -> f32 {
        self.fs
    }

    pub fn params(&self) -> &Arc<Params> {
        &self.params
    }

    /// Processing latency in samples (from the oversampling filters).
    pub fn latency_samples(&self) -> usize {
        oversample::LATENCY_SAMPLES
    }

    pub fn reset(&mut self) {
        self.dc_in.reset();
        self.tight.reset();
        self.drive.reset();
        self.dc_out.reset();
        self.tone.reset();
        self.cab.reset();
        self.reverb.reset();
    }

    fn targets(&self) -> Targets {
        let p = &self.params;
        // Both channels share the drive stage; switching just glides the smoothed gains,
        // so it's click-free. The clean channel stays in the near-linear part of the clipper.
        let (gain_db, gain_norm) = if p.drive() {
            let db = map::gain_db(p.gain.get());
            (db, db / map::gain_db(params::KNOB_MAX))
        } else {
            (map::clean_gain_db(p.clean_gain.get()), 0.0)
        };
        Targets {
            g1: map::db_to_lin(0.55 * gain_db),
            g2: map::db_to_lin(0.45 * gain_db),
            // Level compensation: louder drive → pull level back (but not all the way).
            comp: map::db_to_lin(-0.3 * gain_db + OUTPUT_TRIM_DB),
            tight_hz: 20.0 + 280.0 * gain_norm,
            tone_db: [map::tone_db(p.bass.get()), map::tone_db(p.mid.get()), map::tone_db(p.treble.get())],
            // Mute (for silent tuning) ramps through the volume smoother: no click.
            volume: if p.mute() { 0.0 } else { map::volume_lin(p.volume.get()) },
            gate_db: map::gate_threshold_db(p.gate.get()),
            cab: if p.cab() { 1.0 } else { 0.0 },
            reverb: if p.reverb() { 1.0 } else { 0.0 },
            bypass: if p.bypass() { 1.0 } else { 0.0 },
        }
    }

    /// Process a mono buffer in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        for chunk in buf.chunks_mut(CONTROL_BLOCK) {
            self.process_chunk(chunk);
        }
    }

    fn process_chunk(&mut self, buf: &mut [f32]) {
        let t = self.targets();

        // Block-rate glide for filter controls; snap when close so we stop recomputing.
        for (cur, tgt) in self.tone_db.iter_mut().zip(t.tone_db) {
            *cur += 0.25 * (tgt - *cur);
            if (tgt - *cur).abs() < 0.01 {
                *cur = tgt;
            }
        }
        self.tone.set(self.tone_db[0], self.tone_db[1], self.tone_db[2]);
        if (t.tight_hz - self.tight_hz).abs() > 0.5 {
            self.tight_hz += 0.25 * (t.tight_hz - self.tight_hz);
            self.tight.set(self.fs, self.tight_hz);
        }

        let mut in_peak = 0f32;
        let mut out_peak = 0f32;
        for s in buf.iter_mut() {
            let raw = *s;
            in_peak = in_peak.max(raw.abs());

            let x = self.dc_in.process(raw);
            let x = x * self.gate.process(x, t.gate_db);

            // Amp path.
            let d = self.tight.process(x);
            let d = self.drive.process(d, self.g1.next(t.g1), self.g2.next(t.g2));
            let d = self.dc_out.process(d) * self.comp.next(t.comp);
            let d = self.tone.process(d);
            let c = self.cab.process(d);
            let cab_mix = self.cab_mix.next(t.cab);
            let wet = d + cab_mix * (c - d);
            // Toggling only gates the reverb's input, so switching off lets the tail ring out.
            let wet = wet + self.reverb.process(wet * self.reverb_send.next(t.reverb));

            // Bypass = clean DI (delayed path differences are inaudible at these latencies).
            let byp = self.bypass_mix.next(t.bypass);
            let y = (wet + byp * (x - wet)) * self.volume.next(t.volume);
            let y = soft_limit(y);

            if !y.is_finite() {
                // Never let a NaN/inf escape to the speakers; recover cleanly.
                self.reset();
                *s = 0.0;
                continue;
            }
            out_peak = out_peak.max(y.abs());
            *s = y;
        }

        self.params.in_peak.raise(in_peak);
        self.params.out_peak.raise(out_peak);
        self.params.gate_open.set(self.gate.gain());
    }
}

struct Targets {
    g1: f32,
    g2: f32,
    comp: f32,
    tight_hz: f32,
    tone_db: [f32; 3],
    volume: f32,
    gate_db: Option<f32>,
    cab: f32,
    reverb: f32,
    bypass: f32,
}

/// Transparent below 0.8, then smoothly saturates toward ±1.
#[inline]
fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let a = x.abs();
    if a <= KNEE {
        x
    } else {
        let over = (a - KNEE) / (1.0 - KNEE);
        (KNEE + (1.0 - KNEE) * drive::fast_tanh(over)).copysign(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn render(params: Params, freq: f32, amp: f32, secs: f32) -> Vec<f32> {
        let fs = 48_000.0;
        let mut a = Amp::new(fs, Arc::new(params));
        let mut buf: Vec<f32> =
            (0..(fs * secs) as usize).map(|n| amp * (2.0 * PI * freq * n as f32 / fs).sin()).collect();
        // Odd chunk sizes to exercise the control-block splitting.
        for c in buf.chunks_mut(100) {
            a.process(c);
        }
        buf
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn silence_in_silence_out() {
        let out = render(Params::default(), 0.0, 0.0, 0.5);
        assert!(out.iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn never_exceeds_full_scale() {
        let p = Params::default();
        p.gain.set(10.0);
        p.volume.set(10.0);
        p.bass.set(10.0);
        p.mid.set(10.0);
        p.treble.set(10.0);
        let out = render(p, 220.0, 1.0, 1.0);
        assert!(out.iter().all(|v| v.abs() <= 1.0 && v.is_finite()));
    }

    #[test]
    fn volume_zero_is_silent() {
        let p = Params::default();
        p.volume.set(0.0);
        let out = render(p, 220.0, 0.5, 0.5);
        assert!(out[12_000..].iter().all(|v| v.abs() < 1e-5));
    }

    #[test]
    fn gain_knob_adds_harmonics_without_huge_level_jump() {
        let clean = Params::default();
        clean.gain.set(0.0);
        let dirty = Params::default();
        dirty.gain.set(10.0);
        let c = render(clean, 196.0, 0.2, 1.0);
        let d = render(dirty, 196.0, 0.2, 1.0);
        let (rc, rd) = (rms(&c[24_000..]), rms(&d[24_000..]));
        let jump_db = 20.0 * (rd / rc).log10();
        assert!(jump_db > 0.0 && jump_db < 18.0, "level jump {jump_db} dB");
    }

    #[test]
    fn treble_knob_changes_brightness() {
        let lo = Params::default();
        lo.treble.set(0.0);
        lo.gain.set(0.0);
        let hi = Params::default();
        hi.treble.set(10.0);
        hi.gain.set(0.0);
        let a = rms(&render(lo, 4000.0, 0.1, 0.5)[12_000..]);
        let b = rms(&render(hi, 4000.0, 0.1, 0.5)[12_000..]);
        assert!(20.0 * (b / a).log10() > 15.0);
    }

    #[test]
    fn gate_closes_on_noise_floor() {
        let p = Params::default();
        p.gain.set(10.0);
        p.gate.set(5.0);
        // −70 dBFS hum: should be gated out.
        let out = render(p, 60.0, 10f32.powf(-70.0 / 20.0), 1.0);
        assert!(rms(&out[24_000..]) < 1e-4);
    }

    /// Energy above the fundamental relative to total, via a crude residual after a best-fit sine.
    fn thd(x: &[f32], freq: f32) -> f32 {
        let fs = 48_000.0;
        let (mut s, mut c) = (0.0f32, 0.0f32);
        for (n, v) in x.iter().enumerate() {
            let ph = 2.0 * PI * freq * n as f32 / fs;
            s += v * ph.sin();
            c += v * ph.cos();
        }
        let (s, c) = (2.0 * s / x.len() as f32, 2.0 * c / x.len() as f32);
        let resid: Vec<f32> = x
            .iter()
            .enumerate()
            .map(|(n, v)| {
                let ph = 2.0 * PI * freq * n as f32 / fs;
                v - s * ph.sin() - c * ph.cos()
            })
            .collect();
        rms(&resid) / rms(x)
    }

    #[test]
    fn clean_channel_is_cleaner_than_drive() {
        let clean = Params::default();
        clean.set_drive(false);
        clean.clean_gain.set(5.0);
        clean.set_cab(false);
        let drive = Params::default();
        drive.gain.set(5.0);
        drive.set_cab(false);
        // 200 Hz over exactly 1 s window of whole cycles.
        let c = render(clean, 200.0, 0.2, 1.5);
        let d = render(drive, 200.0, 0.2, 1.5);
        let (tc, td) = (thd(&c[24_000..72_000], 200.0), thd(&d[24_000..72_000], 200.0));
        assert!(tc < 0.05, "clean THD {tc}");
        assert!(td > 3.0 * tc, "drive THD {td} vs clean {tc}");
    }

    #[test]
    fn reverb_rings_on_after_input_stops() {
        let make = |on: bool| {
            let p = Params::default();
            p.set_reverb(on);
            p
        };
        // 0.5 s tone then silence; measure 100–600 ms after the tone stops.
        let tail = |p: Params| {
            let fs = 48_000.0;
            let mut a = Amp::new(fs, Arc::new(p));
            let mut buf: Vec<f32> = (0..48_000)
                .map(|n| if n < 24_000 { 0.2 * (2.0 * PI * 220.0 * n as f32 / fs).sin() } else { 0.0 })
                .collect();
            for c in buf.chunks_mut(100) {
                a.process(c);
            }
            rms(&buf[28_800..48_000])
        };
        let (dry, verb) = (tail(make(false)), tail(make(true)));
        assert!(verb > 1e-3 && verb > 100.0 * dry, "dry {dry} verb {verb}");
    }

    #[test]
    fn mute_silences_output() {
        let p = Params::default();
        p.set_mute(true);
        let out = render(p, 220.0, 0.5, 0.5);
        assert!(out[4_800..].iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn channels_keep_their_own_gain() {
        let p = Params::default();
        p.gain.set(8.0);
        p.clean_gain.set(2.0);
        assert_eq!(p.active_gain().get(), 8.0);
        p.set_drive(false);
        assert_eq!(p.active_gain().get(), 2.0);
    }
}
