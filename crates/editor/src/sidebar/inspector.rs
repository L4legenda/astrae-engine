use astrae_assets::authoring::{Document, Node};
use astrae_assets::lighting::LightKind;
use egui::{Frame, Rect, RichText, Sense, Stroke, Ui, vec2};
use glam::Vec3;

use crate::{
    components::{
        color::edit_color,
        fields::{NumberField, Vector3Field},
        icon,
        text::{self, TextWrap},
    },
    editor::Tab,
    files::Entry,
    selection::Target,
    theme::{AMBER, EDGE, Icon, MUTED, PANEL, TEXT},
};

use super::outliner::{button_info, row_surface};

#[cfg(test)]
#[path = "../../../../ai-tests/editor/inspector.rs"]
mod tests;

pub(super) const LIGHT_KINDS: [LightKind; 4] = [
    LightKind::Point,
    LightKind::Spot,
    LightKind::Directional,
    LightKind::Rect,
];

pub(super) fn inspector_identity(tab: Option<&Tab>) -> (Icon, String, String, bool) {
    let Some(tab) = tab else {
        return (
            Icon::Cursor,
            "Сцена не открыта".into(),
            "Откройте файл сцены внизу".into(),
            false,
        );
    };
    if tab.is_model {
        return (
            Icon::Box,
            tab.document.name.clone(),
            "Просмотр 3D-модели".into(),
            false,
        );
    }
    if let Some(node) = tab
        .document
        .nodes
        .iter()
        .find(|node| tab.selected_node() == Some(node.id))
    {
        let (icon, kind) = if node.camera.is_some() {
            (Icon::Camera, "Камера сцены")
        } else if let Some(light) = node.light {
            (Icon::Lightbulb, light_label(light.kind))
        } else if node.mesh.is_some() {
            (Icon::Box, "3D-модель")
        } else {
            (Icon::Folder, "Узел сцены")
        };
        return (icon, node.name.clone(), kind.into(), true);
    }
    match tab.selection.active() {
        Some(Target::Camera) => (
            Icon::Camera,
            "Главная камера".into(),
            "Камера сцены".into(),
            true,
        ),
        Some(Target::Environment) => (
            Icon::Globe,
            "Окружение".into(),
            "Свет и экспозиция".into(),
            true,
        ),
        _ => (
            Icon::Cursor,
            "Выберите объект или камеру".into(),
            "В 3D-виде или в дереве сцены".into(),
            false,
        ),
    }
}

pub(super) fn edit_properties(ui: &mut Ui, tab: &mut Tab, query: &str, entries: &[Entry]) {
    if tab.selection.active().is_none() {
        return;
    }
    let mut found = false;
    if let Some(index) = tab
        .document
        .nodes
        .iter()
        .position(|node| tab.selected_node() == Some(node.id))
    {
        let mut node = tab.document.nodes[index].clone();
        found = node_properties(ui, &tab.document, &mut node, query);
        if node != tab.document.nodes[index] {
            let before = tab.document.clone();
            let parent_changed = node.parent != before.nodes[index].parent;
            tab.document.nodes[index] = node;
            if parent_changed && tab.document.world_poses().is_err() {
                tab.document.nodes[index].parent = before.nodes[index].parent;
                ui.label(RichText::new("Группа уже находится внутри объекта").color(AMBER));
            }
            checkpoint(ui, tab, before);
        }
    } else if tab.selection.active() == Some(Target::Camera) {
        let mut camera = tab.document.camera;
        found |= section(
            ui,
            "Преобразование",
            "положение поворот наклон",
            query,
            |ui| {
                row3(ui, "Положение", &mut camera.position, 0.05);
                number(ui, "Поворот", &mut camera.yaw_degrees, 0.2, -360.0..=360.);
                number(ui, "Наклон", &mut camera.pitch_degrees, 0.2, -89.0..=89.);
            },
        );
        found |= section(
            ui,
            "Объектив",
            "fov обзор проекция",
            query,
            |ui| {
                number(ui, "Обзор, °", &mut camera.fov_degrees, 0.2, 2.0..=178.);
            },
        );
        if camera != tab.document.camera {
            let before = tab.document.clone();
            tab.document.camera = camera;
            checkpoint(ui, tab, before);
        }
    } else if tab.selection.active() == Some(Target::Environment) {
        let mut light = tab.document.light;
        found = section(
            ui,
            "Свет сцены",
            "направление цвет",
            query,
            |ui| {
                row3(ui, "Направление", &mut light.direction, 0.01);
                if Vec3::from_array(light.direction).length_squared() < 1e-8 {
                    light.direction = tab.document.light.direction;
                }
                ui.horizontal(|ui| {
                    ui.label("Цвет");
                    edit_color(ui, &mut light.color);
                });
            },
        );
        let before = tab.document.clone();
        tab.document.light = light;
        found |= section(
            ui,
            "Окружение",
            "hdri экспозиция окружение hdr ktx2 фон",
            query,
            |ui| {
                let environment = &mut tab.document.environment;
                let before_map = environment.map.clone();
                let label = before_map
                    .as_deref()
                    .and_then(|path| path.file_name())
                    .map_or_else(|| "Без карты".into(), |name| name.to_string_lossy());
                egui::ComboBox::from_id_salt("environment_map")
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut environment.map, None, "Без карты");
                        for entry in entries.iter().filter(|entry| {
                            !entry.directory
                                && entry.path.extension().is_some_and(|ext| {
                                    ext.eq_ignore_ascii_case("hdr")
                                        || ext.eq_ignore_ascii_case("exr")
                                        || ext.eq_ignore_ascii_case("ktx2")
                                })
                        }) {
                            ui.selectable_value(
                                &mut environment.map,
                                Some(entry.path.clone()),
                                entry.path.display().to_string(),
                            );
                        }
                    });
                if environment.map != before_map {
                    environment.map_uid = None;
                }
                number(
                    ui,
                    "Экспозиция, EV",
                    &mut environment.exposure,
                    0.05,
                    -12. ..=12.,
                );
                number(ui, "Фоновый свет", &mut environment.ambient, 0.01, 0. ..=8.);
                ui.horizontal(|ui| {
                    ui.label("Цвет фонового света");
                    edit_color(ui, &mut environment.ambient_color);
                });
                if environment.map.is_some() {
                    ui.checkbox(&mut environment.background, "Показать HDRI на фоне");
                    number(ui, "Сила HDRI", &mut environment.intensity, 0.05, 0. ..=32.);
                    number(
                        ui,
                        "Поворот HDRI, °",
                        &mut environment.rotation_degrees,
                        1.,
                        -360. ..=360.,
                    );
                }
            },
        );
        if tab.document.light != before.light || tab.document.environment != before.environment {
            checkpoint(ui, tab, before);
        }
    }
    if !found && !query.is_empty() {
        ui.label(RichText::new("Свойства не найдены").size(12.).color(MUTED));
    }
}

/// Keep the first snapshot of a drag. Further pointer moves still invalidate
/// the preview, but only continue the edit if no other command intervened.
fn checkpoint(ui: &Ui, tab: &mut Tab, before: Document) {
    let Some((drag, start)) = ui
        .ctx()
        .dragged_id()
        .zip(ui.input(|i| i.pointer.press_start_time()))
    else {
        tab.checkpoint(before);
        return;
    };
    let key = drag.with(("property-edit", tab.id));
    if ui.data(|d| d.get_temp(key)) == Some((start, tab.draft_revision())) {
        if tab.selection.active() == Some(Target::Camera) {
            tab.mark_document_changed();
        } else {
            tab.mark_scene_changed();
        }
    } else {
        tab.checkpoint(before);
    }
    ui.data_mut(|d| d.insert_temp(key, (start, tab.draft_revision())));
}

pub(super) fn light_label(kind: LightKind) -> &'static str {
    match kind {
        LightKind::Point => "Точечный свет",
        LightKind::Directional => "Направленный свет",
        LightKind::Spot => "Прожектор",
        LightKind::Rect => "Световая панель",
    }
}

fn node_properties(ui: &mut Ui, document: &Document, node: &mut Node, query: &str) -> bool {
    let id = node.id;
    let mut found = section(
        ui,
        "Объект",
        "имя видимость родитель",
        query,
        |ui| {
            ui.add(egui::TextEdit::singleline(&mut node.name).desired_width(f32::INFINITY));
            ui.checkbox(&mut node.visible, "Виден");
            let label = node
                .parent
                .and_then(|parent| {
                    document
                        .nodes
                        .iter()
                        .find(|entry| entry.id == parent && entry.mesh.is_none())
                })
                .map(|entry| entry.name.as_str())
                .unwrap_or("Корень");
            egui::ComboBox::from_id_salt(("parent", id))
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut node.parent, None, "Корень");
                    for parent in document
                        .nodes
                        .iter()
                        .filter(|entry| entry.id != id && entry.mesh.is_none())
                    {
                        ui.selectable_value(&mut node.parent, Some(parent.id), &parent.name);
                    }
                });
        },
    );
    found |= section(
        ui,
        "Преобразование",
        "положение вращение масштаб",
        query,
        |ui| {
            row3(ui, "Положение", &mut node.transform.translation, 0.05);
            row3(ui, "Вращение, °", &mut node.transform.rotation_degrees, 0.5);
            number(
                ui,
                "Масштаб",
                &mut node.transform.scale,
                0.01,
                0.001..=1000.,
            );
        },
    );
    if let Some(path) = node.mesh.as_ref() {
        found |= section(ui, "Модель", "ресурс цвет", query, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(path.display().to_string())
                        .size(11.)
                        .color(MUTED),
                )
                .truncate(),
            );
            ui.horizontal(|ui| {
                ui.label("Цвет");
                edit_color(ui, &mut node.color);
            });
        });
    }
    if let Some(light) = &mut node.light {
        found |= section(
            ui,
            "Источник света",
            "цвет яркость дальность тени тип",
            query,
            |ui| {
                egui::ComboBox::from_id_salt(("light_kind", id))
                    .selected_text(light_label(light.kind))
                    .show_ui(ui, |ui| {
                        for kind in LIGHT_KINDS {
                            ui.selectable_value(&mut light.kind, kind, light_label(kind));
                        }
                    });
                ui.horizontal(|ui| {
                    ui.label("Цвет");
                    edit_color(ui, &mut light.color);
                });
                number(ui, "Яркость", &mut light.intensity, 0.1, 0. ..=100_000.);
                if light.kind != LightKind::Directional {
                    number(ui, "Дальность, м", &mut light.range, 0.1, 0.01..=10_000.);
                }
                if light.kind == LightKind::Spot {
                    number(
                        ui,
                        "Внутренний угол, °",
                        &mut light.inner_angle_degrees,
                        0.5,
                        0. ..=light.outer_angle_degrees,
                    );
                    number(
                        ui,
                        "Внешний угол, °",
                        &mut light.outer_angle_degrees,
                        0.5,
                        light.inner_angle_degrees.max(0.1)..=89.,
                    );
                }
                if light.kind == LightKind::Rect {
                    number(ui, "Ширина, м", &mut light.width, 0.02, 0.01..=1000.);
                    number(ui, "Высота, м", &mut light.height, 0.02, 0.01..=1000.);
                } else {
                    ui.checkbox(&mut light.shadows, "Отбрасывает тени");
                }
            },
        );
    }
    if let Some(lens) = &mut node.camera {
        found |= section(
            ui,
            "Объектив",
            "fov обзор проекция отсечение",
            query,
            |ui| {
                number(ui, "Обзор, °", &mut lens.fov_degrees, 0.2, 2. ..=178.);
                let near_max = (lens.far - 0.001).max(0.001);
                number(
                    ui,
                    "Ближняя граница",
                    &mut lens.near,
                    0.01,
                    0.001..=near_max,
                );
                let far_min = (lens.near + 0.001).min(100_000.);
                number(ui, "Дальняя граница", &mut lens.far, 1., far_min..=100_000.);
            },
        );
    }
    found
}

fn section(
    ui: &mut Ui,
    name: &str,
    keywords: &str,
    query: &str,
    fields: impl FnOnce(&mut Ui),
) -> bool {
    if !query.is_empty() && !name.to_lowercase().contains(query) && !keywords.contains(query) {
        return false;
    }
    Frame::new()
        .fill(PANEL)
        .inner_margin(7)
        .corner_radius(6.)
        .stroke(Stroke::new(1.0_f32, EDGE))
        .show(ui, |ui| {
            let id = ui.scope_id().with(name);
            let mut open = ui
                .ctx()
                .data(|data| data.get_temp::<bool>(id))
                .unwrap_or(true);
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 23.), Sense::click());
            if response.clicked() {
                open = !open;
                ui.ctx().data_mut(|data| data.insert_temp(id, open));
            }
            let reveal = open || !query.is_empty();
            row_surface(ui, &response, 4., None, false);
            icon::paint(
                ui,
                if reveal { Icon::Down } else { Icon::Forward },
                MUTED,
                rect.left_center() + vec2(8., 0.),
                11.,
            );
            text::paint(
                ui,
                Rect::from_min_max(rect.min + vec2(19., 0.), rect.max),
                name,
                13.,
                TEXT,
                TextWrap::SingleLine,
            );
            button_info(&response, name);
            if reveal {
                fields(ui);
            }
        });
    true
}

fn number(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    speed: f32,
    range: std::ops::RangeInclusive<f32>,
) {
    NumberField::new(name, value, speed).range(range).show(ui);
}

fn row3(ui: &mut Ui, label: &str, values: &mut [f32; 3], step: f32) {
    let edit = Vector3Field::new(label, std::slice::from_ref(values), step).show(ui);
    edit.apply(values);
}
