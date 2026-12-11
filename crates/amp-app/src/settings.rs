//! Persisted settings: the amp comes back sounding the way you left it.

use std::path::PathBuf;

use amp_dsp::params::{Params, TimeSig};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub gain: f32,
    pub clean_gain: f32,
    /// `true` = drive channel, `false` = clean.
    pub drive: bool,
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    pub volume: f32,
    pub gate: f32,
    pub cab: bool,
    pub reverb: bool,
    /// Metronome tempo.
    pub bpm: u32,
    /// Time signature, e.g. "4/4".
    pub time_signature: String,
    /// Tuner display on/off.
    pub tuner: bool,
    /// Device name substrings; `None` = auto-detect the Scarlett.
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub input_channel: usize,
    pub buffer: u32,
    /// Folder for recorded takes; `None` = ~/Music/Simple Amp.
    pub record_dir: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        let p = Params::default();
        Self {
            gain: p.gain.get(),
            clean_gain: p.clean_gain.get(),
            drive: p.drive(),
            bass: p.bass.get(),
            mid: p.mid.get(),
            treble: p.treble.get(),
            volume: p.volume.get(),
            gate: p.gate.get(),
            cab: p.cab(),
            reverb: p.reverb(),
            bpm: p.bpm(),
            time_signature: p.time_sig().to_string(),
            tuner: true,
            input_device: None,
            output_device: None,
            input_channel: 0,
            buffer: 32,
            record_dir: None,
        }
    }
}

impl Settings {
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("simple-amp").join("settings.toml"))
    }

    /// Where settings lived before the app was renamed to Simple Amp.
    fn legacy_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("guitar-amp").join("settings.toml"))
    }

    pub fn load() -> Self {
        // Fall back to the old location; the next save writes the new one.
        let Some(path) = Self::path().filter(|p| p.exists()).or_else(Self::legacy_path) else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                eprintln!("ignoring invalid {}: {e}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&path, toml::to_string_pretty(self).unwrap_or_default()));
        if let Err(e) = result {
            eprintln!("could not save {}: {e}", path.display());
        }
    }

    pub fn apply_to(&self, p: &Params) {
        p.gain.set(self.gain);
        p.clean_gain.set(self.clean_gain);
        p.set_drive(self.drive);
        p.bass.set(self.bass);
        p.mid.set(self.mid);
        p.treble.set(self.treble);
        p.volume.set(self.volume);
        p.gate.set(self.gate);
        p.set_cab(self.cab);
        p.set_reverb(self.reverb);
        p.set_bpm(self.bpm);
        if let Some(sig) = TimeSig::parse(&self.time_signature) {
            p.set_time_sig(sig);
        }
    }

    pub fn capture_from(&mut self, p: &Params) {
        self.gain = p.gain.get();
        self.clean_gain = p.clean_gain.get();
        self.drive = p.drive();
        self.bass = p.bass.get();
        self.mid = p.mid.get();
        self.treble = p.treble.get();
        self.volume = p.volume.get();
        self.gate = p.gate.get();
        self.cab = p.cab();
        self.reverb = p.reverb();
        self.bpm = p.bpm();
        self.time_signature = p.time_sig().to_string();
    }
}
