//! Lock-free parameters shared between the GUI and the audio thread.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// An `f32` stored in an `AtomicU32`. Relaxed ordering is fine: each value is independent.
#[derive(Debug, Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
    /// Raise the stored value to `v` if `v` is larger (used for peak meters).
    pub fn raise(&self, v: f32) {
        if v > self.get() {
            self.set(v);
        }
    }
    /// Read and reset to zero (used by the GUI for peak meters).
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }
}

/// Knob range: all knobs are 0.0 ..= 10.0, like a real amp.
pub const KNOB_MAX: f32 = 10.0;

/// Amp controls (written by the GUI) and meters (written by the audio thread).
#[derive(Debug)]
pub struct Params {
    pub gain: AtomicF32,
    pub bass: AtomicF32,
    pub mid: AtomicF32,
    pub treble: AtomicF32,
    pub volume: AtomicF32,
    /// 0 = gate off.
    pub gate: AtomicF32,
    pub cab: AtomicBool,
    pub bypass: AtomicBool,

    /// Peak |x| of the raw input since the GUI last read it.
    pub in_peak: AtomicF32,
    /// Peak |y| of the output since the GUI last read it.
    pub out_peak: AtomicF32,
    /// Current gate gain (0 = closed, 1 = open).
    pub gate_open: AtomicF32,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            gain: AtomicF32::new(5.0),
            bass: AtomicF32::new(5.0),
            mid: AtomicF32::new(5.0),
            treble: AtomicF32::new(5.0),
            volume: AtomicF32::new(3.0),
            gate: AtomicF32::new(0.0),
            cab: AtomicBool::new(true),
            bypass: AtomicBool::new(false),
            in_peak: AtomicF32::new(0.0),
            out_peak: AtomicF32::new(0.0),
            gate_open: AtomicF32::new(1.0),
        }
    }
}

impl Params {
    pub fn cab(&self) -> bool {
        self.cab.load(Ordering::Relaxed)
    }
    pub fn set_cab(&self, v: bool) {
        self.cab.store(v, Ordering::Relaxed)
    }
    pub fn bypass(&self) -> bool {
        self.bypass.load(Ordering::Relaxed)
    }
    pub fn set_bypass(&self, v: bool) {
        self.bypass.store(v, Ordering::Relaxed)
    }
}

/// Knob position (0..=10) mapped to the parameter's real-world meaning.
pub mod map {
    use super::KNOB_MAX;

    pub fn db_to_lin(db: f32) -> f32 {
        10f32.powf(db / 20.0)
    }
    pub fn lin_to_db(lin: f32) -> f32 {
        20.0 * lin.max(1e-9).log10()
    }
    fn norm(k: f32) -> f32 {
        (k / KNOB_MAX).clamp(0.0, 1.0)
    }

    /// Total drive in dB: 0 .. +45 dB.
    pub fn gain_db(k: f32) -> f32 {
        45.0 * norm(k)
    }
    /// Tone controls: 5 = flat, 0 = −12 dB, 10 = +12 dB.
    pub fn tone_db(k: f32) -> f32 {
        (norm(k) - 0.5) * 24.0
    }
    /// Master volume as linear gain: 0 = silence, otherwise −40 .. +6 dB.
    pub fn volume_lin(k: f32) -> f32 {
        let n = norm(k);
        if n <= 0.0 {
            return 0.0;
        }
        // Fade the last bit linearly to true silence.
        db_to_lin(-40.0 + 46.0 * n) * (n * 20.0).min(1.0)
    }
    /// Gate threshold in dBFS, `None` when off. 1 → −80 dB … 10 → −35 dB.
    pub fn gate_threshold_db(k: f32) -> Option<f32> {
        let n = norm(k);
        if n < 0.05 { None } else { Some(-80.0 + 45.0 * (n - 0.1).max(0.0) / 0.9) }
    }
}
