//! Shared popup for the scene inspector and the model viewer toolbar.
use super::inspector::controls;
use crate::{
    components::{button::Button, menu},
    editor::{
        Editor,
        environment::{Source, choices},
    },
    mcp::inspect,
    theme::{Icon, MUTED},
};
use egui::{Response, Ui, vec2};
use std::sync::Arc;

pub(crate) fn scene_picker(ui: &mut Ui, editor: &mut Editor) {
    let response = controls::dropdown(
        ui,
        "Окружения проекта",
        editor.environment_label(),
        Some(Icon::Fog),
    );
    picker(ui, editor, response, false);
    let save = controls::action(ui, "Сохранить окружение", Icon::Save)
        .on_hover_text("Обновить окружение этой сцены в папке environments. Оно также обновляется при сохранении сцены.");
    inspect::response(ui, "environment.save", "button", &save);
    if save.clicked() {
        let result = editor.save_environment();
        editor.report(result);
    }
}

pub(crate) fn model_picker(ui: &mut Ui, editor: &mut Editor) {
    let width = (ui.available_width() - 42.).clamp(130., 216.);
    let response = ui
        .allocate_ui_with_layout(
            vec2(width, 27.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                controls::dropdown(
                    ui,
                    "Окружение модели",
                    editor.environment_label(),
                    Some(Icon::Fog),
                )
            },
        )
        .inner;
    picker(ui, editor, response, true);
    let compare = ui.add_enabled(
        editor.environments.previous.is_some(),
        Button::icon_only(Icon::Refresh, "Сравнить два последних окружения"),
    );
    inspect::response(ui, "environment.compare", "button", &compare);
    if compare.clicked()
        && let Some(previous) = editor.environments.previous.clone()
    {
        let result = editor.choose_environment(previous);
        editor.report(result);
    }
}

fn picker(ui: &Ui, editor: &mut Editor, response: Response, model: bool) {
    inspect::response(ui, "environment.picker", "button", &response);
    let response = response.on_hover_text(if model {
        "Выбрать окружение модели"
    } else {
        "Окружения проекта"
    });
    let key = response.id.with("environment-options");
    if response.clicked() {
        let list = choices(&editor.root).unwrap_or_else(|error| {
            editor.status = format!("Не удалось прочитать окружения · {error:#}");
            vec![]
        });
        ui.data_mut(|d| d.insert_temp(key, Arc::new(list)));
    }
    menu::popup(&response).show(|ui| {
        ui.set_width(252.);
        ui.spacing_mut().item_spacing.y = 2.;
        let active = editor.environment_source();
        let mut choice = None;
        let mut option = |ui: &mut Ui, source: Source, name: &str, icon| {
            let glyph = if active == source { Icon::Check } else { icon };
            let row = ui.add(Button::menu(glyph, name, ""));
            if let Source::Preset(path) = &source {
                row.clone()
                    .on_hover_text(format!("{name}\n{}", path.display()));
            }
            if row.clicked() {
                choice = Some(source);
            }
        };
        option(
            ui,
            Source::Preview,
            if model {
                "Настройки просмотра"
            } else {
                "Своё окружение"
            },
            Icon::Sliders,
        );
        if model && let Some(index) = editor.placement_scene() {
            option(
                ui,
                Source::Scene,
                &format!("Сцена · {}", editor.tabs[index].document.name),
                Icon::Layer,
            );
        }
        menu::header(ui, "ОКРУЖЕНИЯ ПРОЕКТА");
        let list = ui
            .data(|d| d.get_temp::<Arc<Vec<(std::path::PathBuf, String)>>>(key))
            .unwrap_or_default();
        if list.is_empty() {
            ui.label(
                egui::RichText::new("Сохраните окружение в инспекторе сцены.")
                    .color(MUTED)
                    .size(12.),
            );
        } else {
            egui::ScrollArea::vertical().max_height(230.).show_rows(
                ui,
                34.,
                list.len(),
                |ui, range| {
                    for (path, name) in &list[range] {
                        option(ui, Source::Preset(path.clone()), name, Icon::Fog);
                    }
                },
            );
        }
        if let Some(source) = choice {
            let result = editor.choose_environment(source);
            editor.report(result);
        }
    });
}
