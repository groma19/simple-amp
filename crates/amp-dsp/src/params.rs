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

/// Metronome tempo range, in beats per minute.
pub const BPM_MIN: u32 = 30;
pub const BPM_MAX: u32 = 300;

/// A time signature: `beats` per bar (each one a click), each lasting a 1/`unit` note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeSig {
    beats: u32,
    unit: u32,
}

impl TimeSig {
    pub const MAX_BEATS: u32 = 32;
    const UNITS: [u32; 6] = [1, 2, 4, 8, 16, 32];
    const COMMON: Self = Self { beats: 4, unit: 4 };

    /// `None` unless beats is 1–32 and the unit is a power of two up to 32.
    pub fn new(beats: u32, unit: u32) -> Option<Self> {
        ((1..=Self::MAX_BEATS).contains(&beats) && Self::UNITS.contains(&unit)).then_some(Self { beats, unit })
    }
    /// Parse "7/8". Spaces are fine.
    pub fn parse(s: &str) -> Option<Self> {
        let (beats, unit) = s.split_once('/')?;
        Self::new(beats.trim().parse().ok()?, unit.trim().parse().ok()?)
    }
    pub fn beats(self) -> u32 {
        self.beats
    }
    /// Both halves in one word, so the audio thread never sees a mix of old and new.
    const fn pack(self) -> u32 {
        self.beats << 16 | self.unit
    }
    fn unpack(v: u32) -> Self {
        Self { beats: v >> 16, unit: v & 0xFFFF }
    }
}

impl std::fmt::Display for TimeSig {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}/{}", self.beats, self.unit)
    }
}

/// Amp controls (written by the GUI) and meters (written by the audio thread).
#[derive(Debug)]
pub struct Params {
    /// Gain of the drive channel.
    pub gain: AtomicF32,
    /// Gain of the clean channel (kept separately so switching channels recalls each sound).
    pub clean_gain: AtomicF32,
    /// Channel select: `true` = drive, `false` = clean.
    pub drive: AtomicBool,
    pub bass: AtomicF32,
    pub mid: AtomicF32,
    pub treble: AtomicF32,
    pub volume: AtomicF32,
    /// 0 = gate off.
    pub gate: AtomicF32,
    pub cab: AtomicBool,
    pub reverb: AtomicBool,
    pub bypass: AtomicBool,
    /// Silence the output (tuner mute). Not saved: the amp should never start muted.
    pub mute: AtomicBool,
    /// Metronome on/off. Not saved: the amp should never start clicking.
    pub metronome: AtomicBool,
    /// Metronome tempo; set through `set_bpm`, which keeps it in range.
    bpm: AtomicU32,
    /// A packed `TimeSig`; set through `set_time_sig`.
    time_sig: AtomicU32,
    /// Recording count-in: beats left, including the current one (written by the audio thread).
    pub count_in: AtomicU32,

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
            clean_gain: AtomicF32::new(5.0),
            drive: AtomicBool::new(true),
            bass: AtomicF32::new(5.0),
            mid: AtomicF32::new(5.0),
            treble: AtomicF32::new(5.0),
            volume: AtomicF32::new(3.0),
            gate: AtomicF32::new(0.0),
            cab: AtomicBool::new(true),
            reverb: AtomicBool::new(false),
            bypass: AtomicBool::new(false),
            mute: AtomicBool::new(false),
            metronome: AtomicBool::new(false),
            bpm: AtomicU32::new(120),
            time_sig: AtomicU32::new(TimeSig::COMMON.pack()),
            count_in: AtomicU32::new(0),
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
    /// `true` when the drive channel is selected, `false` for clean.
    pub fn drive(&self) -> bool {
        self.drive.load(Ordering::Relaxed)
    }
    pub fn set_drive(&self, v: bool) {
        self.drive.store(v, Ordering::Relaxed)
    }
    /// The gain knob of the currently selected channel.
    pub fn active_gain(&self) -> &AtomicF32 {
        if self.drive() { &self.gain } else { &self.clean_gain }
    }
    pub fn reverb(&self) -> bool {
        self.reverb.load(Ordering::Relaxed)
    }
    pub fn set_reverb(&self, v: bool) {
        self.reverb.store(v, Ordering::Relaxed)
    }
    pub fn mute(&self) -> bool {
        self.mute.load(Ordering::Relaxed)
    }
    pub fn set_mute(&self, v: bool) {
        self.mute.store(v, Ordering::Relaxed)
    }
    pub fn metronome(&self) -> bool {
        self.metronome.load(Ordering::Relaxed)
    }
    pub fn set_metronome(&self, v: bool) {
        self.metronome.store(v, Ordering::Relaxed)
    }
    pub fn bpm(&self) -> u32 {
        self.bpm.load(Ordering::Relaxed)
    }
    pub fn set_bpm(&self, v: u32) {
        self.bpm.store(v.clamp(BPM_MIN, BPM_MAX), Ordering::Relaxed)
    }
    pub fn time_sig(&self) -> TimeSig {
        TimeSig::unpack(self.time_sig.load(Ordering::Relaxed))
    }
    pub fn set_time_sig(&self, v: TimeSig) {
        self.time_sig.store(v.pack(), Ordering::Relaxed)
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

    /// Drive channel pre-gain in dB: 0 .. +45 dB.
    pub fn gain_db(k: f32) -> f32 {
        45.0 * norm(k)
    }
    /// Clean channel pre-gain in dB: −6 .. +12 dB (clean, just breaking up near 10).
    pub fn clean_gain_db(k: f32) -> f32 {
        -6.0 + 18.0 * norm(k)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_signatures_parse() {
        for (text, want) in [("4/4", "4/4"), (" 11 / 8 ", "11/8"), ("1/1", "1/1"), ("32/32", "32/32")] {
            let sig = TimeSig::parse(text).unwrap();
            assert_eq!(sig.to_string(), want);
            assert_eq!(TimeSig::unpack(sig.pack()), sig);
        }
        for bad in ["", "4", "/", "4/", "/4", "0/4", "33/4", "4/0", "4/3", "4/64", "-3/4", "a/b", "3/4/4", "3.5/4"] {
            assert_eq!(TimeSig::parse(bad), None, "{bad:?}");
        }
    }
}
