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
    kind: NodeKind,
    speaker: &str,
) -> bool {
    let width = ui.available_width();
    let compact = width < 720.;
    let expand =
        ui.ctx().content_rect().width() >= 660. && ui.ctx().content_rect().height() >= 480.;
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
        let heading = format!(
            "{} #{}",
            if kind == NodeKind::End {
                "Завершение"
            } else {
                "Реплика"
            },
            s.node
        );
        let ink = if kind == NodeKind::End { BLUE } else { FOCUS };
        let font = widgets::strong(if compact { 15. } else { 17. });
        let title_width = ui
            .painter()
            .layout_no_wrap(heading.clone(), font.clone(), TEXT)
            .size()
            .x;
        let (label, _) = ui.allocate_exact_size(vec2(title_width + 36., 32.), Sense::hover());
        crate::components::icon::paint(
            ui,
            graph::symbol(kind),
            ink,
            label.left_center() + vec2(10., 0.),
            18.,
        );
        widgets::clipped_font(
            ui,
            label.with_min_x(label.left() + 27.),
            &heading,
            font,
            TEXT,
        );
        if s.dirty() {
            ui.painter()
                .circle_filled(label.right_center() - vec2(2., 0.), 2.5, FOCUS);
        }
        if !speaker.is_empty() && width >= 800. {
            let w = (width - 736.)
                .clamp(54., 176.)
                .min(widgets::width(ui, speaker, 13.));
            let (name, r) = ui.allocate_exact_size(vec2(w, 30.), Sense::hover());
            widgets::clipped(ui, name, speaker, 13., MUTED);
            r.on_hover_text(speaker);
        }
        if !s.preview {
            divider(ui);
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
                clipboard_tools(ui, s, now, true, false);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, Icon::Close, "Закрыть · Esc").clicked() {
                closed = true;
            }
            if expand {
                let (symbol, hint) = if s.expanded {
                    (Icon::Minimize, "Обычный размер")
                } else {
                    (Icon::Maximize, "Развернуть редактор")
                };
                if widgets::icon_button(ui, symbol, hint).clicked() {
                    s.expanded = !s.expanded;
                    s.rewrite_fields = true;
                }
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
                            ui.horizontal_wrapped(|ui| clipboard_tools(ui, s, now, compact, true));
                            widgets::divider(ui);
                            let mut next = s.draft.clone();
                            if width < 820. {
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
    let button = tool(
        ui,
        &format!("Интервал {}", value.to_string().replace('.', ",")),
        false,
        true,
    )
    .on_hover_text("Межстрочный интервал");
    menu::popup(&button).show(|ui| {
        for n in [1.0_f32, 1.2, 1.5, 1.75, 2., 2.5, 3.] {
            if ui
                .selectable_value(value, n, n.to_string().replace('.', ","))
                .clicked()
            {
                ui.close();
            }
        }
    });
}

pub(super) fn formatting(ui: &mut Ui, s: &mut Session, now: f64, shortcuts: bool) -> bool {
    let width = ui.available_width();
    let mut next = s.draft.clone();
    let selected = !next.selection.is_empty();
    let style = s.current_style();
    let mut group = None;
    let mut valid = true;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(3., 0.);
        let id = ui.id().with("size");
        let focused = ui.memory(|m| m.has_focus(id));
        let accept = focused && key(ui, Modifiers::NONE, Key::Enter);
        if !focused {
            s.size_text = if selected && !next.all_selected(|f| f.font_size == style.font_size) {
                "—".into()
            } else {
                style.font_size.to_string()
            };
        }
        let (_, rect) = ui.allocate_space(vec2(52., 30.));
        let edit = widgets::field(ui, id, rect, &mut s.size_text, "", 1., false);
        let edit = crate::components::number::draft(
            ui,
            rect,
            edit,
            &mut s.size_text,
            crate::components::number::DraftNumber::Decimal {
                range: 8.0..=72.,
                mixed: Some(style.font_size),
            },
        );
        if s.size_text != "—" {
            if let Ok(size @ 8.0..=72.0) = s.size_text.trim().replace(',', ".").parse::<f32>() {
                if edit.changed() {
                    s.style(&mut next, |f| f.font_size = size);
                    group = Some(Input::Size);
                }
            } else {
                valid = false;
            }
        }
        if (accept && valid) || (!focused && edit.drag_stopped()) {
            edit.surrender_focus();
            s.rewrite_fields = true;
        }
        divider(ui);
        for (code, label, hint, flag) in [
            (Some(Key::B), "B", "Полужирный · Ctrl+B", 0),
            (Some(Key::I), "I", "Курсив · Ctrl+I", 1),
            (Some(Key::U), "U", "Подчёркивание · Ctrl+U", 2),
            (None, "S", "Зачёркивание", 3),
        ] {
            let enabled = |f: &TextFormat| match flag {
                0 => f.bold,
                1 => f.italic,
                2 => f.underline,
                _ => f.strikethrough,
            };
            let active = if selected {
                next.all_selected(enabled)
            } else {
                enabled(&style)
            };
            let (rect, r) = ui.allocate_exact_size(Vec2::splat(30.), Sense::click());
            let col = widgets::selection(ui, &r, active, 1.);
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
                    r.enabled(),
                    active,
                    hint,
                )
            });
            if r.on_hover_text(hint).clicked()
                || shortcuts && code.is_some_and(|k| key(ui, Modifiers::CTRL, k))
            {
                s.style(&mut next, |f| match flag {
                    0 => f.bold = !active,
                    1 => f.italic = !active,
                    2 => f.underline = !active,
                    _ => f.strikethrough = !active,
                });
            }
        }
        let rgb = style.color.unwrap_or([TEXT.r(), TEXT.g(), TEXT.b()]);
        let title = format!("Цвет #{}", color::hex(rgb));
        divider(ui);
        let (rect, r) = ui.allocate_exact_size(vec2(86., 30.), Sense::click());
        let ink = widgets::selection(ui, &r, s.color.is_some(), 1.);
        widgets::label(
            ui,
            rect.left_center() + vec2(30., 0.),
            Align2::LEFT_CENTER,
            "Цвет",
            13.,
            ink,
        );
        ui.painter().rect(
            Rect::from_center_size(rect.left_center() + vec2(15., 0.), Vec2::splat(15.)),
            4.,
            Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
            Stroke::new(1.0_f32, widgets::accent(TEXT, 0.26)),
            StrokeKind::Inside,
        );
        crate::components::icon::paint(
            ui,
            Icon::Down,
            ink,
            rect.right_center() - vec2(12., 0.),
            14.,
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), &title));
        let hint = if selected {
            "Цвет выделенного текста"
        } else {
            "Цвет вводимого текста"
        };
        if r.on_hover_text(format!("{hint} · #{}", color::hex(rgb)))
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
    });
    if !next.same_content(&s.draft) {
        s.rewrite_fields = true;
    }
    s.edit(next, group, now);
    valid
}
