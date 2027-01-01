//! Text preview of the translation draft. No player, locale file or scene state.
use super::*;
use crate::editor::translations::DialogueContext;
use astrae_assets::localization::Source;
use egui::text::LayoutJob;
use std::path::Path;

fn tabs(ui: &mut Ui, ws: &mut Workspace, short: bool) {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), if short { 26. } else { 32. }));
    ui.painter().rect_filled(r, 6., WELL);
    for (preview, label, key, rect) in [
        (false, "Оригинал", "source", r.with_max_x(r.center().x)),
        (true, "Предпросмотр", "preview", r.with_min_x(r.center().x)),
    ] {
        let r = rect.shrink(2.);
        let response = ui.interact(r, ui.scope_id().with(key), Sense::click());
        let active = ws.preview == preview;
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, response.enabled(), active, label)
        });
        inspect::response(
            ui,
            format_args!("translations.view.{key}"),
            "button",
            &response,
        );
        if active || response.hovered() {
            ui.painter()
                .rect_filled(r, 4., if active { HOVER } else { CHROME });
        }
        focus::ring(ui, &response);
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.),
            if active { TEXT } else { MUTED },
        );
        if response.clicked() {
            ws.preview = preview;
        }
    }
}

fn append(job: &mut LayoutJob, text: &str, size: f32, color: Color32) {
    job.append(
        text,
        0.,
        egui::TextFormat::simple(FontId::proportional(size), color),
    );
}

fn message(
    ui: &mut Ui,
    ws: &Workspace,
    row: &Source,
    selected: bool,
    conditional: bool,
    size: f32,
) {
    let (value, fallback) = if ws.preview && ws.language().is_some() {
        match ws.translated(row) {
            Ok(text) => (text, None),
            Err(status) => (row.original.as_str(), Some(status)),
        }
    } else {
        (row.original.as_str(), None)
    };
    let mut job = if row.kind == Kind::Dialogue && ws.selected.and_then(|i| ws.context(i)).is_some()
    {
        let base = astrae_dialogue::TextFormat {
            font_size: size,
            ..Default::default()
        };
        crate::ui::narrative::formatted(value, &base, &[], 1., usize::MAX)
    } else {
        let mut job = LayoutJob::default();
        let color = if row.kind == Kind::Character || selected && row.kind == Kind::Answer {
            FOCUS
        } else {
            TEXT
        };
        append(&mut job, value, size, color);
        job
    };
    if conditional {
        append(&mut job, "   По условию", 12., AMBER);
    }
    let reason = match fallback {
        Some(Status::Missing) => Some("нет перевода"),
        Some(Status::Review) => Some("нужна проверка"),
        Some(Status::Invalid) => Some("ошибка в переменных"),
        _ => None,
    };
    if let Some(reason) = reason {
        let note = if selected {
            format!("   Оригинал · {reason}")
        } else {
            "   Оригинал".to_owned()
        };
        append(&mut job, &note, 12., MUTED);
    }
    let label = ui.add(egui::Label::new(job).wrap().selectable(true));
    if selected {
        inspect::response(ui, "translations.preview.current", "label", &label);
    }
    if let Some(reason) = reason {
        label.on_hover_text(format!("В игре будет исходный текст, причина — {reason}."));
    }
}

fn prompt(ui: &mut Ui, ws: &Workspace, row: &Source, group: &DialogueContext, size: f32) {
    if let Some(speaker) = ws.speaker(group) {
        message(ui, ws, speaker, row.key == speaker.key, false, 13.);
    } else if let Some(name) = group
        .speaker_path
        .as_deref()
        .and_then(|path| Path::new(path).file_stem()?.to_str())
    {
        ui.add(egui::Label::new(RichText::new(name).color(FOCUS).size(13.)).wrap());
    }
    if let Some(line) = &group.line {
        message(ui, ws, line, row.key == line.key, false, size);
    }
}

fn answers(ui: &mut Ui, ws: &Workspace, row: &Source, group: &DialogueContext, short: bool) {
    let size = if short { 13. } else { 14. };
    let top = ui.cursor().top();
    for (index, (answer, conditional)) in group.answers.iter().enumerate() {
        let selected = answer.key == row.key;
        let r = egui::Frame::new()
            .corner_radius(5.)
            .fill(if selected {
                ACTIVE
            } else {
                Color32::TRANSPARENT
            })
            .inner_margin(egui::Margin::symmetric(8, if short { 2 } else { 5 }))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    let n = ui.allocate_space(vec2(16., size + 2.)).1;
                    ui.painter().text(
                        n.center(),
                        Align2::CENTER_CENTER,
                        index + 1,
                        FontId::proportional(13.),
                        if selected { FOCUS } else { MUTED },
                    );
                    message(ui, ws, answer, selected, *conditional, size);
                });
            })
            .response
            .rect;
        if selected {
            ui.painter()
                .rect_filled(r.with_max_x(r.left() + 3.), 2., FOCUS);
            // Reveal on navigation or a new wrap, then leave manual scrolling alone.
            let memory = Id::unique("translation-active-answer");
            let layout = ui.scope_id().with((
                &answer.key,
                ws.preview,
                ws.target,
                (r.top() - top).round() as i32,
                r.height().round() as i32,
                ui.clip_rect().height().round() as i32,
            ));
            if ui.data_mut(|d| {
                let changed = d.get_temp::<Id>(memory) != Some(layout);
                d.insert_temp(memory, layout);
                changed
            }) {
                ui.scroll_to_rect(r, None);
            }
        }
        inspect::target(
            ui,
            format_args!("translations.preview.answer.{index}"),
            "label",
            r,
        );
    }
}

pub(super) fn show(ui: &mut Ui, ws: &mut Workspace, i: usize, height: f32, short: bool) {
    let margin = if short { 5 } else { 12 };
    egui::Frame::new()
        .fill(CHROME)
        .inner_margin(margin)
        .corner_radius(8.)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = if short { 4. } else { 8. };
            let top = ui.cursor().top();
            if ws.language().is_some() {
                tabs(ui, ws, short);
            }
            let row = &ws.rows[i];
            let group = ws.context(i);
            let choices = group.filter(|g| !g.answers.is_empty());
            let size = if short { 14. } else { 16. };
            let bottom = top + height - 2. * margin as f32;
            let h = bottom - ui.cursor().top();
            let reserved = choices.map_or(0., |g| {
                let row_h = if short { 20. } else { 30. };
                (g.answers.len() as f32 * row_h + 8.).min(h * 0.55)
            });
            ui.spacing_mut().item_spacing.y = if short { 1. } else { 3. };
            egui::ScrollArea::vertical()
                .id_salt(("preview", &ws.rows[i].key, ws.target))
                .auto_shrink([false, true])
                .min_scrolled_height(16.)
                .max_height((h - reserved).max(16.))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some(group) = group {
                        prompt(ui, ws, row, group, size);
                    } else {
                        message(ui, ws, row, true, false, size);
                    }
                });
            if let Some(group) = choices {
                let (_, rule) =
                    ui.allocate_space(vec2(ui.available_width(), if short { 4. } else { 9. }));
                ui.painter()
                    .hline(rule.x_range(), rule.center().y, Stroke::new(1., EDGE));
                egui::ScrollArea::vertical()
                    .id_salt(("answers", &row.key, ws.target))
                    .auto_shrink([false, true])
                    .animated(false)
                    .min_scrolled_height(18.)
                    .max_height((bottom - ui.cursor().top()).max(18.))
                    .show(ui, |ui| answers(ui, ws, row, group, short));
            }
        });
}
