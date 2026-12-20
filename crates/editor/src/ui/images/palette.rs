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
    pub(super) target: usize,
    original: [f32; 4],
    // A sampled RGB value can sit exactly on an 8-bit rounding boundary.
    // Convert back from HSV only after the user changes the HSV controls.
    rgb: [f32; 3],
    h: f32,
    s: f32,
    v: f32,
    code: String,
}

impl Picker {
    pub fn new(target: usize, original: [f32; 4]) -> Self {
        let rgb = [original[0], original[1], original[2]];
        let (h, s, v) = hsv_from_rgb(rgb);
        Self {
            target,
            original,
            rgb,
            h,
            s,
            v,
            code: hex(original),
        }
    }
    fn value(&self) -> [f32; 4] {
        let [r, g, b] = self.rgb;
        [r, g, b, 1.]
    }
    fn set_rgb(&mut self, rgb: [f32; 3]) {
        self.rgb = rgb;
        let (h, s, v) = hsv_from_rgb(rgb);
        if s > 0. {
            self.h = h;
        }
        self.s = s;
        self.v = v;
    }

    fn spectrum(&mut self, ui: &mut Ui, square: Rect, hue: Rect) {
        let mut touched = false;
        let mut focus = None;
        for (control, rect) in [square, hue].into_iter().enumerate() {
            let r = ui.interact(
                rect,
                ui.scope_id().with(("spectrum", control)),
                Sense::click_and_drag(),
            );
            let name = if control == 0 {
                "Насыщенность и яркость"
            } else {
                "Цветовой тон"
            };
            r.widget_info(|| {
                egui::WidgetInfo::slider(
                    r.enabled(),
                    if control == 0 {
                        f64::from(self.s) * 100.
                    } else {
                        f64::from(self.h) * 360.
                    },
                    name,
                )
            });
            if r.has_focus() {
                lock_arrows(ui, &r);
                let delta = ui.input(|i| {
                    let step = if i.modifiers.shift { 0.1 } else { 0.01 };
                    let axis = |a, b| f32::from(i.key_pressed(a)) - f32::from(i.key_pressed(b));
                    vec2(
                        axis(Key::ArrowRight, Key::ArrowLeft),
                        axis(Key::ArrowUp, Key::ArrowDown),
                    ) * step
                });
                if delta != Vec2::ZERO {
                    if control == 0 {
                        self.s = (self.s + delta.x).clamp(0., 1.);
                        self.v = (self.v + delta.y).clamp(0., 1.);
                    } else {
                        self.h = (self.h + delta.x + delta.y).clamp(0., 1.);
                    }
                    touched = true;
                }
                focus = Some(r.clone());
            }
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
            self.rgb = rgb_from_hsv((self.h, self.s, self.v));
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
        if let Some(focus) = &focus {
            keyboard_ring(ui, focus);
        }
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
                        self.rgb = rgb_from_hsv((self.h, self.s, self.v));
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
        let viewport = ctx.content_rect().size();
        let compact = viewport.x < 658. || viewport.y < 370.;
        let size = if compact {
            (viewport - vec2(44., 40.)).clamp(vec2(344., 246.), vec2(480., 308.))
        } else {
            vec2(602., 316.)
        };
        let dialog = Modal::new(egui::Id::unique("image-picker"), size.x)
            .margin(if compact { 12 } else { 18 })
            .spacing(0.)
            .backdrop_alpha(105)
            .show(ctx, |ui| {
                let (panel, _) = ui.allocate_exact_size(size, Sense::hover());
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
                    area(size.x - 28., 0., 26., 26.),
                    "close",
                    Icon::Close,
                    "Закрыть",
                    false,
                )
                .clicked()
                {
                    close = true;
                }
                let column = if compact { size.x - 158. } else { 260. };
                let columns = if compact {
                    ((column - 6.) / 28.).floor() as usize
                } else {
                    21
                };
                let rows = samples.len().div_ceil(columns);
                let sample_y = if compact {
                    size.y - 37. - 28. * rows as f32
                } else {
                    293.
                };
                let square = if compact {
                    area(0., 38., column - 40., sample_y - 48.)
                } else {
                    area(0., 42., 220., 220.)
                };
                self.spectrum(
                    ui,
                    square,
                    Rect::from_min_size(
                        square.right_top() + vec2(8., 0.),
                        vec2(18., square.height()),
                    ),
                );
                let fields_y = if compact { size.y - 173. } else { 129. };
                self.fields(ui, origin + vec2(column, fields_y));
                for (i, (text, pixel)) in [("Новый", self.value()), ("Текущий", self.original)]
                    .into_iter()
                    .enumerate()
                {
                    let x = column + i as f32 * 80.;
                    label(
                        ui.painter(),
                        origin + vec2(x, 42.),
                        Align2::LEFT_TOP,
                        text,
                        11.,
                        MUTED,
                    );
                    let rect = area(x, 59., 72., fields_y - 69.);
                    ui.painter().rect(
                        rect,
                        3.,
                        color(pixel),
                        Stroke::new(1.0_f32, EDGE),
                        StrokeKind::Inside,
                    );
                    if i == 1 {
                        let reset = ui.interact(rect, ui.scope_id().with("old"), Sense::click());
                        identify(&reset, "Вернуть исходный цвет", false);
                        keyboard_ring(ui, &reset);
                        if reset.on_hover_text("Вернуть исходный цвет").clicked()
                        {
                            *self = Self::new(self.target, self.original);
                        }
                    }
                }
                let action = |n: usize| {
                    if compact {
                        let width = (size.x - 16.) / 3.;
                        area((2 - n) as f32 * (width + 8.), size.y - 29., width, 29.)
                    } else {
                        area(455., 43. + n as f32 * 36., 124., 27.)
                    }
                };
                let ok = action(0);
                let valid = parse(&self.code).is_some();
                let r = ui
                    .add_enabled_ui(valid, |ui| {
                        ui.interact(ok, ui.scope_id().with("ok"), Sense::click())
                    })
                    .inner;
                ui.painter().rect_filled(
                    ok,
                    4.,
                    if !valid {
                        EDGE
                    } else if r.hovered() {
                        FOCUS
                    } else {
                        GOLD
                    },
                );
                identify(&r, "Выбрать цвет", false);
                keyboard_ring(ui, &r);
                label(
                    ui.painter(),
                    ok.center(),
                    Align2::CENTER_CENTER,
                    "Выбрать",
                    13.,
                    if valid { WELL } else { MUTED },
                );
                if r.clicked() {
                    accept = true;
                }
                if button(ui, action(1), "cancel", "Отмена", false).clicked() {
                    close = true;
                }
                if button(ui, action(2), "add", "В образцы", false).clicked() {
                    let value = self.value();
                    samples.retain(|p| color(*p) != color(value));
                    samples.push(value);
                    if samples.len() > 21 {
                        samples.remove(0);
                    }
                }
                if !compact {
                    label(
                        ui.painter(),
                        origin + vec2(0., 270.),
                        Align2::LEFT_TOP,
                        "Образцы",
                        11.,
                        MUTED,
                    );
                }
                for (i, pixel) in samples.iter().enumerate() {
                    let rect = area(
                        28. * (i % columns) as f32,
                        sample_y + 28. * (i / columns) as f32,
                        22.,
                        22.,
                    );
                    let r = ui.interact(rect, ui.scope_id().with(("sample", i)), Sense::click());
                    ui.painter().rect(
                        rect,
                        1.,
                        color(*pixel),
                        Stroke::new(1.0_f32, if r.hovered() { FOCUS } else { EDGE }),
                        StrokeKind::Inside,
                    );
                    keyboard_ring(ui, &r);
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            r.enabled(),
                            format!("Образец #{}", hex(*pixel)),
                        )
                    });
                    if r.on_hover_text(format!("#{}", hex(*pixel))).clicked() {
                        self.set_rgb([pixel[0], pixel[1], pixel[2]]);
                        self.code = hex(self.value());
                    }
                }
            });
        let submit = (ctx.memory(|m| m.focused().is_none()) || ctx.text_edit_focused())
            && modal::key(ctx, &dialog, egui::Modifiers::NONE, Key::Enter);
        if (accept || submit) && parse(&self.code).is_some() {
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
