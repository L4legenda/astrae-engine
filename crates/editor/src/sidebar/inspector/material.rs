//! Material overrides belong to scene nodes. Looking at an imported material
//! is read-only until the user changes a value or chooses an explicit action.
use super::InspectorAssets;
use super::controls::*;
use crate::{
    components::{
        button::Button,
        menu, region,
        text::{self, TextWrap},
    },
    files::Entry,
    theme::{AMBER, FOCUS, Icon},
};
use astrae_assets::{
    authoring::{Document, Node},
    materials::*,
};
use egui::{RichText, Ui, vec2};
use std::path::PathBuf;
mod program;
mod properties;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Slot {
    #[default]
    All,
    Surface(u32),
    Overlay,
}

impl Slot {
    fn get(self, slots: &MaterialSlots) -> Option<&MaterialStack> {
        match self {
            Self::All => slots.all.as_ref(),
            Self::Surface(i) => slots.surfaces.get(&i),
            Self::Overlay => slots.overlay.as_ref(),
        }
    }
    fn assign(self, node: &mut Node, stack: Option<MaterialStack>) {
        let slots = node.material.get_or_insert_with(Default::default);
        match self {
            Self::All => slots.all = stack,
            Self::Surface(i) => {
                if let Some(stack) = stack {
                    slots.surfaces.insert(i, stack);
                } else {
                    slots.surfaces.remove(&i);
                }
            }
            Self::Overlay => slots.overlay = stack,
        }
        if slots.iter().next().is_none() {
            node.material = None;
        }
    }
    fn label(self, sources: &[Material3d]) -> String {
        match self {
            Self::All => "Вся модель".into(),
            Self::Overlay => "Поверх модели".into(),
            Self::Surface(i) => {
                let label = sources.get(i as usize).map_or("", |m| m.name.as_str());
                if label.is_empty() || label == "default" {
                    format!("Поверхность {}", i + 1)
                } else {
                    format!("{} · {label}", i + 1)
                }
            }
        }
    }
}

fn source(
    slot: Slot,
    node: &Node,
    sources: &[Material3d],
    assets: &mut InspectorAssets<'_>,
) -> Material3d {
    if slot == Slot::Overlay {
        return Material3d {
            transparency: Transparency::Alpha,
            opacity: 0.5,
            cast_shadows: false,
            ..Default::default()
        };
    }
    let index = if let Slot::Surface(i) = slot {
        if let Some(mut mat) = node
            .material
            .as_ref()
            .and_then(|s| s.all.as_ref())
            .and_then(|s| {
                if let Some(file) = &s.file
                    && file.edited_from.is_none()
                {
                    return assets
                        .library
                        .get(assets.root, file)
                        .ok()
                        .map(|preset| preset.material.base.clone());
                }
                Some(s.base.clone())
            })
        {
            mat.link = None;
            return mat;
        }
        i as usize
    } else {
        0
    };
    sources.get(index).cloned().unwrap_or_else(|| Material3d {
        albedo: node.color,
        ..Default::default()
    })
}

pub(super) fn update_links(document: &mut Document, index: usize, edited: &mut Node) {
    let Some(slots) = &edited.material else {
        return;
    };
    let old = &document.nodes[index].material;
    let updates: Vec<_> = slots
        .iter()
        .filter(|mat| {
            mat.link.is_some()
                && old
                    .as_ref()
                    .is_some_and(|s| s.iter().any(|prev| prev.link == mat.link && prev != *mat))
        })
        .cloned()
        .collect();
    if updates.is_empty() {
        return;
    }
    for node in std::iter::once(edited).chain(document.nodes.iter_mut()) {
        if let Some(slots) = &mut node.material {
            for mat in slots.iter_mut() {
                if let Some(value) = updates.iter().find(|v| v.link == mat.link) {
                    mat.clone_from(value);
                }
            }
        }
    }
}

pub(super) fn show(
    ui: &mut Ui,
    doc: &Document,
    node: &mut Node,
    assets: &mut InspectorAssets<'_>,
    sources: &[Material3d],
    query: &str,
) -> bool {
    let key = ui.scope_id().with("surface-slot");
    let mut slot = ui.data(|d| d.get_temp::<Slot>(key)).unwrap_or_default();
    let slots = node.material.as_deref();
    if let Slot::Surface(idx) = slot
        && idx as usize >= sources.len()
        && slots.is_none_or(|s| !s.surfaces.contains_key(&idx))
    {
        slot = Slot::All;
    }
    if query.is_empty() {
        let response = dropdown(ui, "Назначение", &slot.label(sources), Some(Icon::Layer));
        crate::mcp::inspect::response(ui, "material.slot", "button", &response);
        menu::popup(&response).show(|ui| {
            ui.set_width(response.rect.width().max(215.));
            let mut choose = |ui: &mut Ui, item: Slot| {
                let label = item.label(sources);
                let active = slots.and_then(|s| item.get(s)).is_some();
                let text = RichText::new(&label).size(13.).color(if active {
                    FOCUS
                } else {
                    crate::theme::TEXT
                });
                if ui
                    .add_sized(
                        [ui.available_width(), HEIGHT],
                        egui::Button::selectable(item == slot, text).truncate(),
                    )
                    .on_hover_text(label)
                    .clicked()
                {
                    slot = item;
                    ui.close();
                }
            };
            choose(ui, Slot::All);
            choose(ui, Slot::Overlay);
            let count = sources.len() as u32;
            if count > 0 {
                ui.separator();
            }
            egui::ScrollArea::vertical()
                .max_height(240.)
                .show(ui, |ui| {
                    for i in 0..count {
                        choose(ui, Slot::Surface(i));
                    }
                    if let Some(slots) = slots {
                        for &i in slots.surfaces.keys().filter(|&&i| i >= count) {
                            choose(ui, Slot::Surface(i));
                        }
                    }
                });
        });
        ui.data_mut(|d| d.insert_temp(key, slot));
    }
    let assigned = slots.and_then(|s| slot.get(s));
    let original = source(slot, node, sources, assets);
    let mut stack = assigned.cloned().unwrap_or_else(|| MaterialStack {
        file: None,
        base: original.clone(),
        passes: vec![],
    });
    let pass_key = key.with(slot);
    let error_key = pass_key.with("material-read-error");
    let mut following = false;
    if let Some(file) = &stack.file
        && file.edited_from.is_none()
    {
        // Keep only a reference in the document while browsing. If any field
        // changes, the edited stack becomes a local, undoable draft.
        match assets.library.get(assets.root, file) {
            Ok(resource) => {
                let mut origin = file.clone();
                origin.edited_from = Some(resource.revision);
                stack = resource.material.clone();
                stack.file = Some(origin);
                following = true;
            }
            Err(err) => {
                ui.add(
                    egui::Label::new(RichText::new(format!("{err:#}")).color(AMBER).size(12.))
                        .wrap(),
                );
                if action(ui, "Снять ссылку", Icon::Close).clicked() {
                    slot.assign(node, None);
                }
                return true;
            }
        }
    }
    let before = stack.clone();
    let mut pass = ui
        .data(|d| d.get_temp::<usize>(pass_key))
        .unwrap_or_default()
        .min(stack.passes.len());
    if !stack.passes.is_empty() && query.is_empty() {
        let label = if pass == 0 {
            "Основной проход".into()
        } else {
            format!("Проход {}", pass + 1)
        };
        let response = dropdown(ui, "Проход", &label, Some(Icon::Rendered));
        menu::popup(&response).show(|ui| {
            ui.set_width(response.rect.width());
            for i in 0..=stack.passes.len() {
                let name = if i == 0 {
                    "Основной проход".into()
                } else {
                    format!("Проход {}", i + 1)
                };
                if ui.selectable_label(pass == i, name).clicked() {
                    pass = i;
                    ui.close();
                }
            }
        });
    }
    let mut force = false;
    if query.is_empty() {
        let target = Target {
            node: node.id,
            slot,
            pass,
            assigned: assigned.is_some(),
        };
        match toolbar(ui, doc, &mut stack, target, assets.entries) {
            Action::Save => assets.save = Some(stack.clone()),
            Action::Link(path) => {
                let result = MaterialFile::new(&path).and_then(|file| {
                    assets.library.get(assets.root, &file)?;
                    Ok(MaterialStack::follow(file))
                });
                match result {
                    Ok(link) => {
                        slot.assign(node, Some(link));
                        ui.data_mut(|d| {
                            d.remove::<String>(error_key);
                            d.remove::<usize>(pass_key);
                        });
                        return true;
                    }
                    Err(err) => {
                        ui.data_mut(|d| d.insert_temp(error_key, format!("{err:#}")));
                    }
                }
            }
            Action::Load(path) => match crate::files::material::read(assets.root, &path) {
                Ok(preset) => {
                    stack = preset;
                    force = true;
                    pass = 0;
                    ui.data_mut(|d| d.remove::<String>(error_key));
                }
                Err(err) => {
                    ui.data_mut(|d| {
                        d.insert_temp(error_key, format!("{} · {err}", path.display()))
                    });
                }
            },
            Action::Unlink => {
                stack.file = None;
                force = true;
                ui.data_mut(|d| d.remove::<String>(error_key));
            }
            Action::Reset => {
                slot.assign(node, None);
                return true;
            }
            Action::Append => {
                stack.passes.push(Material3d {
                    transparency: Transparency::Alpha,
                    opacity: 0.5,
                    cast_shadows: false,
                    ..Default::default()
                });
                pass = stack.passes.len();
            }
            Action::Remove => {
                stack.passes.remove(pass - 1);
                pass -= 1;
            }
            Action::Create => force = true,
            Action::None => {}
        }
        if let Some(file) = stack.file.clone() {
            let label = if following {
                "Общий файл"
            } else {
                "Локальная копия"
            };
            overview(ui, label, &file.path);
            if !following {
                note(
                    ui,
                    "Обновление файла изменит материал во всех связанных сценах.",
                );
                let mut publish = false;
                let mut revert = false;
                ui.horizontal(|ui| {
                    let width = ui.available_width();
                    let commit =
                        ui.add(Button::action("Обновить файл").size([width * 0.58, HEIGHT]));
                    crate::mcp::inspect::response(ui, "material.publish", "button", &commit);
                    publish = commit.clicked();
                    let reset =
                        ui.add(Button::action("Из файла").size([ui.available_width(), HEIGHT]));
                    crate::mcp::inspect::response(ui, "material.revert", "button", &reset);
                    revert = reset
                        .on_hover_text("Убрать локальные изменения и снова следовать файлу")
                        .clicked();
                });
                if publish || revert {
                    let result = if publish {
                        crate::files::material::publish(assets.root, &stack)
                    } else {
                        assets.library.clear();
                        assets
                            .library
                            .get(assets.root, &file)
                            .map(|_| MaterialStack::follow(file))
                    };
                    match result {
                        Ok(link) => {
                            slot.assign(node, Some(link));
                            assets.published = publish;
                            ui.data_mut(|d| d.remove::<String>(error_key));
                            return true;
                        }
                        Err(err) => {
                            ui.data_mut(|d| d.insert_temp(error_key, format!("{err:#}")));
                        }
                    }
                }
            }
        }
        if let Some(error) = ui.data(|d| d.get_temp::<String>(error_key))
            && ui
                .add(egui::Button::new(RichText::new(error).color(AMBER).size(12.)).wrap())
                .on_hover_text("Скрыть")
                .clicked()
        {
            ui.data_mut(|d| d.remove::<String>(error_key));
        }
        ui.data_mut(|d| d.insert_temp(pass_key, pass));
        if slot == Slot::All && slots.is_some_and(|s| !s.surfaces.is_empty()) {
            note(ui, "Индивидуальные материалы поверхностей имеют приоритет.");
        }
        if slot == Slot::All && sources.len() > 1 && assigned.is_none() {
            note(
                ui,
                "Показана первая поверхность. Выберите поверхность для отдельной правки.",
            );
        }
        if let Slot::Surface(index) = slot
            && index as usize >= sources.len()
        {
            note(ui, "Поверхность не найдена. Настройки сохранены в сцене.");
        }
    }
    let mat = if pass == 0 {
        &mut stack.base
    } else {
        &mut stack.passes[pass - 1]
    };
    let found = ui
        .push_id((slot, pass), |ui| {
            properties::show(ui, mat, assets, &original, query)
        })
        .inner;
    if force || stack != before {
        slot.assign(node, Some(stack));
    }
    found
}

enum Action {
    None,
    Create,
    Reset,
    Append,
    Remove,
    Save,
    Load(PathBuf),
    Link(PathBuf),
    Unlink,
}

struct Target {
    pass: usize,
    assigned: bool,
    node: u64,
    slot: Slot,
}

fn toolbar(
    ui: &mut Ui,
    doc: &Document,
    stack: &mut MaterialStack,
    target: Target,
    entries: &[Entry],
) -> Action {
    let Target {
        pass,
        assigned,
        node,
        slot,
    } = target;
    let limit = stack.passes.len() >= 8;
    let linked_file = stack.file.is_some();
    let mat = if pass == 0 {
        &mut stack.base
    } else {
        &mut stack.passes[pass - 1]
    };
    let mut action = Action::None;
    let (row, drop_zone) =
        ui.allocate_exact_size(vec2(ui.available_width(), 68.), egui::Sense::hover());
    let image = row.with_max_x(row.left() + 68.);
    let surface = if let Slot::Surface(index) = slot {
        index as usize
    } else {
        0
    };
    crate::preview::sample::show(ui, image, node, surface, mat);
    let controls = row.with_min_x(image.right() + 7.);
    let bounds = controls.with_max_y(row.top() + 31.);
    let presets = controls.with_min_y(row.bottom() - 31.);
    let choose = dropdown(
        &mut region::top_down(ui, "surface-presets", presets),
        "Шаблоны",
        "Шаблоны",
        Some(Icon::Sliders),
    );
    crate::mcp::inspect::response(ui, "material.presets", "button", &choose);
    menu::popup(&choose).show(|ui| {
        ui.set_width(246.);
        let files: Vec<_> = entries
            .iter()
            .filter(|e| !e.directory && astrae_assets::files::is_material(&e.path))
            .collect();
        if !files.is_empty() {
            menu::header(ui, "Из проекта · копия или связь");
            egui::ScrollArea::vertical()
                .id_salt("project-presets")
                .max_height(140.)
                .show_rows(ui, HEIGHT, files.len(), |ui, range| {
                    for file in &files[range] {
                        let path = file.path.to_string_lossy();
                        let label = path
                            .rsplit_once('.')
                            .map_or(path.as_ref(), |(stem, _)| stem);
                        let (row, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), HEIGHT),
                            egui::Sense::hover(),
                        );
                        let link = row.with_min_x(row.right() - 30.);
                        let copy = ui.put(
                            row.with_max_x(link.left() - 3.),
                            egui::Button::new(label).truncate(),
                        );
                        crate::mcp::inspect::response(
                            ui,
                            format_args!("material.copy.{path}"),
                            "button",
                            &copy,
                        );
                        if copy
                            .on_hover_text(format!("Использовать копию · {path}"))
                            .clicked()
                        {
                            action = Action::Load(file.path.clone());
                            ui.close();
                        }
                        let follow =
                            Button::flat_icon(Icon::Branch, "Связать с файлом для всех сцен")
                                .tint(FOCUS)
                                .show_at(ui, link, ("link-file", &file.path));
                        crate::mcp::inspect::response(
                            ui,
                            format_args!("material.link.{path}"),
                            "button",
                            &follow,
                        );
                        if follow.clicked() {
                            action = Action::Link(file.path.clone());
                            ui.close();
                        }
                    }
                });
            ui.separator();
            menu::header(ui, "Для выбранного прохода");
        }
        for (index, preset) in presets_list().into_iter().enumerate() {
            let [r, g, b] = preset.albedo.map(egui::ecolor::gamma_u8_from_linear_f32);
            let (row, item) =
                ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), egui::Sense::click());
            crate::mcp::inspect::response(
                ui,
                format_args!("material.preset.{index}"),
                "button",
                &item,
            );
            super::super::outliner::row_surface(ui, &item, 5., None, false);
            super::super::outliner::button_info(&item, &preset.name);
            ui.painter().circle_filled(
                row.left_center() + vec2(14., 0.),
                7.,
                egui::Color32::from_rgb(r, g, b),
            );
            text::paint(
                ui,
                row.with_min_x(row.left() + 30.),
                &preset.name,
                13.,
                crate::theme::TEXT,
                TextWrap::SingleLine,
            );
            if item.clicked() {
                *mat = Material3d {
                    link: mat.link.take(),
                    ..preset
                };
                action = Action::Create;
                ui.close();
            }
        }
    });
    let menu_rect = bounds.with_min_x(bounds.right() - 30.);
    let left = bounds.with_max_x(menu_rect.left() - 4.);
    if assigned {
        let mut field = region::top_down(ui, ("material-name", slot, pass), left);
        edit_text(&mut field, "Имя", &mut mat.name, "Материал").on_hover_text("Имя материала");
    } else {
        let button = ui.interact(
            left,
            ui.scope_id().with("material_action"),
            egui::Sense::click(),
        );
        crate::mcp::inspect::response(ui, "material.create", "button", &button);
        super::super::outliner::button_info(&button, "Создать материал");
        super::super::outliner::row_surface(ui, &button, 5., None, false);
        crate::components::icon::paint(
            ui,
            Icon::Plus,
            FOCUS,
            left.left_center() + vec2(13., 0.),
            15.,
        );
        text::paint(
            ui,
            left.with_min_x(left.left() + 26.),
            "Создать",
            13.,
            FOCUS,
            TextWrap::SingleLine,
        );
        if button
            .on_hover_text("Создать материал из текущих параметров")
            .clicked()
        {
            action = Action::Create;
        }
    }
    let more = Button::flat_icon(Icon::More, "Действия с материалом").show_at(
        ui,
        menu_rect,
        "material_menu",
    );
    crate::mcp::inspect::response(ui, "material.actions", "button", &more);
    if drop_zone
        .dnd_hover_payload::<PathBuf>()
        .is_some_and(|path| astrae_assets::files::is_material(&path))
    {
        ui.painter().rect_stroke(
            row,
            5.,
            egui::Stroke::new(1.5, FOCUS),
            egui::StrokeKind::Inside,
        );
        if let Some(path) = drop_zone.dnd_release_payload::<PathBuf>() {
            action = Action::Load((*path).clone());
        }
    }
    let clipboard = egui::Id::unique("material-clipboard");
    menu::popup(&more).show(|ui| {
        ui.set_width(244.);
        egui::ScrollArea::vertical()
            .id_salt("material-actions")
            .max_height((ui.ctx().content_rect().height() - 28.).min(450.))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if menu::item(ui, Icon::Save, "Сохранить в проект", "") {
                    action = Action::Save;
                }
                if mat.maps.values().any(|v| *v == TextureSource::Model) {
                    note(
                        ui,
                        "Встроенные карты берутся из модели, к которой применяется шаблон.",
                    );
                }
                if linked_file && menu::item(ui, Icon::Branch, "Отвязать от файла", "")
                {
                    action = Action::Unlink;
                }
                if menu::item(ui, Icon::Copy, "Копировать материал", "") {
                    ui.data_mut(|d| d.insert_temp(clipboard, mat.clone()));
                }
                if let Some(mut copy) = ui.data(|d| d.get_temp::<Material3d>(clipboard))
                    && menu::item(ui, Icon::Layer, "Вставить копию", "")
                {
                    copy.link = None;
                    *mat = copy;
                    action = Action::Create;
                }
                if mat.link.is_some() {
                    if menu::item(ui, Icon::Box, "Сделать уникальным", "") {
                        mat.link = None;
                    }
                } else if menu::item(ui, Icon::Branch, "Сделать общим", "") {
                    mat.link = Some(uuid::Uuid::new_v4().to_string());
                    action = Action::Create;
                }
                if !limit && menu::item(ui, Icon::Plus, "Добавить проход", "") {
                    action = Action::Append;
                }
                if pass > 0 && menu::item(ui, Icon::Trash, "Удалить проход", "") {
                    action = Action::Remove;
                }
                if assigned && menu::item(ui, Icon::Undo, "Снять материал", "") {
                    action = Action::Reset;
                }
                let mut seen = std::collections::HashSet::new();
                for n in &doc.nodes {
                    if let Some(slots) = &n.material {
                        for linked in slots.iter().filter(|m| m.link.is_some()) {
                            if !seen.insert(&linked.link) {
                                continue;
                            }
                            if seen.len() == 1 {
                                ui.separator();
                                menu::header(ui, "Общие материалы сцены");
                            }
                            let name = if linked.name.is_empty() {
                                &n.name
                            } else {
                                &linked.name
                            };
                            if menu::item(ui, Icon::Material, name, "") {
                                mat.clone_from(linked);
                                action = Action::Create;
                            }
                        }
                    }
                }
            });
    });
    if mat.link.is_some() {
        note(
            ui,
            "Общий материал. Изменения видны на всех связанных объектах.",
        );
    }
    action
}

fn presets_list() -> [Material3d; 7] {
    let preset = |name: &str, albedo, metallic, roughness| Material3d {
        name: name.into(),
        albedo,
        metallic,
        roughness,
        ..Default::default()
    };
    [
        preset("Матовый", [0.72, 0.71, 0.68], 0., 0.86),
        preset("Сталь", [0.58, 0.62, 0.66], 1., 0.27),
        preset("Медь", [0.94, 0.44, 0.23], 1., 0.22),
        Material3d {
            clearcoat_enabled: true,
            clearcoat_roughness: 0.12,
            ..preset("Эмаль", [0.025, 0.18, 0.28], 0.1, 0.22)
        },
        Material3d {
            transparency: Transparency::Alpha,
            opacity: 0.16,
            refraction_enabled: true,
            cull: Cull::Disabled,
            cast_shadows: false,
            ..preset("Стекло", [0.84, 0.97, 1.], 0., 0.06)
        },
        Material3d {
            rim_enabled: true,
            rim: 0.22,
            rim_tint: 0.78,
            ..preset("Ткань", [0.26, 0.045, 0.075], 0., 0.98)
        },
        Material3d {
            emission_enabled: true,
            emission: [1., 0.38, 0.09],
            emission_energy: 2.5,
            ..preset("Тёплое свечение", [1., 0.57, 0.17], 0., 0.5)
        },
    ]
}
