//! The text colour dialog edits a copy of the colour. Only OK affects the draft.
use super::*;
use egui::ecolor::Hsva;

const PRESETS: [[u8; 3]; 7] = [
    [0, 0, 0],
    [255, 255, 255],
    [242, 61, 66],
    [255, 166, 51],
    [71, 191, 158],
    [64, 140, 255],
    [166, 102, 242],
];

pub(super) fn hex([r, g, b]: [u8; 3]) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

fn parse_hex(value: &str) -> Option<[u8; 3]> {
    let raw = value.trim();
    let raw = raw.strip_prefix('#').unwrap_or(raw);
    if !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| match raw.len() {
        3 => u8::from_str_radix(&raw[i..i + 1], 16).ok().map(|b| b * 17),
        6 => u8::from_str_radix(&raw[2 * i..2 * i + 2], 16).ok(),
        _ => None,
    };
    Some([byte(0)?, byte(1)?, byte(2)?])
}
fn hsv(rgb: [u8; 3]) -> Hsva {
    // The source picker interpolates the encoded sRGB values.
    Hsva::from_rgb(rgb.map(|c| f32::from(c) / 255.))
}
fn rgb(c: Hsva) -> [u8; 3] {
    c.to_rgb().map(|v| (v * 255.).round() as u8)
}
fn tint([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const LIMITS: [f32; 6] = [360., 100., 100., 255., 255., 255.];

#[derive(Clone)]
struct Picker {
    hsv: Hsva,
    values: [String; 7],
    invalid: Option<usize>,
}
impl Picker {
    fn set(&mut self, c: Hsva, editing: Option<usize>) {
        self.hsv = c;
        self.invalid = None;
        let [r, g, b] = rgb(c);
        for (i, number) in [
            360. * c.h,
            100. * c.s,
            100. * c.v,
            r.into(),
            g.into(),
            b.into(),
        ]
        .into_iter()
        .enumerate()
        {
            if editing != Some(i) {
                self.values[i] = format!("{number:.0}");
            }
        }
        if editing != Some(6) {
            self.values[6] = hex([r, g, b]);
        }
    }
    fn new(col: [u8; 3]) -> Self {
        let mut p = Self {
            hsv: hsv(col),
            values: Default::default(),
            invalid: None,
        };
        p.set(p.hsv, None);
        p
    }
    fn update(&mut self, i: usize) {
        self.invalid = Some(i);
        if i == 6 {
            if let Some(color) = parse_hex(&self.values[i]) {
                self.set(hsv(color), Some(i));
            }
            return;
        }
        let Ok(x) = self.values[i].trim().replace(',', ".").parse::<f32>() else {
            return;
        };
        let scale = LIMITS[i];
        if !(0.0..=scale).contains(&x) {
            return;
        }
        let mut c = self.hsv;
        match i {
            0 => c.h = x / 360.,
            1 => c.s = x / 100.,
            2 => c.v = x / 100.,
            _ => {
                let mut col = rgb(c);
                col[i - 3] = x.round() as u8;
                c = hsv(col);
            }
        }
        self.set(c, Some(i));
    }

    fn spectrum(&mut self, ui: &mut Ui, swatches: &[[u8; 3]], height: f32) {
        let mut color = self.hsv;
        if crate::components::color::spectrum(ui, &mut color, height) {
            self.set(color, None);
        }
        if height >= 160. {
            ui.label(RichText::new("Образцы").color(MUTED).size(12.));
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(4.);
            for &col in PRESETS.iter().chain(swatches) {
                let (r, response) = ui.allocate_exact_size(Vec2::splat(24.), Sense::click());
                let edge = if response.hovered() || theme::keyboard_focused(ui, &response) {
                    FOCUS
                } else {
                    EDGE
                };
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        response.enabled(),
                        format!("#{}", hex(col)),
                    )
                });
                ui.painter().rect(
                    r,
                    3.,
                    tint(col),
                    Stroke::new(1.0_f32, edge),
                    StrokeKind::Inside,
                );
                if response.on_hover_text(format!("#{}", hex(col))).clicked() {
                    self.set(hsv(col), None);
                }
            }
        });
    }
    fn fields(&mut self, ui: &mut Ui, original: [u8; 3], tight: bool) {
        ui.spacing_mut().item_spacing = vec2(6., if tight { 4. } else { 6. });
        if !tight {
            ui.horizontal(|ui| {
                for (title, color) in [("Новый", rgb(self.hsv)), ("Текущий", original)]
                {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.;
                        ui.label(RichText::new(title).size(11.).color(MUTED));
                        let (rect, _) = ui.allocate_exact_size(vec2(72., 60.), Sense::hover());
                        ui.painter().rect(
                            rect,
                            3.,
                            tint(color),
                            Stroke::new(1.0_f32, EDGE),
                            StrokeKind::Inside,
                        );
                    });
                }
            });
            ui.add_space(5.);
        }
        for row in 0..4 {
            ui.horizontal(|ui| {
                for i in if row < 3 {
                    [Some(row), Some(row + 3)]
                } else {
                    [Some(6), None]
                }
                .into_iter()
                .flatten()
                {
                    let (rect, _) = ui.allocate_exact_size(vec2(11., 30.), Sense::hover());
                    widgets::label(
                        ui,
                        rect.center(),
                        Align2::CENTER_CENTER,
                        ["H", "S", "V", "R", "G", "B", "#"][i],
                        12.,
                        MUTED,
                    );
                    let id = ui.id().with(i);
                    let (_, slot) = ui.allocate_space(vec2(if i == 6 { 144. } else { 58. }, 30.));
                    let text = &mut self.values[i];
                    let edit = widgets::field(ui, id, slot, text, "", 1., false);
                    let r = if i == 6 {
                        edit
                    } else {
                        crate::components::number::draft(
                            ui,
                            slot,
                            edit,
                            text,
                            crate::components::number::DraftNumber::Decimal {
                                range: 0.0..=LIMITS[i],
                                mixed: None,
                            },
                        )
                    };
                    if r.changed() {
                        self.update(i);
                    }
                    if self.invalid == Some(i) {
                        ui.painter().rect_stroke(
                            slot,
                            5.,
                            Stroke::new(1.0_f32, theme::ERROR),
                            StrokeKind::Inside,
                        );
                    }
                    if i == 6
                        && r.gained_focus()
                        && let Some(mut edit) = TextEdit::load_state(ui.ctx(), r.id)
                    {
                        edit.cursor.set_char_range(Some(CCursorRange::two(
                            CCursor::new(0),
                            CCursor::new(self.values[i].chars().count()),
                        )));
                        edit.store(ui.ctx(), r.id);
                    }
                }
            });
        }
    }
}

pub(super) fn show(ctx: &Context, id: Id, s: &mut Session) {
    let Some(original) = s.color else {
        return;
    };
    let mut p = ctx
        .data(|m| m.get_temp::<Picker>(id))
        .unwrap_or_else(|| Picker::new(original));
    let mut apply = false;
    let mut close = false;
    let size = ctx.content_rect().size();
    let tight = size.y < 410.;
    let margin = if tight { 10 } else { 18 };
    let outer = (size - Vec2::splat(if tight { 16. } else { 32. })).min(vec2(528., 414.));
    let inner = outer - Vec2::splat(2. * f32::from(margin) + 2.);
    let enter = (ctx.text_edit_focused() || ctx.memory(|m| m.focused().is_none()))
        && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    let modal = egui::Modal::new(id)
        .area(
            egui::Modal::default_area(id)
                .default_size(outer)
                .fade_in(false),
        )
        .frame(
            Frame::new()
                .inner_margin(margin)
                .corner_radius(14.)
                .fill(PANEL)
                .stroke(Stroke::new(1.0_f32, widgets::accent(FOCUS, 0.4))),
        )
        .backdrop_color(Color32::from_black_alpha(185))
        .show(ctx, |ui| {
            ui.set_width(inner.x);
            widgets::surface(ui, inner.y, f32::from(margin), 13., |ui| {
                let gap = if tight { 5. } else { 10. };
                ui.spacing_mut().item_spacing = vec2(8., gap);
                ui.horizontal(|ui| {
                    widgets::heading(
                        ui,
                        if s.draft.selection.is_empty() {
                            "Цвет вводимого текста"
                        } else {
                            "Цвет выделенного текста"
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = widgets::icon_button(ui, Icon::Close, "Закрыть выбор цвета · Esc")
                            .clicked();
                    });
                });
                let h = (inner.y - 62. - 2. * gap).max(76.);
                let plane = (h - if tight { 32. } else { 62. }).clamp(70., 218.);
                egui::ScrollArea::vertical()
                    .id_salt("colors")
                    .max_height(h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 16.;
                            let w = (ui.available_width() - 186.).max(110.);
                            ui.allocate_ui_with_layout(
                                vec2(w, 0.),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(w);
                                    ui.spacing_mut().item_spacing.y = 6.;
                                    p.spectrum(ui, &s.swatches, plane);
                                },
                            );
                            ui.allocate_ui_with_layout(
                                vec2(170., 0.),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    p.fields(ui, original, tight);
                                },
                            );
                        });
                    });
                ui.horizontal(|ui| {
                    ui.set_height(30.);
                    if let Some(i) = p.invalid {
                        let error = match i {
                            0 => "Тон от 0 до 360",
                            1 | 2 => "Значение от 0 до 100",
                            6 => "HEX из 3 или 6 цифр",
                            _ => "Значение от 0 до 255",
                        };
                        ui.label(RichText::new(error).size(12.).color(theme::ERROR));
                    } else {
                        let col = rgb(p.hsv);
                        if tight {
                            for (value, hint) in [(col, "Новый цвет"), (original, "Текущий цвет")]
                            {
                                let (r, swatch) =
                                    ui.allocate_exact_size(Vec2::splat(26.), Sense::hover());
                                ui.painter().rect(
                                    r,
                                    4.,
                                    tint(value),
                                    Stroke::new(1.0_f32, EDGE),
                                    StrokeKind::Inside,
                                );
                                swatch.on_hover_text(hint);
                            }
                        }
                        let unique = !PRESETS.contains(&col) && !s.swatches.contains(&col);
                        if ui
                            .add_enabled_ui(unique, |ui| widgets::action(ui, "В образцы", false))
                            .inner
                            .on_disabled_hover_text("Образец уже в палитре")
                            .clicked()
                        {
                            s.swatches.push(col);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        apply = ui
                            .add_enabled_ui(p.invalid.is_none(), |ui| {
                                widgets::action(ui, "ОК", true)
                            })
                            .inner
                            .clicked();
                        close |= widgets::action(ui, "Отмена", false).clicked();
                    });
                });
            });
        });
    if !close && p.invalid.is_none() && (apply || enter) {
        let mut next = s.draft.clone();
        s.style(&mut next, |f| f.color = Some(rgb(p.hsv)));
        s.edit(next, None, ctx.input(|i| i.time));
        close = true;
    }
    if close || modal.should_close() {
        ctx.data_mut(|m| m.remove::<Picker>(id));
        s.color = None;
        s.rewrite_fields = true;
    } else {
        ctx.data_mut(|m| m.insert_temp(id, p));
    }
}
