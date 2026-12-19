//! Toolbar for draft editing. The same commands are available in the
//! overflow menu when there is no room for the full group.
use super::*;
use crate::{components::menu, editor::narrative::text::Draft};

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(11., 19.), Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1.0_f32, EDGE));
}

pub(super) fn header(
    ui: &mut Ui,
    s: &mut Session,
    now: f64,
    find: &mut bool,
    shortcuts: bool,
) -> bool {
    let width = ui.available_width();
    let compact = width < 720.;
    let clipboard = width >= 970.;
    let mut closed = false;
    if shortcuts {
        if key(ui, Modifiers::CTRL | Modifiers::SHIFT, Key::Z) || key(ui, Modifiers::CTRL, Key::Y) {
            s.history(true);
        } else if key(ui, Modifiers::CTRL, Key::Z) {
            s.history(false);
        }
    }
    ui.horizontal(|ui| {
        ui.set_height(32.);
        ui.spacing_mut().item_spacing.x = 4.;
        let (label, _) =
            ui.allocate_exact_size(vec2(if compact { 146. } else { 204. }, 32.), Sense::hover());
        let text = if s.preview {
            format!("Просмотр · #{}", s.node)
        } else if compact {
            format!("Текст · нода #{}", s.node)
        } else {
            format!("Редактор текста · #{}", s.node)
        };
        widgets::clipped_font(
            ui,
            label,
            &text,
            widgets::strong(if compact { 15. } else { 17. }),
            TEXT,
        );
        if !s.preview {
            for (redo, symbol, hint) in [
                (false, Icon::Undo, "Отменить · Ctrl+Z"),
                (true, Icon::Redo, "Повторить · Ctrl+Shift+Z"),
            ] {
                if ui
                    .add_enabled_ui(s.has_history(redo), |ui| {
                        widgets::icon_button(ui, symbol, hint)
                    })
                    .inner
                    .on_disabled_hover_text(hint)
                    .clicked()
                {
                    s.history(redo);
                }
            }
            if !compact {
                divider(ui);
                clipboard_tools(ui, s, now, true, clipboard);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, Icon::Close, "Закрыть · Esc").clicked() {
                closed = true;
            }
            divider(ui);
            let (symbol, title) = if s.preview {
                (Icon::Pencil, "Редактировать")
            } else {
                (Icon::Visible, "Предпросмотр")
            };
            if widgets::command(ui, symbol, if compact { "" } else { title }, title, false)
                .clicked()
            {
                s.preview = !s.preview;
                s.rewrite_fields = true;
                s.find_open = false;
            }
            let hint = "Поиск и замена · Ctrl+F";
            if widgets::command(
                ui,
                Icon::Search,
                if compact { "" } else { "Найти" },
                hint,
                false,
            )
            .clicked()
            {
                s.find_open = !s.find_open;
                s.preview = false;
                *find = s.find_open;
                s.rewrite_fields = !s.find_open;
            }
            if !s.preview {
                let more = widgets::icon_button(ui, Icon::More, "Ещё действия с текстом");
                menu::popup(&more).show(|ui| {
                    ui.set_width(244.);
                    egui::ScrollArea::vertical()
                        .max_height((ui.ctx().content_rect().height() - 94.).max(80.))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = vec2(3., 4.);
                            if !clipboard {
                                ui.horizontal_wrapped(|ui| {
                                    clipboard_tools(ui, s, now, compact, true)
                                });
                                widgets::divider(ui);
                            }
                            let mut next = s.draft.clone();
                            if width < 800. {
                                ui.horizontal(|ui| paragraph(ui, &mut next));
                                ui.horizontal(|ui| {
                                    lists(ui, &mut next);
                                    spacing(ui, &mut next);
                                });
                                widgets::divider(ui);
                            }
                            if tool(ui, "Убрать пробелы в конце строк", false, true).clicked()
                            {
                                trim(&mut next);
                            }
                            if tool(ui, "Сбросить оформление", false, !next.selection.is_empty())
                                .on_hover_text("Сбросить оформление выделенного фрагмента")
                                .clicked()
                            {
                                next.paint(|f| *f = TextFormat::default());
                            }
                            if !next.same_content(&s.draft) {
                                s.edit(next, None, now);
                                s.rewrite_fields = true;
                                ui.close();
                            }
                        });
                });
            }
        });
    });
    closed
}

fn clipboard_tools(ui: &mut Ui, s: &mut Session, now: f64, select: bool, clipboard: bool) {
    if select
        && tool(ui, "Выделить всё", false, true)
            .on_hover_text("Ctrl+A")
            .clicked()
    {
        s.draft.selection = 0..s.draft.text.len();
        s.rewrite_fields = true;
    }
    if !clipboard {
        return;
    }
    let selected = !s.draft.selection.is_empty();
    let cut = tool(ui, "Вырезать", false, selected)
        .on_hover_text("Ctrl+X")
        .clicked();
    if tool(ui, "Копировать", false, selected)
        .on_hover_text("Ctrl+C")
        .clicked()
        || cut
    {
        let range = s.draft.selection.clone();
        ui.ctx().copy_text(s.draft.text[range.clone()].to_owned());
        if cut {
            let mut next = s.draft.clone();
            next.replace(range.clone(), "");
            next.selection = range.start..range.start;
            s.edit(next, None, now);
        }
        s.rewrite_fields = true;
    }
    if tool(ui, "Вставить", false, true)
        .on_hover_text("Ctrl+V")
        .clicked()
    {
        s.rewrite_fields = true;
        s.find_open = false;
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }
}

fn trim(next: &mut Draft) {
    let mut at = 0;
    let mut ranges = vec![];
    for line in next.text.split('\n') {
        let end = line.trim_end().len();
        if end < line.len() {
            ranges.push(at + end..at + line.len());
        }
        at += line.len() + 1;
    }
    for range in ranges.into_iter().rev() {
        next.replace(range, "");
    }
    next.selection = next.text.len()..next.text.len();
}

fn paragraph(ui: &mut Ui, next: &mut Draft) {
    for (v, hint) in [
        (TextAlign::Left, "По левому краю"),
        (TextAlign::Center, "По центру"),
        (TextAlign::Right, "По правому краю"),
        (TextAlign::Justified, "По ширине"),
    ] {
        let (rect, r) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
        let selected = next.format.alignment == v;
        let ink = widgets::selection(ui, &r, selected, 1.);
        for i in 0..4 {
            let w = if i % 2 == 0 || v == TextAlign::Justified {
                16.
            } else {
                10.
            };
            let left = rect.center().x
                + match v {
                    TextAlign::Center => -w / 2.,
                    TextAlign::Right => 8. - w,
                    _ => -8.,
                };
            ui.painter().hline(
                left..=left + w,
                rect.center().y - 6. + 4. * i as f32,
                Stroke::new(1.5_f32, ink),
            );
        }
        r.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                r.enabled(),
                selected,
                hint,
            )
        });
        if r.on_hover_text(hint).clicked() {
            next.format.alignment = v;
        }
    }
}

fn lists(ui: &mut Ui, next: &mut Draft) {
    for (numbered, title) in [
        (false, "Маркированный список"),
        (true, "Нумерованный список"),
    ] {
        let (rect, r) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
        let ink = widgets::plate(ui, &r, 6., false);
        if numbered {
            for i in 0..2 {
                let p = rect.center() + vec2(-6., i as f32 * 9. - 4.5);
                widgets::label(ui, p, Align2::CENTER_CENTER, i + 1, 9., ink);
                ui.painter()
                    .hline((p.x + 5.)..=(p.x + 15.), p.y, Stroke::new(1.5_f32, ink));
            }
        } else {
            for y in [-6., 0., 6.] {
                let p = rect.center() + vec2(-6., y);
                ui.painter().circle_filled(p, 1.4, ink);
                ui.painter()
                    .hline((p.x + 5.)..=(p.x + 15.), p.y, Stroke::new(1.5_f32, ink));
            }
        }
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), title));
        if r.on_hover_text(title).clicked() {
            *next = toggle_list(next, numbered);
        }
    }
}

fn spacing(ui: &mut Ui, next: &mut Draft) {
    let value = &mut next.format.line_height;
    if tool(
        ui,
        &format!("Интервал {}", value.to_string().replace('.', ",")),
        false,
        true,
    )
    .on_hover_text("Межстрочный интервал")
    .clicked()
    {
        *value = if *value < 1.4 {
            1.5
        } else if *value < 1.9 {
            2.
        } else {
            1.2
        };
    }
}

pub(super) fn formatting(ui: &mut Ui, s: &mut Session, now: f64, shortcuts: bool) -> bool {
    let width = ui.available_width();
    let mut next = s.draft.clone();
    let selected = !next.selection.is_empty();
    let style = next.selected_format();
    let mut group = None;
    let mut valid = true;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(3., 0.);
        let down = tool(ui, "A−", false, selected)
            .on_hover_text("Уменьшить размер шрифта")
            .clicked();
        let id = ui.id().with("size");
        if !ui.memory(|m| m.has_focus(id)) {
            s.size_text = if selected && !next.all_selected(|f| f.font_size == style.font_size) {
                "—".into()
            } else {
                style.font_size.to_string()
            };
        }
        let edit = input(ui, id, &mut s.size_text, "", 52., selected);
        if selected && s.size_text != "—" {
            if let Ok(size @ 8.0..=72.0) = s.size_text.trim().replace(',', ".").parse::<f32>() {
                if edit.changed() {
                    next.paint(|f| f.font_size = size);
                    group = Some(Input::Size);
                }
            } else {
                valid = false;
            }
        }
        let up = tool(ui, "A+", false, selected)
            .on_hover_text("Увеличить размер шрифта")
            .clicked();
        if up || down {
            let size = (style.font_size + if up { 1. } else { -1. }).clamp(8., 72.);
            next.paint(|f| f.font_size = size);
        }
        divider(ui);
        for (code, label, hint, flag) in [
            (Some(Key::B), "B", "Полужирный · Ctrl+B", 0),
            (Some(Key::I), "I", "Курсив · Ctrl+I", 1),
            (Some(Key::U), "U", "Подчёркивание · Ctrl+U", 2),
            (None, "S", "Зачёркивание", 3),
        ] {
            let active = selected
                && next.all_selected(|f| match flag {
                    0 => f.bold,
                    1 => f.italic,
                    2 => f.underline,
                    _ => f.strikethrough,
                });
            let (rect, r) = ui.allocate_exact_size(
                Vec2::splat(30.),
                if selected {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let col = if selected {
                widgets::selection(ui, &r, active, 1.)
            } else {
                theme::DISABLED_TEXT
            };
            let font = match flag {
                0 => widgets::strong(16.),
                1 => egui::FontId::new(16., egui::FontFamily::Name("NarrativeItalic".into())),
                _ => egui::FontId::proportional(15.),
            };
            let glyph = ui
                .painter()
                .text(rect.center(), Align2::CENTER_CENTER, label, font, col);
            if flag >= 2 {
                ui.painter().hline(
                    glyph.x_range(),
                    if flag == 2 {
                        glyph.bottom() - 1.
                    } else {
                        glyph.center().y
                    },
                    Stroke::new(1.0_f32, col),
                );
            }
            r.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    r.enabled() && selected,
                    active,
                    hint,
                )
            });
            if r.on_hover_text(if selected {
                hint
            } else {
                "Сначала выделите текст"
            })
            .clicked()
                || selected && shortcuts && code.is_some_and(|k| key(ui, Modifiers::CTRL, k))
            {
                next.paint(|f| match flag {
                    0 => f.bold = !active,
                    1 => f.italic = !active,
                    2 => f.underline = !active,
                    _ => f.strikethrough = !active,
                });
            }
        }
        let rgb = style.color.unwrap_or([TEXT.r(), TEXT.g(), TEXT.b()]);
        let title = format!("Цвет #{}", color::hex(rgb));
        let caption = if width < 420. { "Цвет" } else { &title };
        let (rect, r) = ui.allocate_exact_size(
            vec2(widgets::width(ui, caption, 12.) + 20., 30.),
            if selected {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let ink = if selected {
            widgets::plate(ui, &r, 6., false)
        } else {
            theme::DISABLED_TEXT
        };
        widgets::label(
            ui,
            rect.left_center() + vec2(9., 0.),
            Align2::LEFT_CENTER,
            caption,
            12.,
            ink,
        );
        ui.painter().rect(
            Rect::from_center_size(rect.right_center() - vec2(16., 0.), Vec2::splat(15.)),
            4.,
            Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
            Stroke::new(1.0_f32, EDGE),
            StrokeKind::Inside,
        );
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled() && selected, &title)
        });
        if r.on_hover_text(if selected {
            "Выбрать цвет выделенного текста"
        } else {
            "Сначала выделите текст"
        })
        .clicked()
        {
            s.color = Some(rgb);
        }
        if width >= 800. {
            divider(ui);
            paragraph(ui, &mut next);
            divider(ui);
            lists(ui, &mut next);
            spacing(ui, &mut next);
        }
        if width >= 990. && !selected {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Выделите текст для оформления")
                        .size(12.)
                        .color(MUTED),
                );
            });
        }
    });
    if !next.same_content(&s.draft) {
        s.rewrite_fields = true;
    }
    s.edit(next, group, now);
    valid
}
