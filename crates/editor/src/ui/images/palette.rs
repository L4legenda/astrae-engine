//! The studio uses display RGB for brush colours, including HSV conversion.
use super::*;
use crate::components::modal::{self, Modal};
use egui::ecolor::{hsv_from_rgb, rgb_from_hsv};

pub fn color(pixel: [f32; 4]) -> Color32 {
    let [r, g, b, a] = pixel.map(|v| (255. * v.clamp(0., 1.)).round() as u8);
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn hex(pixel: [f32; 4]) -> String {
    let [r, g, b, _] = color(pixel).to_srgba_unmultiplied();
    format!("{r:02X}{g:02X}{b:02X}")
}
pub(super) fn parse(value: &str) -> Option<[f32; 3]> {
    let digits = value.trim().trim_start_matches('#');
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some([16, 8, 0].map(|s| ((value >> s) & 255) as f32 / 255.))
}

pub struct Picker {
    target: usize,
    original: [f32; 4],
    h: f32,
    s: f32,
    v: f32,
    code: String,
}

impl Picker {
    pub fn new(target: usize, original: [f32; 4]) -> Self {
        let (h, s, v) = hsv_from_rgb([original[0], original[1], original[2]]);
        Self {
            target,
            original,
            h,
            s,
            v,
            code: hex(original),
        }
    }
    fn value(&self) -> [f32; 4] {
        let [r, g, b] = rgb_from_hsv((self.h, self.s, self.v));
        [r, g, b, 1.]
    }
    fn set_rgb(&mut self, rgb: [f32; 3]) {
        let (h, s, v) = hsv_from_rgb(rgb);
        if s > 0. {
            self.h = h;
        }
        self.s = s;
        self.v = v;
    }

    fn spectrum(&mut self, ui: &mut Ui, square: Rect, hue: Rect) {
        let mut touched = false;
        for (control, rect) in [square, hue].into_iter().enumerate() {
            let r = ui.interact(
                rect,
                ui.scope_id().with(("spectrum", control)),
                Sense::click_and_drag(),
            );
            if (r.clicked() || r.is_pointer_button_down_on() || r.drag_stopped())
                && let Some(point) = r.interact_pointer_pos()
            {
                let t = (rect.clamp(point) - rect.min) / rect.size();
                if control == 0 {
                    self.s = t.x;
                    self.v = 1. - t.y;
                } else {
                    self.h = 1. - t.y;
                }
                touched = true;
            }
        }
        if touched {
            self.code = hex(self.value());
        }
        let p = ui.painter();
        let hue_color = |h| {
            let [r, g, b] = rgb_from_hsv((h, 1., 1.));
            color([r, g, b, 1.])
        };
        // Draw white→hue and overlay transparent→black for the exact s·v cross-term.
        gradient(p, square, Color32::WHITE, hue_color(self.h), false);
        gradient(p, square, Color32::TRANSPARENT, Color32::BLACK, true);
        for i in 0..6 {
            let a = i as f32 / 6.;
            let b = (i + 1) as f32 / 6.;
            let band = Rect::from_min_max(
                hue.min + vec2(0., hue.height() * a),
                hue.right_top() + vec2(0., hue.height() * b),
            );
            gradient(p, band, hue_color(1. - a), hue_color(1. - b), true);
        }
        let mark = Rect::from_center_size(
            hue.left_bottom() + vec2(hue.width() * 0.5, -self.h * hue.height()),
            vec2(24., 4.),
        );
        p.rect_stroke(
            mark,
            0.,
            Stroke::new(3.0_f32, Color32::BLACK),
            StrokeKind::Middle,
        );
        p.rect_stroke(
            mark,
            0.,
            Stroke::new(1.0_f32, Color32::WHITE),
            StrokeKind::Middle,
        );
        let at = square.left_bottom() + square.size() * vec2(self.s, -self.v);
        let clip = ui.painter_at(square);
        clip.circle_stroke(at, 5., Stroke::new(3.0_f32, Color32::BLACK));
        clip.circle_stroke(at, 5., Stroke::new(1.0_f32, Color32::WHITE));
    }

    fn fields(&mut self, ui: &mut Ui, origin: Pos2) {
        let mut hsv = [self.h * 360., self.s * 100., self.v * 100.];
        let [r, g, b, _] = self.value();
        let mut rgb = [r * 255., g * 255., b * 255.];
        for (j, (values, labels)) in [(&mut hsv, ["H", "S", "V"]), (&mut rgb, ["R", "G", "B"])]
            .into_iter()
            .enumerate()
        {
            for i in 0..3 {
                let min = origin + vec2(84. * j as f32, 33. * i as f32);
                label(
                    ui.painter(),
                    min + vec2(0., 14.),
                    Align2::LEFT_CENTER,
                    labels[i],
                    12.,
                    MUTED,
                );
                let rect = Rect::from_min_size(min + vec2(16., 0.), vec2(58., 28.));
                let max = if j == 1 {
                    255.
                } else if i == 0 {
                    360.
                } else {
                    100.
                };
                if ui
                    .put(
                        rect,
                        egui::DragValue::new(&mut values[i])
                            .range(0.0..=max)
                            .fixed_decimals(0),
                    )
                    .changed()
                {
                    if j == 0 {
                        self.h = values[0] / 360.;
                        self.s = values[1] / 100.;
                        self.v = values[2] / 100.;
                    } else {
                        self.set_rgb(values.map(|n| n / 255.));
                    }
                    self.code = hex(self.value());
                }
            }
        }
        label(
            ui.painter(),
            origin + vec2(0., 118.),
            Align2::LEFT_CENTER,
            "#",
            12.,
            MUTED,
        );
        let hex = Rect::from_min_size(origin + vec2(14., 104.), vec2(143., 28.));
        let field = ui.put(
            hex,
            egui::TextEdit::singleline(&mut self.code)
                .char_limit(7)
                .margin(egui::Margin::symmetric(7, 6)),
        );
        if field.changed()
            && let Some(rgb) = parse(&self.code)
        {
            self.set_rgb(rgb);
        }
        if parse(&self.code).is_none() {
            ui.painter()
                .rect_stroke(hex, 3., Stroke::new(1.0_f32, ERROR), StrokeKind::Inside);
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        colors: &mut [[f32; 4]; 2],
        samples: &mut Vec<[f32; 4]>,
    ) -> bool {
        let mut close = false;
        let mut accept = false;
        let dialog = Modal::new(egui::Id::unique("image-picker"), 602.)
            .margin(18)
            .spacing(0.)
            .backdrop_alpha(105)
            .show(ctx, |ui| {
                let (panel, _) = ui.allocate_exact_size(vec2(602., 316.), Sense::hover());
                let origin = panel.min;
                let area = |x, y, w, h| Rect::from_min_size(origin + vec2(x, y), vec2(w, h));
                label(
                    ui.painter(),
                    origin + vec2(0., 14.),
                    Align2::LEFT_CENTER,
                    if self.target == 0 {
                        "Основной цвет"
                    } else {
                        "Фоновый цвет"
                    },
                    17.,
                    TEXT,
                );
                if glyph(
                    ui,
                    area(574., 0., 26., 26.),
                    "close",
                    Icon::Close,
                    "Закрыть",
                    false,
                )
                .clicked()
                {
                    close = true;
                }
                self.spectrum(ui, area(0., 42., 220., 220.), area(228., 42., 18., 220.));
                self.fields(ui, origin + vec2(260., 129.));
                for (i, (text, pixel)) in [("Новый", self.value()), ("Текущий", self.original)]
                    .into_iter()
                    .enumerate()
                {
                    let x = 260. + i as f32 * 80.;
                    label(
                        ui.painter(),
                        origin + vec2(x, 42.),
                        Align2::LEFT_TOP,
                        text,
                        11.,
                        MUTED,
                    );
                    let rect = area(x, 59., 72., 60.);
                    ui.painter().rect(
                        rect,
                        3.,
                        color(pixel),
                        Stroke::new(1.0_f32, EDGE),
                        StrokeKind::Inside,
                    );
                    if i == 1
                        && ui
                            .interact(rect, ui.scope_id().with("old"), Sense::click())
                            .clicked()
                    {
                        *self = Self::new(self.target, self.original);
                    }
                }
                let ok = area(455., 43., 124., 27.);
                let r = ui.interact(ok, ui.scope_id().with("ok"), Sense::click());
                ui.painter()
                    .rect_filled(ok, 4., if r.hovered() { FOCUS } else { GOLD });
                label(
                    ui.painter(),
                    ok.center(),
                    Align2::CENTER_CENTER,
                    "ОК",
                    13.,
                    WELL,
                );
                if r.clicked() {
                    accept = true;
                }
                if button(ui, area(455., 79., 124., 27.), "cancel", "Отмена", false).clicked()
                {
                    close = true;
                }
                if button(ui, area(455., 115., 124., 27.), "add", "В образцы", false).clicked()
                {
                    let value = self.value();
                    samples.retain(|p| color(*p) != color(value));
                    samples.push(value);
                    if samples.len() > 21 {
                        samples.remove(0);
                    }
                }
                label(
                    ui.painter(),
                    origin + vec2(0., 270.),
                    Align2::LEFT_TOP,
                    "Образцы",
                    11.,
                    MUTED,
                );
                for (i, pixel) in samples.iter().enumerate() {
                    let rect = area(28. * i as f32, 293., 22., 22.);
                    let r = ui.interact(rect, ui.scope_id().with(("sample", i)), Sense::click());
                    ui.painter().rect(
                        rect,
                        1.,
                        color(*pixel),
                        Stroke::new(1.0_f32, if r.hovered() { FOCUS } else { EDGE }),
                        StrokeKind::Inside,
                    );
                    if r.clicked() {
                        self.set_rgb([pixel[0], pixel[1], pixel[2]]);
                        self.code = hex(self.value());
                    }
                }
            });
        if (accept || modal::key(ctx, &dialog, egui::Modifiers::NONE, Key::Enter))
            && parse(&self.code).is_some()
        {
            colors[self.target] = self.value();
            return true;
        }
        close || dialog.should_close()
    }
}

pub fn gradient(p: &Painter, rect: Rect, start: Color32, end: Color32, vertical: bool) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.min, start);
    mesh.colored_vertex(rect.right_top(), if vertical { start } else { end });
    mesh.colored_vertex(rect.left_bottom(), if vertical { end } else { start });
    mesh.colored_vertex(rect.max, end);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(2, 1, 3);
    p.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hex_hsv_and_rgb_agree_in_srgb() {
        let mut picker = Picker::new(0, [0., 0., 0., 1.]);
        picker.set_rgb(parse("#ff8800").unwrap());
        assert_eq!(hex(picker.value()), "FF8800");
        assert_eq!((picker.h * 360.).round(), 32.);
        assert!(parse("ff99XX").is_none());
    }
}
