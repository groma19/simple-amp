//! Tuner panel: pulls raw guitar input from the audio thread, detects pitch on the GUI thread
//! and draws note + cents needle.

use std::time::{Duration, Instant};

use amp_dsp::params::Params;
use amp_dsp::tuner::{Note, PitchDetector, midi_from_hz};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Frame, Margin, RichText, Stroke, Ui, pos2, vec2};
use ringbuf::HeapCons;
use ringbuf::traits::Consumer;

use crate::gui::{PANEL, toggle};
use crate::knob::ACCENT;

/// Within this many cents counts as in tune (needle turns green).
const IN_TUNE_CENTS: f32 = 3.0;
/// Keep showing the last note (dimmed) this long after the signal goes away.
const HOLD: Duration = Duration::from_millis(1500);

const GREEN: Color32 = Color32::from_rgb(0x6C, 0xC0, 0x6C);

pub struct Tuner {
    detector: PitchDetector,
    history: Vec<f32>,
    scratch: Vec<f32>,
    /// Last three raw detections (fractional MIDI), median-filtered to reject octave glitches.
    recent: [f32; 3],
    recent_len: usize,
    /// Smoothed fractional MIDI note shown on screen.
    shown: Option<f32>,
    last_seen: Instant,
}

impl Tuner {
    pub fn new(sample_rate: f32) -> Self {
        let detector = PitchDetector::new(sample_rate);
        let cap = detector.required_len();
        Self {
            detector,
            history: Vec::with_capacity(cap * 2),
            scratch: vec![0.0; 4096],
            recent: [0.0; 3],
            recent_len: 0,
            shown: None,
            last_seen: Instant::now() - HOLD,
        }
    }

    /// Drain new input and, if `enabled`, update the reading. Call once per GUI frame.
    pub fn update(&mut self, rx: &mut HeapCons<f32>, enabled: bool) {
        if !enabled {
            // Discard the input so switching back on starts fresh.
            rx.clear();
            self.history.clear();
            self.recent_len = 0;
            self.shown = None;
            return;
        }
        let mut got_any = false;
        loop {
            let n = rx.pop_slice(&mut self.scratch);
            if n == 0 {
                break;
            }
            got_any = true;
            self.history.extend_from_slice(&self.scratch[..n]);
        }
        let need = self.detector.required_len();
        if self.history.len() > need {
            self.history.drain(..self.history.len() - need);
        }
        if !got_any {
            return;
        }

        match self.detector.detect(&self.history) {
            Some(hz) => {
                let m = midi_from_hz(hz);
                self.recent.rotate_left(1);
                self.recent[2] = m;
                self.recent_len = (self.recent_len + 1).min(3);
                let m = if self.recent_len == 3 { median3(self.recent) } else { m };
                self.shown = Some(match self.shown {
                    // Same note: glide so the needle doesn't jitter. New note: jump.
                    Some(s) if (s - m).abs() < 0.5 => s + 0.35 * (m - s),
                    _ => m,
                });
                self.last_seen = Instant::now();
            }
            None => self.recent_len = 0,
        }
    }

    /// Returns `true` if the user switched the tuner on or off.
    pub fn show(&self, ui: &mut Ui, params: &Params, available: bool, enabled: &mut bool) -> bool {
        let mut changed = false;
        Frame::NONE
            .fill(PANEL)
            .stroke(Stroke::new(1.0, Color32::from_gray(55)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(22, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let fresh = self.last_seen.elapsed() < Duration::from_millis(250);
                    let note = self.shown.filter(|_| self.last_seen.elapsed() < HOLD);
                    let cents = note.map(|m| (m - m.round()) * 100.0);
                    let in_tune = cents.is_some_and(|c| c.abs() <= IN_TUNE_CENTS);
                    let color = match (note, fresh, in_tune) {
                        (None, ..) => Color32::from_gray(90),
                        (_, false, _) => Color32::from_gray(110),
                        (_, true, true) => GREEN,
                        (_, true, false) => ACCENT,
                    };

                    // Note name. The panel keeps its size when off, so nothing below moves.
                    let (rect, _) = ui.allocate_exact_size(vec2(84.0, 52.0), egui::Sense::hover());
                    let p = ui.painter();
                    let (at, align) =
                        if *enabled { (rect.left_top(), Align2::LEFT_TOP) } else { (rect.left_center(), Align2::LEFT_CENTER) };
                    p.text(at, align, "TUNER", FontId::proportional(10.0), Color32::from_gray(120));
                    if !*enabled {
                        // Just the caption.
                    } else if let Some(m) = note {
                        let n = Note::from_hz(440.0 * 2f32.powf((m - 69.0) / 12.0));
                        let name = p.text(
                            pos2(rect.left(), rect.bottom() + 4.0),
                            Align2::LEFT_BOTTOM,
                            n.name(),
                            FontId::proportional(38.0),
                            color,
                        );
                        p.text(
                            pos2(name.right() + 2.0, rect.bottom() - 4.0),
                            Align2::LEFT_BOTTOM,
                            n.octave().to_string(),
                            FontId::proportional(14.0),
                            color.gamma_multiply(0.8),
                        );
                    } else {
                        p.text(pos2(rect.left(), rect.bottom() + 4.0), Align2::LEFT_BOTTOM, "–", FontId::proportional(38.0), color);
                    }

                    let label = if *enabled { "ON" } else { "OFF" };
                    changed = toggle(ui, enabled, label, "Tuner on/off");

                    // Right side first (fixed width), then the meter takes what's left.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut mute = params.mute();
                        if toggle(ui, &mut mute, "MUTE", "Silence the output while tuning (T)") {
                            params.set_mute(mute);
                        }
                        if !*enabled {
                            return;
                        }
                        ui.add_space(10.0);
                        let hz = note.map(|m| 440.0 * 2f32.powf((m - 69.0) / 12.0));
                        let readout = match (available, hz, cents) {
                            (false, ..) => "no input".to_owned(),
                            (true, Some(hz), Some(c)) => format!("{c:+5.1} ¢\n{hz:6.1} Hz"),
                            _ => "play a string".to_owned(),
                        };
                        ui.add_sized(
                            vec2(78.0, 36.0),
                            egui::Label::new(RichText::new(readout).font(FontId::monospace(12.0)).color(Color32::from_gray(150))),
                        );
                        ui.add_space(10.0);
                        cents_meter(ui, cents, color);
                    });
                });
            });
        changed
    }
}

/// Horizontal −50…+50 cent scale with a needle.
fn cents_meter(ui: &mut Ui, cents: Option<f32>, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), egui::Sense::hover());
    let p = ui.painter();
    let x_of = |c: f32| rect.center().x + c.clamp(-50.0, 50.0) / 50.0 * (rect.width() / 2.0 - 8.0);
    let base = rect.center().y + 6.0;

    // In-tune zone.
    let zone = egui::Rect::from_x_y_ranges(x_of(-IN_TUNE_CENTS)..=x_of(IN_TUNE_CENTS), rect.top() + 4.0..=base);
    p.rect_filled(zone, 2.0, GREEN.gamma_multiply(0.18));

    for c in (-50..=50).step_by(10) {
        let x = x_of(c as f32);
        let h = if c == 0 { 16.0 } else if c % 50 == 0 { 10.0 } else { 6.0 };
        p.line_segment([pos2(x, base - h), pos2(x, base)], Stroke::new(1.0, Color32::from_gray(if c == 0 { 170 } else { 90 })));
    }
    p.line_segment([pos2(x_of(-50.0), base), pos2(x_of(50.0), base)], Stroke::new(1.0, Color32::from_gray(70)));
    let small = FontId::proportional(10.0);
    let label = Color32::from_gray(110);
    p.text(pos2(x_of(-50.0), base + 3.0), Align2::CENTER_TOP, "♭ −50", small.clone(), label);
    p.text(pos2(x_of(0.0), base + 3.0), Align2::CENTER_TOP, "0", small.clone(), label);
    p.text(pos2(x_of(50.0), base + 3.0), Align2::CENTER_TOP, "+50 ♯", small, label);

    if let Some(c) = cents {
        let x = x_of(c);
        p.line_segment([pos2(x, rect.top() + 2.0), pos2(x, base)], Stroke::new(3.0, color));
        p.circle_filled(pos2(x, rect.top() + 2.0), 3.5, color);
    }
}

fn median3([a, b, c]: [f32; 3]) -> f32 {
    a.max(b).min(a.min(b).max(c))
}

#[cfg(test)]
mod tests {
    use super::median3;

    #[test]
    fn median_of_three() {
        assert_eq!(median3([1.0, 2.0, 3.0]), 2.0);
        assert_eq!(median3([3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median3([40.0, 52.0, 40.1]), 40.1); // octave glitch rejected
    }
}
