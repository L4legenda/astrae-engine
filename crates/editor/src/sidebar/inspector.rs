use crate::{
    components::menu,
    editor::Tab,
    files::Entry,
    selection::Target,
    theme::{AMBER, Icon},
    transform,
};
use astrae_assets::{
    authoring::{BodyInertia, CameraLens, Document, Node},
    lighting::{Environment, LightKind, SceneLight},
    materials::{Material3d, TextureSource},
};
#[cfg(test)]
use egui::{Rect, vec2};
use egui::{RichText, Ui};
use glam::Vec3;

pub(super) mod controls;
mod material;
mod parameters;
use controls::{
    choice, color, dropdown, image_field, note, number, overview, section, string, toggle, vector,
};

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
        tab.changed_since(&before);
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

pub(super) fn has_materials(tab: &Tab) -> bool {
    !tab.is_model
        && tab.selected_node().is_some_and(|id| {
            tab.document.nodes.iter().any(|n| {
                n.id == id
                    && n.mesh
                        .as_deref()
                        .is_some_and(|p| !astrae_assets::files::is_image_reference(p))
            })
        })
}

pub(super) struct InspectorAssets<'a> {
    pub hair_layout: &'a astrae_assets::authoring::hair::Layout,
    pub highlight: Option<astrae_hair_ui::Highlight>,
    pub root: &'a std::path::Path,
    pub textures: &'a mut crate::thumbnails::Thumbnails,
    pub library: &'a mut astrae_assets::materials::MaterialLibrary,
    pub published: bool,
    pub entries: &'a [Entry],
    pub save: Option<astrae_assets::materials::MaterialStack>,
}

#[cfg(test)]
fn edit_properties(ui: &mut Ui, tab: &mut Tab, query: &str, entries: &[Entry]) {
    show_properties(
        ui,
        tab,
        query,
        &mut InspectorAssets {
            hair_layout: &Default::default(),
            highlight: None,
            root: std::path::Path::new(""),
            textures: &mut Default::default(),
            library: &mut Default::default(),
            published: false,
            entries,
            save: None,
        },
        false,
        &[],
    );
}

pub(super) fn show_properties(
    ui: &mut Ui,
    tab: &mut Tab,
    query: &str,
    assets: &mut InspectorAssets<'_>,
    material_page: bool,
    sources: &[Material3d],
) {
    let Some(target) = tab.selection.active() else {
        return;
    };
    controls::style(ui);
    let mut found = false;
    let id = tab.id;
    ui.push_id(("properties", id, target), |ui| {
        match target {
            Target::Node(node_id) => {
                let Some(index) = tab
                    .document
                    .nodes
                    .iter()
                    .position(|node| node.id == node_id)
                else {
                    return;
                };
                let mut node = tab.document.nodes[index].clone();
                let supports = has_materials(tab);
                let mut edits = Vec::new();
                if !material_page || !supports || !query.is_empty() {
                    found |= parameters::show(ui, &tab.document, &mut node, query, &mut edits);
                    found |= node_properties(ui, &tab.document, &mut node, query, assets);
                }
                if supports && (material_page || !query.is_empty()) {
                    found |= material::show(ui, &tab.document, &mut node, assets, sources, query);
                }
                if node != tab.document.nodes[index] || !edits.is_empty() {
                    let before = tab.document.clone();
                    if let Some(source) = &mut tab.document.native {
                        for edit in edits {
                            edit.apply(source);
                        }
                    }
                    let parent_changed = node.parent != before.nodes[index].parent;
                    material::update_links(&mut tab.document, index, &mut node);
                    tab.document.nodes[index] = node;
                    if parent_changed && tab.document.world_poses().is_err() {
                        tab.document.nodes[index].parent = before.nodes[index].parent;
                        ui.label(RichText::new("Группа уже находится внутри объекта").color(AMBER));
                    }
                    checkpoint(ui, tab, before);
                }
            }
            Target::Camera => found |= camera_properties(ui, tab, query),
            Target::Environment => found |= environment_properties(ui, tab, assets, query),
        }
        if !found && !query.is_empty() {
            note(ui, "Свойства не найдены. Попробуйте другое название.");
        }
    });
}

fn objective(ui: &mut Ui, lens: &mut CameraLens, query: &str) -> bool {
    section(
        ui,
        "Объектив",
        "fov обзор проекция отсечение граница ближняя дальняя near far камера camera",
        query,
        true,
        |ui| {
            number(ui, "Обзор, °", &mut lens.fov_degrees, 55., 0.2, 2. ..=178.);
            let near_max = (lens.far - 0.001).max(0.001);
            number(
                ui,
                "Ближняя, м",
                &mut lens.near,
                0.1,
                0.01,
                0.001..=near_max,
            );
            let far_min = (lens.near + 0.001).min(100_000.);
            number(
                ui,
                "Дальняя, м",
                &mut lens.far,
                500.,
                1.,
                far_min..=100_000.,
            );
        },
    )
}

fn node_properties(
    ui: &mut Ui,
    document: &Document,
    node: &mut Node,
    query: &str,
    assets: &mut InspectorAssets<'_>,
) -> bool {
    let mut found = false;
    if let Some(actor) = &mut node.character {
        found |= section(
            ui,
            "Персонаж",
            "гардероб одежда физика скелет анимация сила инерция груди таза грудь таз character",
            query,
            true,
            |ui| {
                for garment in &mut actor.wardrobe {
                    ui.push_id(&garment.node, |ui| {
                        toggle(ui, &garment.label, &mut garment.worn, true)
                    });
                }
                toggle(ui, "Физика ткани", &mut actor.cloth_physics, true);
                let defaults = BodyInertia::default();
                controls::integer(
                    ui,
                    "Инерция груди, %",
                    &mut actor.body_inertia.chest,
                    defaults.chest,
                    0..=BodyInertia::MAX_CHEST_PERCENT,
                );
                controls::integer(
                    ui,
                    "Инерция таза, %",
                    &mut actor.body_inertia.hips,
                    defaults.hips,
                    0..=BodyInertia::MAX_HIPS_PERCENT,
                );
                if document.is_character_scene() {
                    note(
                        ui,
                        "0% отключает инерцию, 100% даёт обычную силу. В F5 выберите ходьбу для проверки. Сохраните сцену для игры.",
                    );
                }
            },
        );
        if document.is_character_scene() && node.parent.is_none() && !actor.hair.is_empty() {
            found |= section(
                ui,
                "Физика волос",
                "пряди хвосты завитки волосы чёлка челка инерция упругость затухание гравитация трение предел угол кривая подсветка сквозь модель hair",
                query,
                false,
                |ui| {
                    assets.highlight =
                        astrae_hair_ui::show(ui, &mut actor.hair, assets.hair_layout, None)
                            .highlight;
                    note(
                        ui,
                        "F5 открывает просмотр анимаций. Ctrl+S сохраняет настройки во всех сценах с этим персонажем.",
                    );
                },
            );
        }
    }
    found |= section(
        ui,
        "Объект",
        "имя виден видимость родитель группа name visibility parent",
        query,
        true,
        |ui| {
            string(ui, "Имя", &mut node.name, "Без имени");
            toggle(ui, "Виден в сцене", &mut node.visible, true);
            controls::field(
                ui,
                "Родитель",
                &mut node.parent,
                Some(None),
                |ui, value| {
                    let label = document
                        .nodes
                        .iter()
                        .find(|n| Some(n.id) == *value)
                        .map_or("Корень", |n| n.name.as_str());
                    let response = dropdown(ui, "Родитель", label, None).on_hover_text(label);
                    menu::popup(&response).show(|ui| {
                        ui.set_width(220.);
                        if ui.selectable_label(value.is_none(), "Корень").clicked() {
                            *value = None;
                            ui.close();
                        }
                        let children = crate::selection_outline::children(&document.nodes);
                        let mut descendants = std::collections::HashSet::new();
                        let mut pending = vec![node.id];
                        while let Some(id) = pending.pop() {
                            if descendants.insert(id)
                                && let Some(ids) = children.get(&id)
                            {
                                pending.extend(ids.iter().copied());
                            }
                        }
                        egui::ScrollArea::vertical()
                            .max_height(240.)
                            .show(ui, |ui| {
                                for parent in document
                                    .nodes
                                    .iter()
                                    .filter(|n| n.mesh.is_none() && !descendants.contains(&n.id))
                                {
                                    if ui
                                        .selectable_label(*value == Some(parent.id), &parent.name)
                                        .clicked()
                                    {
                                        *value = Some(parent.id);
                                        ui.close();
                                    }
                                }
                            });
                    });
                },
            );
        },
    );
    found |= section(
        ui,
        "Преобразование",
        "положение позиция вращение поворот масштаб оси transform position rotation scale xyz",
        query,
        true,
        |ui| {
            vector(
                ui,
                "Положение, м",
                &mut node.transform.translation,
                [0.; 3],
                0.05,
            );
            vector(
                ui,
                "Вращение, °",
                &mut node.transform.rotation_degrees,
                [0.; 3],
                0.5,
            );
            let old = transform::scale(node).to_array();
            let mut scale = old;
            let key = ui.scope_id().with("scale-lock");
            let mut linked = ui
                .data(|d| d.get_temp::<bool>(key))
                .unwrap_or(node.axis_scale.is_none());
            vector(ui, "Масштаб", &mut scale, [1.; 3], 0.01);
            if scale != old {
                if linked
                    && scale != [1.; 3]
                    && let Some(axis) = (0..3).find(|&i| scale[i] != old[i])
                {
                    let ratio = scale[axis] / old[axis];
                    scale = old.map(|v| v * ratio);
                }
                transform::write_scale(node, scale.into());
            }
            toggle(ui, "Сохранять пропорции", &mut linked, true);
            ui.data_mut(|d| d.insert_temp(key, linked));
        },
    );
    if let Some(path) = &node.mesh {
        found |= section(
            ui,
            "Модель",
            "путь файл ресурс mesh asset цвет сплошной solid",
            query,
            true,
            |ui| {
                overview(ui, "Файл", &path.display().to_string());
                color(ui, "Цвет объекта", &mut node.color, Node::DEFAULT_COLOR);
            },
        );
    }
    if let Some(light) = &mut node.light {
        found |= section(
            ui,
            "Источник света",
            "цвет яркость интенсивность дальность тени тип прожектор точечный панель направленный угол ширина высота light range energy shadow",
            query,
            true,
            |ui| {
                let defaults = SceneLight::default();
                choice(
                    ui,
                    "Тип",
                    &mut light.kind,
                    defaults.kind,
                    &LIGHT_KINDS.map(|k| (k, light_label(k))),
                );
                color(ui, "Цвет", &mut light.color, defaults.color);
                number(
                    ui,
                    "Яркость",
                    &mut light.intensity,
                    defaults.intensity,
                    0.1,
                    0. ..=100_000.,
                );
                if light.kind != LightKind::Directional {
                    number(
                        ui,
                        "Дальность, м",
                        &mut light.range,
                        defaults.range,
                        0.1,
                        0.01..=10_000.,
                    );
                }
                if light.kind == LightKind::Spot {
                    number(
                        ui,
                        "Внутр. угол, °",
                        &mut light.inner_angle_degrees,
                        defaults.inner_angle_degrees,
                        0.5,
                        0. ..=light.outer_angle_degrees,
                    );
                    number(
                        ui,
                        "Внеш. угол, °",
                        &mut light.outer_angle_degrees,
                        defaults.outer_angle_degrees,
                        0.5,
                        light.inner_angle_degrees.max(0.1)..=89.,
                    );
                }
                if light.kind == LightKind::Rect {
                    number(
                        ui,
                        "Ширина, м",
                        &mut light.width,
                        defaults.width,
                        0.02,
                        0.01..=1000.,
                    );
                    number(
                        ui,
                        "Высота, м",
                        &mut light.height,
                        defaults.height,
                        0.02,
                        0.01..=1000.,
                    );
                } else {
                    toggle(ui, "Отбрасывает тени", &mut light.shadows, false);
                }
            },
        );
    }
    if let Some(lens) = &mut node.camera {
        found |= objective(ui, lens, query);
    }
    found
}

pub(super) fn model_preview(ui: &mut Ui, tab: &Tab, sources: &[Material3d]) -> bool {
    controls::style(ui);
    let open = controls::action(ui, "Настроить материалы", Icon::Material).clicked();
    note(
        ui,
        "Откроется новая сцена с текущим масштабом модели. Исходный файл останется без изменений.",
    );
    section(ui, "Модель", "", "", true, |ui| {
        if let Some(path) = &tab.path {
            overview(ui, "Файл", &path.display().to_string());
        }
        overview(ui, "Поверхности", &sources.len().to_string());
    });
    if let (Some(model), Some(material)) = (tab.document.nodes.first(), sources.first()) {
        section(ui, "Материалы модели", "", "", true, |ui| {
            let (row, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 70.), egui::Sense::hover());
            crate::preview::sample::show(
                ui,
                row.with_max_x(row.left() + 70.),
                model.id,
                0,
                material,
            );
            let mut properties = crate::components::region::top_down(
                ui,
                "source_material",
                row.with_min_x(row.left() + 78.),
            );
            overview(
                &mut properties,
                "Металл",
                &format!("{:.2}", material.metallic),
            );
            overview(
                &mut properties,
                "Шероховатость",
                &format!("{:.2}", material.roughness),
            );
            for (index, material) in sources.iter().enumerate() {
                let name = if material.name.is_empty() || material.name == "default" {
                    "Стандартный"
                } else {
                    &material.name
                };
                overview(ui, &format!("Слот {}", index + 1), name);
            }
        });
    }
    open
}
fn camera_properties(ui: &mut Ui, tab: &mut Tab, query: &str) -> bool {
    let mut found = false;

    let mut camera = tab.document.camera;
    let initial = Document::new(String::new()).camera;
    found |= section(
        ui,
        "Преобразование",
        "положение поворот наклон transform position rotation",
        query,
        true,
        |ui| {
            vector(
                ui,
                "Положение, м",
                &mut camera.position,
                initial.position,
                0.05,
            );
            number(
                ui,
                "Поворот, °",
                &mut camera.yaw_degrees,
                initial.yaw_degrees,
                0.2,
                -360. ..=360.,
            );
            number(
                ui,
                "Наклон, °",
                &mut camera.pitch_degrees,
                initial.pitch_degrees,
                0.2,
                -89. ..=89.,
            );
        },
    );
    let mut lens = CameraLens::from(camera);
    found |= objective(ui, &mut lens, query);
    camera.fov_degrees = lens.fov_degrees;
    camera.near = lens.near;
    camera.far = lens.far;
    if camera != tab.document.camera {
        let before = tab.document.clone();
        tab.document.camera = camera;
        checkpoint(ui, tab, before);
    }

    found
}

fn environment_properties(
    ui: &mut Ui,
    tab: &mut Tab,
    assets: &mut InspectorAssets<'_>,
    query: &str,
) -> bool {
    let mut found = false;

    let mut light = tab.document.light;
    let mut env = tab.document.environment.clone();
    let initial = Document::new(String::new()).light;
    found |= section(
        ui,
        "Свет сцены",
        "направление цвет солнце light sun",
        query,
        true,
        |ui| {
            vector(
                ui,
                "Направление",
                &mut light.direction,
                initial.direction,
                0.01,
            );
            if Vec3::from_array(light.direction).length_squared() < 1e-8 {
                light.direction = tab.document.light.direction;
            }
            color(ui, "Цвет", &mut light.color, initial.color);
        },
    );
    found |= section(
        ui,
        "Окружение",
        "hdri экспозиция окружение hdr ktx2 карта фон фоновый свет поворот exposure цвет сила environment",
        query,
        true,
        |ui| {
            let mut source = env.map.as_ref().map(|path| TextureSource::File {
                path: path.to_string_lossy().replace('\\', "/"),
                uid: env.map_uid.clone(),
            });
            image_field(ui, "Карта HDRI", &mut source, assets, false, |p| {
                p.extension().is_some_and(|v| {
                    ["hdr", "exr", "ktx2"]
                        .iter()
                        .any(|ext| v.eq_ignore_ascii_case(ext))
                })
            });
            if let Some(TextureSource::File { path, uid }) = source {
                env.map = Some(path.into());
                env.map_uid = uid;
            } else {
                env.map = None;
                env.map_uid = None;
            }
            let init = Environment::default();
            number(
                ui,
                "Экспозиция, EV",
                &mut env.exposure,
                init.exposure,
                0.05,
                -12. ..=12.,
            );
            number(
                ui,
                "Фоновый свет",
                &mut env.ambient,
                init.ambient,
                0.01,
                0. ..=8.,
            );
            color(ui, "Цвет фона", &mut env.ambient_color, init.ambient_color);
            if env.map.is_some() {
                toggle(ui, "Показать HDRI на фоне", &mut env.background, false);
                number(
                    ui,
                    "Сила HDRI",
                    &mut env.intensity,
                    init.intensity,
                    0.05,
                    0. ..=32.,
                );
                number(
                    ui,
                    "Поворот HDRI, °",
                    &mut env.rotation_degrees,
                    0.,
                    1.,
                    -360. ..=360.,
                );
            }
        },
    );
    found |= controls::feature(
        ui,
        "Туман",
        "fog цвет плотность дальность начало расстояние",
        query,
        &mut env.fog.enabled,
        |ui| {
            let defaults = astrae_assets::lighting::DistanceFog::default();
            color(ui, "Цвет", &mut env.fog.color, defaults.color);
            number(ui, "Начало, м", &mut env.fog.start, 0., 0.1, 0. ..=100_000.);
            number(
                ui,
                "Плотность",
                &mut env.fog.density,
                defaults.density,
                0.001,
                0. ..=100.,
            );
        },
    );
    if tab.document.light != light || tab.document.environment != env {
        let before = tab.document.clone();
        tab.document.light = light;
        tab.document.environment = env;
        checkpoint(ui, tab, before);
    }

    found
}
