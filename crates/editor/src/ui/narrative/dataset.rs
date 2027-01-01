//! Generic record editor. A dataset remains useful without images or a specific game.
use super::*;
use crate::{
    components::icon,
    editor::narrative::dataset::{Edit, Mode, Picture, State},
};
use astrae_assets::dataset::{Dataset, Field, Kind as FieldKind, Record};
use egui::{Align2, Sense, StrokeKind, Vec2, vec2};
use serde_json::{Value, json};

mod fields;
mod record;
pub(super) use fields::field_dialog;

fn group(ui: &mut Ui, rect: Rect, id: &str) -> Ui {
    let mut body = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    body.set_clip_rect(rect.intersect(ui.clip_rect()));
    body.spacing_mut().item_spacing = vec2(6., 8.);
    body
}

fn title(row: &Record, fields: &[Field]) -> String {
    fields
        .iter()
        .filter(|f| f.kind == FieldKind::Text)
        .find_map(|f| row.text(&f.key).filter(|s| !s.trim().is_empty()))
        .unwrap_or(&row.id)
        .to_owned()
}

fn picture_field(fields: &[Field]) -> Option<usize> {
    fields
        .iter()
        .position(|field| field.kind == FieldKind::Image)
}

fn tool(ui: &mut Ui, enabled: bool, icon: Icon, hint: &str) -> bool {
    ui.add_enabled_ui(enabled, |ui| widgets::icon_button(ui, icon, hint))
        .inner
        .on_disabled_hover_text(hint)
        .clicked()
}

fn list(
    ui: &mut Ui,
    data: &Dataset,
    state: &mut State,
    selected: &mut usize,
    change: &mut Option<Edit>,
    assets: &mut Assets,
) {
    let count = data.records.len();
    ui.horizontal(|ui| {
        ui.set_min_height(34.);
        widgets::heading(ui, "Записи");
        ui.colored_label(MUTED, count.to_string());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, Icon::Plus, "Добавить запись").clicked() {
                *change = Some(Edit::Add);
            }
        });
    });
    let key = ui.scope_id().with("search");
    let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
    let search = widgets::search(ui, key, rect, &mut state.query, "Найти запись");
    if ui.is_enabled()
        && ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
                || i.consume_key(egui::Modifiers::CTRL, egui::Key::F)
        })
    {
        search.request_focus();
    }
    let needle = widgets::normalized(state.query.trim());
    let hits: Vec<usize> = data
        .records
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            needle.is_empty() || {
                let mut haystack = widgets::normalized(&row.id);
                for value in row.values.values().filter_map(Value::as_str) {
                    haystack.push(' ');
                    haystack.push_str(&widgets::normalized(value));
                }
                needle
                    .split_whitespace()
                    .all(|word| haystack.contains(word))
            }
        })
        .map(|(i, _)| i)
        .collect();
    if hits.is_empty() {
        ui.add_space(8.);
        ui.colored_label(
            MUTED,
            if count == 0 {
                "Пока нет записей"
            } else {
                "Записей не найдено"
            },
        );
        return;
    }
    if search.changed() && !hits.contains(selected) {
        *selected = hits[0];
        state.reveal = true;
    }
    if ui.is_enabled()
        && (search.has_focus() || !ui.ctx().text_edit_focused())
        && !egui::Popup::is_any_open(ui.ctx())
    {
        let step = ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                1
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                -1
            } else {
                0
            }
        });
        if step != 0 {
            let ix = hits
                .iter()
                .position(|&i| i == *selected)
                .unwrap_or_default();
            *selected = hits[ix.saturating_add_signed(step).min(hits.len() - 1)];
            state.reveal = true;
        }
    }
    let picture = picture_field(&data.fields).map(|i| &data.fields[i].key);
    ui.spacing_mut().item_spacing.y = 4.;
    egui::ScrollArea::vertical()
        .id_salt("records")
        .auto_shrink([false, false])
        .show_rows(ui, 66., hits.len(), |ui, range| {
            if std::mem::take(&mut state.reveal)
                && let Some(i) = hits.iter().position(|n| n == selected)
            {
                widgets::reveal_row(ui, range.start, i, 66.);
            }
            for i in range {
                let index = hits[i];
                let row = &data.records[index];
                let name = title(row, &data.fields);
                let (r, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 66.), Sense::click());
                let active = *selected == index;
                let ink = widgets::selection(ui, &response, active, 1.);
                if active {
                    ui.painter().rect_filled(
                        Rect::from_center_size(r.left_center() + vec2(2., 0.), vec2(3., 36.)),
                        1.,
                        FOCUS,
                    );
                }
                let icon_rect =
                    Rect::from_center_size(r.left_center() + vec2(33., 0.), Vec2::splat(46.));
                let path = picture
                    .and_then(|key| row.text(key))
                    .filter(|s| !s.is_empty());
                if let Some(path) = path {
                    if let Some(tex) = assets.images.image(
                        ui.ctx(),
                        assets.root,
                        Path::new(path),
                        Kind::Image,
                        None,
                    ) {
                        let size = tex.resolution_vec2();
                        if size.y > 1.15 * size.x {
                            ui.painter().rect_filled(
                                icon_rect,
                                6.,
                                Color32::from_rgb(225, 218, 201),
                            );
                            record::fit(ui, icon_rect.shrink(2.), tex);
                        } else {
                            record::fit(ui, icon_rect, tex);
                        }
                    } else {
                        icon::paint(ui, Icon::Picture, MUTED, icon_rect.center(), 20.);
                    }
                } else {
                    ui.painter().rect_filled(icon_rect, 6., WELL);
                    widgets::label(
                        ui,
                        icon_rect.center(),
                        Align2::CENTER_CENTER,
                        format!("{:02}", index + 1),
                        15.,
                        ink,
                    );
                }
                let line = r
                    .with_min_x(icon_rect.right() + 10.)
                    .with_max_x(r.right() - 8.)
                    .shrink2(vec2(0., 11.));
                widgets::clipped_font(
                    ui,
                    if name == row.id {
                        line
                    } else {
                        line.with_max_y(line.center().y)
                    },
                    &name,
                    widgets::strong(14.),
                    if active { FOCUS } else { TEXT },
                );
                if name != row.id {
                    widgets::clipped(ui, line.with_min_y(line.center().y), &row.id, 12., MUTED);
                }
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        response.enabled(),
                        active,
                        &name,
                    )
                });
                if response.on_hover_text(&name).clicked() {
                    *selected = index;
                    if state.mode == Mode::Fields {
                        state.mode = Mode::Record;
                    }
                }
            }
        });
}

fn tools(ui: &mut Ui, mode: &mut Mode, current: usize, count: usize, change: &mut Option<Edit>) {
    ui.spacing_mut().item_spacing.x = 3.;
    ui.horizontal_wrapped(|ui| {
        for (s, label) in [
            (Mode::Record, "Запись"),
            (Mode::Preview, "Просмотр"),
            (Mode::Fields, "Поля"),
        ] {
            if widgets::toggle(ui, label, *mode == s).clicked() {
                *mode = s;
            }
        }
        if *mode == Mode::Fields || count == 0 {
            return;
        }
        let remaining = ui.available_rect_before_wrap().width();
        ui.add_space((remaining - 134.).max(0.));
        if tool(ui, current > 0, Icon::Up, "Переместить запись выше") {
            *change = Some(Edit::Move(current - 1));
        }
        if tool(
            ui,
            current + 1 < count,
            Icon::Down,
            "Переместить запись ниже",
        ) {
            *change = Some(Edit::Move(current + 1));
        }
        if tool(ui, true, Icon::Copy, "Дублировать запись") {
            *change = Some(Edit::Duplicate);
        }
        if tool(ui, true, Icon::Trash, "Удалить запись · можно отменить")
        {
            *change = Some(Edit::Remove);
        }
    });
    ui.spacing_mut().item_spacing.x = 8.;
    widgets::divider(ui);
}

fn empty(ui: &mut Ui, data: &Dataset, change: &mut Option<Edit>) {
    ui.add_space((ui.available_height() * 0.25).min(140.));
    ui.vertical_centered(|ui| {
        let rect = ui.allocate_space(Vec2::splat(64.)).1;
        icon::paint(ui, Icon::Dataset, FOCUS, rect.center(), 60.);
        widgets::heading(ui, "Первая запись");
        ui.add_space(8.);
        if widgets::command(ui, Icon::Plus, "Добавить запись", "Добавить запись", true).clicked()
        {
            *change = Some(Edit::Add);
        }
        if data.fields == Dataset::new(String::new()).fields
            && widgets::action(ui, "Шаблон «Способности»", false)
                .on_hover_text("Иконка, описание, урон, расход энергии и перезарядка")
                .clicked()
        {
            *change = Some(Edit::Abilities);
        }
    });
}

pub(super) fn show(ui: &mut Ui, tab: &mut StoryTab, assets: &mut Assets) {
    tab.prepare_dataset_preview(assets.root);
    let Content::Dataset(data) = &tab.content else {
        return;
    };
    // A presentation copy must never be written back into the document, even
    // on the frame when the user switches from preview to the record editor.
    let preview = tab.data.preview.take();
    let display = preview.as_ref().map_or(data, |(_, copy)| copy);
    let mut selected = (tab.selected as usize).min(data.records.len().saturating_sub(1));
    let mut change = None;
    let mut pending = None;
    let rect = ui.max_rect();
    let pad: f32 = if rect.width() < 880. { 10. } else { 20. };
    let split = rect.left()
        + (rect.width() * 0.247)
            .clamp(178., 344.)
            .min(rect.width() * 0.42);
    let left = rect.with_max_x(split);
    ui.painter().rect_filled(left, 0., PANEL);
    ui.painter()
        .vline(split, rect.y_range(), Stroke::new(1., EDGE));
    let mut sidebar = group(ui, left.shrink(pad.min(15.)), "index");
    list(
        &mut sidebar,
        display,
        &mut tab.data,
        &mut selected,
        &mut change,
        assets,
    );
    tab.selected = selected as u32;
    let mut detail = group(ui, rect.with_min_x(split).shrink(pad), "detail");
    tools(
        &mut detail,
        &mut tab.data.mode,
        selected,
        data.records.len(),
        &mut change,
    );
    let data = if tab.data.mode == Mode::Preview {
        display
    } else {
        data
    };
    egui::ScrollArea::vertical()
        .id_salt(("body", tab.data.mode as u8, selected))
        .auto_shrink([false, false])
        .show(&mut detail, |ui| {
            ui.add_space(pad * 0.5);
            if tab.data.mode == Mode::Fields {
                fields::show(
                    ui,
                    data,
                    &mut tab.popup,
                    &mut change,
                    tab.data.reveal_field.take(),
                );
            } else if let Some(row) = data.records.get(selected) {
                let mut draft = row.clone();
                ui.push_id((selected, tab.data.mode as u8), |ui| {
                    record::show(
                        ui,
                        &data.fields,
                        &mut draft,
                        &mut tab.data,
                        assets,
                        &mut tab.popup,
                    );
                });
                if row != &draft && tab.data.mode != Mode::Preview {
                    pending = Some(draft);
                }
            } else {
                empty(ui, data, &mut change);
            }
        });
    tab.data.preview = preview;
    if let Some(draft) = pending {
        tab.edit(ui.ctx());
        if let Content::Dataset(data) = &mut tab.content {
            data.records[selected] = draft;
        }
    }
    if let Some(change) = change {
        tab.data_edit(change);
    }
}
