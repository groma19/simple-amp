//! The amp's front panel.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use amp_dsp::params::{BPM_MAX, BPM_MIN, Params, TimeSig, map};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Frame, Margin, RichText, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::audio::AudioEngine;
use crate::knob::{ACCENT, Knob};
use crate::settings::Settings;
use crate::tuner::Tuner;

pub(crate) const PANEL: Color32 = Color32::from_rgb(0x1E, 0x1B, 0x18);
const BG: Color32 = Color32::from_rgb(0x10, 0x0F, 0x0E);

pub struct AmpApp {
    params: Arc<Params>,
    engine: Result<AudioEngine, String>,
    settings: Settings,
    in_meter: Meter,
    out_meter: Meter,
    tuner: Tuner,
    /// What's typed in the custom time signature box.
    sig_text: String,
    /// Open folder picker; delivers the chosen folder, or `None` if cancelled.
    folder_dialog: Option<Receiver<Option<PathBuf>>>,
    last_save: Instant,
}

impl AmpApp {
    pub fn new(params: Arc<Params>, engine: Result<AudioEngine, String>, settings: Settings) -> Self {
        let rate = engine.as_ref().map_or(48_000.0, |e| e.sample_rate as f32);
        Self {
            tuner: Tuner::new(rate),
            sig_text: String::new(),
            folder_dialog: None,
            params,
            engine,
            settings,
            in_meter: Meter::default(),
            out_meter: Meter::default(),
            last_save: Instant::now(),
        }
    }

    fn save(&mut self) {
        self.settings.capture_from(&self.params);
        self.settings.save();
        self.last_save = Instant::now();
    }

    fn knob_row(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        let mut changed = false;
        let mut knob = |ui: &mut Ui, param: &amp_dsp::AtomicF32, label: &str, default: f32, d: f32| {
            let mut v = param.get();
            if Knob::new(&mut v, label).default_value(default).diameter(d).show(ui).changed() {
                param.set(v);
                changed = true;
            }
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            // One GAIN knob that follows the selected channel; each channel remembers its own.
            knob(ui, p.active_gain(), "GAIN", 5.0, 84.0);
            ui.add_space(14.0);
            knob(ui, &p.bass, "BASS", 5.0, 84.0);
            knob(ui, &p.mid, "MIDDLE", 5.0, 84.0);
            knob(ui, &p.treble, "TREBLE", 5.0, 84.0);
            ui.add_space(14.0);
            knob(ui, &p.volume, "VOLUME", 3.0, 84.0);
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.add_space(18.0);
                knob(ui, &p.gate, "GATE", 0.0, 52.0);
            });
        });
        if changed {
            // Debounced autosave so a crash or kill doesn't lose your sound.
            self.last_save = Instant::now() - Duration::from_secs(9);
        }
    }

    fn switches(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        let mut dirty = false;
        ui.horizontal(|ui| {
            group(ui, "CHANNEL", |ui| {
                // Two halves of one selector, so no gap between them.
                ui.spacing_mut().item_spacing.x = 2.0;
                let mut clean = !p.drive();
                if toggle(ui, &mut clean, "CLEAN", "Clean channel (C toggles channels)") {
                    p.set_drive(false);
                    dirty = true;
                }
                let mut drive = p.drive();
                if toggle(ui, &mut drive, "DISTORTION", "Distortion channel (C toggles channels)") {
                    p.set_drive(true);
                    dirty = true;
                }
            });
            ui.add_space(18.0);
            group(ui, "EFFECTS", |ui| {
                // Signal-chain order: cab, then reverb.
                let mut cab = p.cab();
                if toggle(ui, &mut cab, "CAB SIM", "Speaker cabinet simulation (turn off if you use a real amp/cab)") {
                    p.set_cab(cab);
                    dirty = true;
                }
                let mut reverb = p.reverb();
                if toggle(ui, &mut reverb, "REVERB", "Room reverb (R)") {
                    p.set_reverb(reverb);
                    dirty = true;
                }
            });
            // Bypass overrides everything, so it sits apart at the right edge.
            ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // Blank caption keeps the button on the same baseline as the other groups.
                ui.label(RichText::new(" ").size(10.0));
                // Row exactly one button tall and centered, so button text sits like the others.
                let row = vec2(ui.available_width(), TOGGLE_H);
                ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut bypass = p.bypass();
                    if toggle(ui, &mut bypass, "BYPASS", "Clean DI signal (Space)") {
                        p.set_bypass(bypass);
                    }
                    if map::gate_threshold_db(p.gate.get()).is_some() {
                        ui.add_space(8.0);
                        let open = p.gate_open.get() > 0.5;
                        let (txt, col) = if open { ("gate open", Color32::from_rgb(0x6C, 0xC0, 0x6C)) } else { ("gate closed", Color32::from_gray(110)) };
                        ui.label(RichText::new(txt).color(col).small());
                    }
                });
            });
        });
        if dirty {
            self.last_save = Instant::now() - Duration::from_secs(9);
        }
    }

    /// Metronome and recorder share one block: the tempo drives both.
    fn practice_panel(&mut self, ui: &mut Ui) {
        Frame::NONE
            .fill(PANEL)
            .stroke(Stroke::new(1.0, Color32::from_gray(55)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(22, 10))
            .show(ui, |ui| {
                self.metronome_row(ui);
                ui.add_space(4.0);
                self.recorder_row(ui);
            });
    }

    /// Start a take (with its count-in), or stop/cancel the current one.
    fn toggle_recording(&mut self) {
        let Ok(engine) = &mut self.engine else { return };
        let rec = &mut engine.recorder;
        if rec.is_recording() || rec.is_counting_in() {
            rec.stop();
        } else if let Err(e) = rec.start() {
            *rec.shared.error.lock().unwrap() = Some(format!("{e:#}"));
        }
    }

    /// Apply the recordings folder once the picker closes.
    fn poll_folder_dialog(&mut self) {
        let Some(rx) = &self.folder_dialog else { return };
        let picked = match rx.try_recv() {
            Ok(p) => p,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        self.folder_dialog = None;
        let (Some(dir), Ok(engine)) = (picked, &mut self.engine) else { return };
        // The settings file is text, so it can't hold a path that isn't.
        if dir.to_str().is_none() {
            *engine.recorder.shared.error.lock().unwrap() = Some("that folder's name isn't valid text".into());
            return;
        }
        engine.recorder.set_dir(dir.clone());
        // Let the message line show the new folder.
        *engine.recorder.shared.error.lock().unwrap() = None;
        if !engine.recorder.is_recording() && !engine.recorder.is_counting_in() {
            engine.recorder.last_take = None;
        }
        self.settings.record_dir = Some(dir);
        self.save();
    }

    fn metronome_row(&mut self, ui: &mut Ui) {
        let p = self.params.clone();
        let old_bpm = p.bpm();
        let mut bpm = old_bpm;
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(84.0, 30.0), egui::Sense::hover());
            ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, "METRONOME", FontId::proportional(10.0), Color32::from_gray(120));

            let mut on = p.metronome();
            let label = if on { "ON" } else { "OFF" };
            if toggle(ui, &mut on, label, "Metronome on/off (M). The click is not recorded.") {
                p.set_metronome(on);
            }

            ui.add_space(8.0);
            let step = |ui: &mut Ui, label: &str, hint: &str| {
                let text = RichText::new(label).strong().color(Color32::from_gray(170));
                let btn = egui::Button::new(text).fill(Color32::from_gray(40)).min_size(vec2(28.0, TOGGLE_H));
                ui.add(btn).on_hover_text(hint).clicked()
            };
            if step(ui, "−", "1 BPM slower") {
                bpm -= 1;
            }
            ui.scope(|ui| {
                ui.style_mut().override_font_id = Some(FontId::monospace(18.0));
                let value = egui::DragValue::new(&mut bpm).range(BPM_MIN..=BPM_MAX).speed(0.5);
                ui.add_sized(vec2(56.0, TOGGLE_H), value).on_hover_text("Drag to change, or click and type");
            });
            if step(ui, "+", "1 BPM faster") {
                bpm += 1;
            }
            ui.label(RichText::new("BPM").small().color(Color32::from_gray(140)));
            // Take the full width, like the other panels.
            ui.add_space(ui.available_width());
        });
        if bpm != old_bpm {
            p.set_bpm(bpm);
            self.last_save = Instant::now() - Duration::from_secs(9);
        }
    }

    fn recorder_row(&mut self, ui: &mut Ui) {
        let mut toggle_rec = false;
        let p = self.params.clone();
        let old_sig = p.time_sig();
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(84.0, 30.0), egui::Sense::hover());
            ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, "RECORDER", FontId::proportional(10.0), Color32::from_gray(120));

            let Ok(engine) = &mut self.engine else {
                ui.label(RichText::new("no audio").small().color(Color32::from_gray(110)));
                return;
            };
            let rec = &mut engine.recorder;
            let recording = rec.is_recording();
            let counting = rec.is_counting_in();

            let (label, fill, text) = if recording {
                ("■  STOP", REC_RED, Color32::WHITE)
            } else if counting {
                ("■  CANCEL", Color32::from_gray(40), ACCENT)
            } else {
                ("●  REC", Color32::from_gray(40), REC_RED)
            };
            let btn = egui::Button::new(RichText::new(label).small().strong().color(text)).fill(fill).min_size(vec2(78.0, TOGGLE_H));
            toggle_rec = ui.add(btn).on_hover_text("Counts in one bar, then records the amp sound plus a clean DI copy (Enter)").clicked();

            ui.add_enabled_ui(!recording && !counting, |ui| {
                ui.spacing_mut().interact_size.y = TOGGLE_H;
                time_sig_menu(ui, &p, &mut self.sig_text);
            })
            .response
            .on_hover_text("Time signature for the count-in and the metronome");

            ui.add_space(8.0);
            let secs = rec.seconds();
            let (time, time_color) = if counting {
                // Countdown: 4, 3, 2, 1. Same width as the time, so nothing moves.
                (format!("{:^7}", p.count_in.load(Ordering::Relaxed).max(1)), ACCENT)
            } else {
                let time = format!("{:02}:{:04.1}", (secs / 60.0) as u32, secs % 60.0);
                (time, if recording { Color32::from_gray(230) } else { Color32::from_gray(110) })
            };
            ui.label(RichText::new(time).font(FontId::monospace(18.0)).color(time_color));
            if recording {
                // Blinking "on air" dot.
                let on = (ui.input(|i| i.time) * 2.0) as i64 % 2 == 0;
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 5.0, if on { REC_RED } else { Color32::from_gray(50) });
            }
            ui.add_space(8.0);

            let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let dropped = rec.shared.dropped.load(Ordering::Relaxed);
            let (msg, color) = if let Some(e) = rec.error() {
                (e, Color32::from_rgb(0xE0, 0x60, 0x50))
            } else if dropped > 0 {
                (format!("disk too slow: {dropped} samples lost"), Color32::from_rgb(0xE0, 0x60, 0x50))
            } else if counting {
                (format!("Get ready… {old_sig} at {} BPM", p.bpm()), ACCENT)
            } else if let Some(take) = &rec.last_take {
                let di = name(take).replace(".wav", "-di.wav");
                let verb = if recording { "Recording" } else { "Saved" };
                (format!("{verb} {} + {di}", name(take)), Color32::from_gray(140))
            } else {
                (format!("Saves to {}", short_path(rec.dir())), Color32::from_gray(110))
            };
            // Buttons first, so a long message is cut short instead of pushing them out.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = |label: &str, width: f32| {
                    egui::Button::new(RichText::new(label).small().strong().color(Color32::from_gray(170)))
                        .fill(Color32::from_gray(40))
                        .min_size(vec2(width, TOGGLE_H))
                };
                let open = ui.add(button("OPEN FOLDER", 78.0)).on_hover_text(rec.dir().display().to_string());
                if open.clicked() {
                    let _ = std::fs::create_dir_all(rec.dir());
                    let _ = std::process::Command::new("xdg-open").arg(rec.dir()).spawn();
                }
                let can_change = !recording && !counting && self.folder_dialog.is_none();
                let change = ui
                    .add_enabled(can_change, button("CHANGE", 60.0))
                    .on_hover_text("Choose where recordings are saved");
                if change.clicked() {
                    self.folder_dialog = Some(pick_folder(rec.dir().to_owned()));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(msg).small().color(color)).truncate());
                });
            });
        });
        if toggle_rec {
            self.toggle_recording();
        }
        if p.time_sig() != old_sig {
            self.last_save = Instant::now() - Duration::from_secs(9);
        }
    }

    fn meters(&mut self, ui: &mut Ui) {
        let in_db = self.in_meter.update(self.params.in_peak.take());
        let out_db = self.out_meter.update(self.params.out_peak.take());
        ui.horizontal(|ui| {
            meter(ui, "IN", in_db, self.in_meter.clip_hold());
            ui.add_space(16.0);
            meter(ui, "OUT", out_db, self.out_meter.clip_hold());
        });
        if self.in_meter.clip_hold() {
            ui.label(
                RichText::new("Input is clipping: turn down the GAIN knob on the Scarlett.")
                    .color(Color32::from_rgb(0xE0, 0x60, 0x50))
                    .small(),
            );
        } else if self.in_meter.peak_db < -45.0 {
            ui.label(
                RichText::new("No guitar signal? Check cable, Input 1, INST button and the Scarlett gain.")
                    .color(Color32::from_gray(120))
                    .small(),
            );
        }
    }

    fn status(&self, ui: &mut Ui) {
        match &self.engine {
            Ok(e) => {
                let s = &e.stats;
                let under = s.underruns.load(Ordering::Relaxed) + s.xruns.load(Ordering::Relaxed);
                ui.label(
                    RichText::new(format!(
                        "{}  →  {}   ·   {} Hz · {} frames · ~{:.1} ms   ·   dropouts {}",
                        e.input_name,
                        e.output_name,
                        e.sample_rate,
                        s.quantum.load(Ordering::Relaxed),
                        e.latency_ms(),
                        under
                    ))
                    .color(Color32::from_gray(110))
                    .small(),
                );
            }
            Err(msg) => {
                ui.label(RichText::new(format!("Audio error: {msg}")).color(Color32::from_rgb(0xE0, 0x60, 0x50)));
            }
        }
    }
}

impl eframe::App for AmpApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_folder_dialog();
        // Shortcut keys, except while typing a tempo.
        let typing = ctx.egui_wants_keyboard_input();
        // Auto-repeat doesn't count, or holding Enter would start and cancel takes over and over.
        let pressed = |key| {
            !typing
                && ctx.input(|i| {
                    i.events.iter().any(|e| {
                        matches!(e, egui::Event::Key { key: k, pressed: true, repeat: false, .. } if *k == key)
                    })
                })
        };
        if pressed(egui::Key::Enter) {
            self.toggle_recording();
        }
        if pressed(egui::Key::M) {
            self.params.set_metronome(!self.params.metronome());
        }
        if pressed(egui::Key::Space) {
            self.params.set_bypass(!self.params.bypass());
        }
        if pressed(egui::Key::T) {
            self.params.set_mute(!self.params.mute());
        }
        if let Ok(e) = &mut self.engine {
            self.tuner.update(&mut e.tuner_rx, self.settings.tuner);
        }
        if pressed(egui::Key::R) {
            self.params.set_reverb(!self.params.reverb());
            self.last_save = Instant::now() - Duration::from_secs(9);
        }
        if pressed(egui::Key::C) {
            self.params.set_drive(!self.params.drive());
            self.last_save = Instant::now() - Duration::from_secs(9);
        }

        egui::CentralPanel::default().frame(Frame::NONE.fill(BG).inner_margin(Margin::same(16))).show(ui, |ui| {
            // Faceplate.
            Frame::NONE
                .fill(PANEL)
                .stroke(Stroke::new(2.0, Color32::from_rgb(0x8A, 0x6A, 0x30)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(22, 14))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("SIMPLE AMP").font(FontId::proportional(22.0)).color(ACCENT).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let on = !self.params.bypass() && !self.params.mute() && self.engine.is_ok();
                            let (c, r) = (ui.cursor().right_top() + vec2(-8.0, 12.0), 6.0);
                            ui.painter().circle_filled(c, r, if on { Color32::from_rgb(0xE0, 0x30, 0x20) } else { Color32::from_gray(50) });
                            ui.add_space(20.0);
                        });
                    });
                    ui.add_space(6.0);
                    self.knob_row(ui);
                    ui.add_space(4.0);
                    self.switches(ui);
                });
            ui.add_space(10.0);
            if self.tuner.show(ui, &self.params, self.engine.is_ok(), &mut self.settings.tuner) {
                self.last_save = Instant::now() - Duration::from_secs(9);
            }
            ui.add_space(10.0);
            self.practice_panel(ui);
            ui.add_space(12.0);
            self.meters(ui);
            ui.add_space(6.0);
            self.status(ui);
        });

        if self.last_save.elapsed() > Duration::from_secs(10) {
            self.save();
            self.last_save = Instant::now() + Duration::from_secs(3600); // until next change
        }
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    fn on_exit(&mut self) {
        // Finish any take now so its WAV headers are written even if exit is abrupt.
        if let Ok(e) = &mut self.engine {
            e.recorder.stop();
        }
        self.save();
    }
}

const TOGGLE_H: f32 = 24.0;
const REC_RED: Color32 = Color32::from_rgb(0xE0, 0x30, 0x20);

/// Show the desktop's folder picker, on its own thread so the window keeps running.
fn pick_folder(start: PathBuf) -> Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // The folder may not exist before the first take; the picker needs one that does.
        let start = start.ancestors().find(|p| p.is_dir()).unwrap_or(Path::new("/")).to_owned();
        let picked = rfd::FileDialog::new().set_title("Save recordings in").set_directory(start).pick_folder();
        let _ = tx.send(picked);
    });
    rx
}

/// The path with the home directory shortened to `~`.
fn short_path(path: &Path) -> String {
    match dirs::home_dir().and_then(|h| path.strip_prefix(h).ok().map(|p| p.to_owned())) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// Time signatures offered as buttons; any other can be typed.
const TIME_SIGS: [&str; 12] = ["2/4", "3/4", "4/4", "5/4", "6/4", "7/4", "3/8", "5/8", "6/8", "7/8", "9/8", "12/8"];

/// Time signature drop-down: common ones plus a box to type your own.
fn time_sig_menu(ui: &mut Ui, params: &Params, text: &mut String) {
    let current = params.time_sig();
    egui::ComboBox::from_id_salt("time_sig")
        .width(66.0)
        .selected_text(current.to_string())
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let mut picked = None;
            egui::Grid::new("time_sigs").num_columns(4).min_col_width(40.0).show(ui, |ui| {
                for (n, sig) in TIME_SIGS.iter().filter_map(|s| TimeSig::parse(s)).enumerate() {
                    if ui.selectable_label(sig == current, sig.to_string()).clicked() {
                        picked = Some(sig);
                    }
                    if n % 4 == 3 {
                        ui.end_row();
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let typed = TimeSig::parse(text);
                let bad = typed.is_none() && !text.trim().is_empty();
                let mut edit = egui::TextEdit::singleline(text).hint_text("e.g. 11/8").char_limit(7).desired_width(84.0);
                if bad {
                    edit = edit.text_color(Color32::from_rgb(0xE0, 0x60, 0x50));
                }
                let resp = ui.add(edit).on_hover_text("Your own: 1–32 beats over 1, 2, 4, 8, 16 or 32");
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                // Re-parse: the box may have changed this frame.
                let typed = TimeSig::parse(text);
                let set = ui.add_enabled(typed.is_some(), egui::Button::new("Set")).clicked();
                if enter && typed.is_none() {
                    resp.request_focus(); // Invalid: stay here to fix it.
                }
                if enter || set {
                    picked = picked.or(typed);
                }
            });
            if let Some(sig) = picked {
                params.set_time_sig(sig);
                text.clear();
                ui.close();
            }
        });
}

/// A small captioned cluster of switches.
fn group(ui: &mut Ui, caption: &str, add: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(caption).size(10.0).color(Color32::from_gray(120)));
        ui.horizontal(add);
    });
}

pub(crate) fn toggle(ui: &mut Ui, on: &mut bool, label: &str, hint: &str) -> bool {
    let text = RichText::new(label).small().strong().color(if *on { Color32::BLACK } else { Color32::from_gray(170) });
    let btn = egui::Button::new(text).fill(if *on { ACCENT } else { Color32::from_gray(40) }).min_size(vec2(78.0, TOGGLE_H));
    let resp = ui.add(btn).on_hover_text(hint);
    if resp.clicked() {
        *on = !*on;
        true
    } else {
        false
    }
}

/// Peak meter with fall-off and a clip indicator that holds for a moment.
struct Meter {
    peak_db: f32,
    last: Instant,
    clipped_at: Option<Instant>,
}

impl Default for Meter {
    fn default() -> Self {
        Self { peak_db: -90.0, last: Instant::now(), clipped_at: None }
    }
}

impl Meter {
    fn update(&mut self, peak: f32) -> f32 {
        let dt = self.last.elapsed().as_secs_f32();
        self.last = Instant::now();
        let db = map::lin_to_db(peak);
        self.peak_db = db.max(self.peak_db - 30.0 * dt).max(-90.0);
        if peak >= 0.98 {
            self.clipped_at = Some(Instant::now());
        }
        self.peak_db
    }
    fn clip_hold(&self) -> bool {
        self.clipped_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500))
    }
}

fn meter(ui: &mut Ui, label: &str, db: f32, clip: bool) {
    const W: f32 = 240.0;
    const H: f32 = 12.0;
    ui.label(RichText::new(label).small().color(Color32::from_gray(150)));
    let (rect, _) = ui.allocate_exact_size(vec2(W + 90.0, H), egui::Sense::hover());
    let bar = egui::Rect::from_min_size(rect.min, vec2(W, H));
    let p = ui.painter();
    p.rect_filled(bar, 2.0, Color32::from_gray(30));
    let frac = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let color = if db > -3.0 {
        Color32::from_rgb(0xE0, 0x50, 0x40)
    } else if db > -12.0 {
        Color32::from_rgb(0xE0, 0xC0, 0x40)
    } else {
        Color32::from_rgb(0x5C, 0xB8, 0x5C)
    };
    p.rect_filled(egui::Rect::from_min_size(bar.min, vec2(W * frac, H)), 2.0, color);
    // −12 / −6 dB ticks.
    for t in [-24.0f32, -12.0, -6.0] {
        let x = bar.min.x + W * (t + 60.0) / 60.0;
        p.line_segment([pos2(x, bar.min.y), pos2(x, bar.max.y)], Stroke::new(1.0, Color32::from_black_alpha(150)));
    }
    let clip_rect = egui::Rect::from_min_size(pos2(bar.max.x + 6.0, bar.min.y), vec2(H, H));
    p.rect_filled(clip_rect, 2.0, if clip { Color32::from_rgb(0xF0, 0x30, 0x20) } else { Color32::from_gray(40) });
    p.rect_stroke(clip_rect, 2.0, Stroke::new(1.0, Color32::from_gray(70)), StrokeKind::Inside);
    p.text(
        pos2(clip_rect.max.x + 6.0, clip_rect.center().y),
        Align2::LEFT_CENTER,
        if db > -89.0 { format!("{db:>5.1} dB") } else { "  -∞ dB".into() },
        FontId::monospace(11.0),
        Color32::from_gray(140),
    );
}
