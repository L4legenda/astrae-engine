use super::*;

pub(super) fn multiline(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    rows: usize,
    hint: &str,
) -> egui::Response {
    let field = ui.add(
        egui::TextEdit::multiline(text)
            .id(id)
            .font(FontId::proportional(16.))
            .desired_width(f32::INFINITY)
            .desired_rows(rows)
            .hint_text(RichText::new(hint).size(14.).color(MUTED))
            .frame(
                egui::Frame::new()
                    .fill(WELL)
                    .inner_margin(13)
                    .corner_radius(7.)
                    .stroke(Stroke::new(1., EDGE)),
            ),
    );
    focus::ring(ui, &field);
    field
}

fn title(ui: &mut Ui, ws: &Workspace, i: usize, short: bool) {
    let row = &ws.rows[i];
    let (kind, glyph) = kind(row.kind);
    let title = ws
        .context(i)
        .map(|c| c.title.as_ref())
        .filter(|s| !s.is_empty())
        .unwrap_or(kind);
    let (state, color) = status(ws.status(i));
    let head = ui
        .allocate_space(vec2(ui.available_width(), if short { 22. } else { 28. }))
        .1;
    icon::paint(ui, glyph, FOCUS, head.left_center() + vec2(9., 0.), 17.);
    let state_width = text::size(ui, state, 12.).x + 18.;
    let tag = head.with_min_x(head.right() - state_width);
    ui.painter()
        .rect_filled(tag, 6., color.gamma_multiply(0.12));
    ui.painter().text(
        tag.center(),
        Align2::CENTER_CENTER,
        state,
        FontId::proportional(12.),
        color,
    );
    let label = head
        .with_min_x(head.left() + 25.)
        .with_max_x(tag.left() - 6.);
    text::paint(ui, label, title, 15., TEXT, TextWrap::SingleLine);
    ui.interact(head, ui.scope_id().with("context"), Sense::hover())
        .on_hover_text(format!(
            "{title} · {}\n{}\n{}",
            row.label, row.path, row.key
        ));
}

fn source_actions(ui: &mut Ui, ws: &mut Workspace, i: usize, short: bool) {
    let row = &ws.rows[i];
    let head = ui
        .allocate_space(vec2(ui.available_width(), if short { 24. } else { 28. }))
        .1;
    let copy = head.with_min_x(head.right() - 28.);
    if action(
        ui,
        copy,
        "copy",
        Button::flat_icon(Icon::Copy, "Скопировать оригинал"),
    ) {
        ui.ctx().copy_text(row.original.clone());
    }
    let mut caption = head.with_max_x(copy.left() - 4.);
    if row.kind == Kind::Interface {
        let edit = caption.with_min_x(caption.right() - 28.);
        caption = caption.with_max_x(edit.left() - 3.);
        if action(
            ui,
            edit,
            "edit_ui",
            Button::flat_icon(Icon::Pencil, "Изменить исходную надпись интерфейса"),
        ) {
            ws.form = Some(Form::Interface {
                edit: true,
                key: row.label.clone(),
                original: row.original.clone(),
            });
            ws.error = None;
        }
    }
    let group = ws.context(i);
    let label = group
        .and_then(|g| {
            g.answers
                .iter()
                .position(|(r, _)| r.key == row.key)
                .map(|n| format!("Ответ {} из {}", n + 1, g.answers.len()))
        })
        .unwrap_or_else(|| row.label.clone());
    let source = format!("Оригинал · {}", ws.catalog.source.name);
    let width = (text::size(ui, &source, 12.).x + 2.).min(caption.width() * 0.52);
    let right = caption.with_min_x(caption.right() - width);
    text::paint(
        ui,
        caption.with_max_x(right.left() - 6.),
        &label,
        13.,
        FOCUS,
        TextWrap::SingleLine,
    );
    text::paint(ui, right, &source, 12., MUTED, TextWrap::SingleLine);
    ui.interact(caption, ui.scope_id().with("path"), Sense::hover())
        .on_hover_text(format!("{}\n{}\n{}", row.label, row.path, row.key));
}

// Compare complete words. Prefix and suffix lengths are UTF-8 byte boundaries
// even when the changed fragment contains line breaks or multibyte characters.
fn difference(text: &str, other: &str) -> std::ops::Range<usize> {
    let common = |(a, b): &(&str, &str)| a == b;
    let start: usize = text
        .split_inclusive(char::is_whitespace)
        .zip(other.split_inclusive(char::is_whitespace))
        .take_while(common)
        .map(|(part, _)| part.len())
        .sum();
    let suffix: usize = text[start..]
        .split_inclusive(char::is_whitespace)
        .rev()
        .zip(other[start..].split_inclusive(char::is_whitespace).rev())
        .take_while(common)
        .map(|(part, _)| part.len())
        .sum();
    start..text.len() - suffix
}

fn comparison(prefix: &str, text: &str, other: &str, now: bool) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let range = difference(text, other);
    let color = if now { OK } else { AMBER };
    let normal =
        egui::TextFormat::simple(FontId::proportional(15.), if now { TEXT } else { MUTED });
    job.append(
        prefix,
        0.,
        egui::TextFormat::simple(FontId::proportional(12.), color),
    );
    job.append(&text[..range.start], 0., normal.clone());
    job.append(
        &text[range.clone()],
        0.,
        egui::TextFormat {
            color,
            background: color.gamma_multiply(0.13),
            ..normal.clone()
        },
    );
    job.append(&text[range.end..], 0., normal);
    job
}

fn source(ui: &mut Ui, ws: &Workspace, i: usize, height: f32, short: bool) {
    let row = &ws.rows[i];
    egui::ScrollArea::vertical()
        .id_salt(("original", &row.key))
        .min_scrolled_height(18.)
        .max_height(height.max(20.))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            let label = if let Some(old) = ws.previous(i) {
                let before = ui.add(
                    egui::Label::new(comparison("Было    ", old, &row.original, false))
                        .wrap()
                        .selectable(true),
                );
                inspect::response(ui, "translations.previous", "label", &before);
                egui::Label::new(comparison("Стало   ", &row.original, old, true))
            } else {
                egui::Label::new(
                    RichText::new(&row.original)
                        .size(if short { 15. } else { 16. })
                        .color(TEXT),
                )
            };
            let original = ui.add(label.wrap().selectable(true));
            inspect::response(ui, "translations.original", "label", &original);
        });
}

fn input_actions(ui: &mut Ui, ws: &mut Workspace, i: usize, short: bool) {
    let row = &ws.rows[i];
    let head = ui
        .allocate_space(vec2(ui.available_width(), if short { 25. } else { 29. }))
        .1;
    let text = ws.text(row);
    let mut caption = format!("Перевод · {}", ws.language().unwrap().name);
    for field in astrae_assets::localization::placeholders(&row.original) {
        caption.push_str(&format!("  {{{field}}}"));
    }
    let mut left = head;
    if text.trim().is_empty() {
        let same = head.with_min_x(head.right() - 132.);
        left = left.with_max_x(same.left() - 5.);
        if action(
            ui,
            same,
            "same",
            Button::action("Как в оригинале").tooltip("Заполнить перевод исходным текстом"),
        ) {
            let confirm = ws.previous(i).is_some();
            ws.set_text(i, row.original.clone());
            if confirm {
                ws.confirm(i);
            }
            ws.focus = true;
        }
    } else if ws.previous(i).is_some()
        && !ws.correcting(row)
        && astrae_assets::localization::placeholders_match(&row.original, text)
    {
        let confirm = head.with_min_x(head.right() - 165.);
        left = left.with_max_x(confirm.left() - 5.);
        if action(
            ui,
            confirm,
            "review",
            Button::action("Подтвердить перевод")
                .tooltip("Прежний перевод подходит новому оригиналу"),
        ) {
            ws.confirm(i);
        }
    } else if ws.status(i) == Status::Ready {
        let n = ws.repetitions(i).count();
        if n > 0 {
            let name = format!("Заполнить совпадения · {n}");
            let repeat = head.with_min_x(head.right() - (text::size(ui, &name, 13.).x + 18.));
            left = left.with_max_x(repeat.left() - 5.);
            if action(
                ui,
                repeat,
                "repeat",
                Button::action(&name)
                    .tooltip("Только пустые строки этого раздела с точно таким же оригиналом"),
            ) {
                ws.fill_repetitions(i);
            }
        }
    }
    text::paint(ui, left, &caption, 13., MUTED, TextWrap::SingleLine);
    ui.interact(left, ui.scope_id().with("language"), Sense::hover())
        .on_hover_text(caption);
}

fn input(ui: &mut Ui, ws: &mut Workspace, i: usize, short: bool, height: f32) {
    let row = &ws.rows[i];
    let id = ui.scope_id().with((&row.key, &ws.language().unwrap().code));
    let mut text = ws.text(row).to_owned();
    let height = height.max(40.);
    let rect = Rect::from_min_size(
        ui.available_rect_before_wrap().min,
        vec2(ui.available_width(), height),
    );
    ui.painter().rect_filled(rect, 7., WELL);
    let field = egui::ScrollArea::vertical()
        .id_salt(id.with("scroll"))
        .min_scrolled_height(36.)
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let field = ui.add(
                egui::TextEdit::multiline(&mut text)
                    .id(id.with("field"))
                    .font(FontId::proportional(16.))
                    .desired_width(f32::INFINITY)
                    .desired_rows(1)
                    .min_size(vec2(0., height - 1.))
                    .hint_text(RichText::new("Введите перевод…").size(14.).color(MUTED))
                    .frame(egui::Frame::new().inner_margin(if short { 9 } else { 13 })),
            );
            inspect::response(ui, "translations.text", "input", &field);
            if std::mem::take(&mut ws.focus) {
                field.request_focus();
            }
            if field.has_focus() {
                ws.compact_detail = true;
            }
            if field.changed() {
                ws.set_text(i, text);
                ui.ctx().request_repaint();
            }
            field
        })
        .inner;
    let color = if field.has_focus() {
        crate::theme::GOLD
    } else {
        EDGE
    };
    ui.painter()
        .rect_stroke(rect, 7., Stroke::new(1., color), egui::StrokeKind::Inside);
}

pub(super) fn show(parent: &mut Ui, area: Rect, ws: &mut Workspace, compact: bool) {
    let short = area.height() < 450.;
    let pad = if short || compact { 10. } else { 18. };
    let mut region = region::top_down(
        parent,
        "translation-details",
        area.shrink2(vec2(pad, pad * 0.8)),
    );
    let ui = &mut region;
    ui.spacing_mut().scroll.dormant_handle_opacity = 0.55;
    ui.spacing_mut().scroll.floating_width = 4.;
    let Some(i) = ws.selected else {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.3).max(0.));
            let title = if ws.rows.is_empty() {
                "В проекте пока нет строк"
            } else if !ws.has_matches() {
                "Нет совпадений"
            } else if ws.filter == Filter::Missing {
                "Нет пропусков в этой выборке"
            } else if ws.filter == Filter::Review {
                "Проверка завершена"
            } else {
                "Выберите строку для перевода"
            };
            ui.add(egui::Label::new(RichText::new(title).size(17.).color(TEXT)).wrap());
            if compact && ui.add(Button::action("К списку строк")).clicked() {
                ws.compact_detail = false;
            }
        });
        return;
    };
    let gap = if short { 3. } else { 8. };
    ui.spacing_mut().item_spacing.y = gap;
    let height = ui.available_height().max(300.);
    egui::ScrollArea::vertical()
        .id_salt(("detail", &ws.rows[i].key))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(height);
            let bottom = ui.cursor().top() + height;
            title(ui, ws, i, short);
            let field_h = if short { 42. } else { 92. };
            let tools_h = if short { 25. } else { 29. };
            let reserve = field_h
                + tools_h * 2.
                + 4. * gap
                + if ws.previous(i).is_some() { 44. } else { 21. };
            let preview_h = (bottom - ui.cursor().top() - reserve).min(height * 0.52);
            if ws.language().is_some() || ws.context(i).is_some() {
                preview::show(ui, ws, i, preview_h, short);
            }
            source_actions(ui, ws, i, short);
            source(
                ui,
                ws,
                i,
                bottom - ui.cursor().top() - field_h - tools_h - 2. * gap,
                short,
            );
            if ws.language().is_none() {
                controls::hint(
                    ui,
                    "Чтобы начать перевод, добавьте язык в поле «Перевожу на».",
                );
                return;
            }
            input_actions(ui, ws, i, short);
            input(ui, ws, i, short, bottom - ui.cursor().top());
        });
}
