//! An amp-style rotary knob: drag up/down or scroll to turn, double-click to reset,
//! hold Shift for fine control.

use std::f32::consts::PI;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};

pub const ACCENT: Color32 = Color32::from_rgb(0xE8, 0xA8, 0x38);
const CREAM: Color32 = Color32::from_rgb(0xF0, 0xE6, 0xD0);

const START: f32 = 0.75 * PI; // 0 on the dial (bottom-left)
const SWEEP: f32 = 1.5 * PI; // 270° of rotation

pub struct Knob<'a> {
    value: &'a mut f32,
    label: &'a str,
    min: f32,
    max: f32,
    default: f32,
    diameter: f32,
}

impl<'a> Knob<'a> {
    pub fn new(value: &'a mut f32, label: &'a str) -> Self {
        Self { value, label, min: 0.0, max: 10.0, default: 5.0, diameter: 84.0 }
    }
    pub fn default_value(mut self, v: f32) -> Self {
        self.default = v;
        self
    }
    pub fn diameter(mut self, d: f32) -> Self {
        self.diameter = d;
        self
    }

    fn angle(&self, v: f32) -> f32 {
        START + SWEEP * ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let d = self.diameter;
        let label_h = 34.0;
        let (rect, mut resp) = ui.allocate_exact_size(vec2(d + 24.0, d + 24.0 + label_h), Sense::click_and_drag());
        let center = pos2(rect.center().x, rect.top() + 12.0 + d / 2.0);
        let r = d / 2.0;

        // --- Interaction ---
        let range = self.max - self.min;
        let fine = ui.input(|i| i.modifiers.shift);
        let speed = if fine { 0.001 } else { 0.006 } * range;
        let mut v = *self.value;
        if resp.dragged() {
            let dlt = resp.drag_delta();
            v += (dlt.x - dlt.y) * speed;
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                v += scroll * speed * 0.5;
            }
        }
        if resp.double_clicked() {
            v = self.default;
        }
        let v = v.clamp(self.min, self.max);
        if v != *self.value {
            *self.value = v;
            resp.mark_changed();
        }

        // --- Drawing ---
        let painter = ui.painter_at(rect.expand(4.0));
        let active = resp.hovered() || resp.dragged();

        // Scale ticks and numbers 0..10.
        for i in 0..=10 {
            let a = self.angle(self.min + range * i as f32 / 10.0);
            let dir = Vec2::angled(a);
            let (r0, r1) = if i % 5 == 0 { (r + 3.0, r + 10.0) } else { (r + 3.0, r + 7.0) };
            painter.line_segment([center + dir * r0, center + dir * r1], Stroke::new(1.5, Color32::from_gray(150)));
        }

        // Value arc.
        let arc = |from: f32, to: f32, radius: f32| -> Vec<Pos2> {
            let n = 48;
            (0..=n).map(|k| center + Vec2::angled(from + (to - from) * k as f32 / n as f32) * radius).collect()
        };
        painter.add(Shape::line(arc(START, START + SWEEP, r + 1.0), Stroke::new(3.0, Color32::from_gray(45))));
        painter.add(Shape::line(arc(START, self.angle(v), r + 1.0), Stroke::new(3.0, ACCENT)));

        // Knob body: dark skirt, lighter cap.
        painter.circle_filled(center + vec2(0.0, 2.0), r - 2.0, Color32::from_black_alpha(120));
        painter.circle_filled(center, r - 3.0, Color32::from_gray(22));
        painter.circle_stroke(center, r - 3.0, Stroke::new(1.0, Color32::from_gray(70)));
        let cap = if active { Color32::from_gray(58) } else { Color32::from_gray(44) };
        painter.circle_filled(center, r * 0.62, cap);
        painter.circle_stroke(center, r * 0.62, Stroke::new(1.0, Color32::from_gray(90)));

        // Pointer.
        let dir = Vec2::angled(self.angle(v));
        painter.line_segment([center + dir * (r * 0.2), center + dir * (r - 6.0)], Stroke::new(3.5, CREAM));

        // Label and value.
        let text_y = center.y + r + 14.0;
        painter.text(pos2(center.x, text_y), Align2::CENTER_TOP, self.label, FontId::proportional(15.0), CREAM);
        let value_color = if active { ACCENT } else { Color32::from_gray(140) };
        painter.text(
            pos2(center.x, text_y + 17.0),
            Align2::CENTER_TOP,
            format!("{v:.1}"),
            FontId::monospace(12.0),
            value_color,
        );

        resp.on_hover_cursor(egui::CursorIcon::ResizeVertical)
    }
}
