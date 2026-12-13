use std::collections::{HashMap, HashSet};

use astrae_assets::authoring::Document;
use egui::{Rect, RichText, Stroke, Ui, UiBuilder, pos2, vec2};
use glam::Vec3;

use crate::{
    editor::Tab,
    selection::Target,
    theme,
    transform::{components, degrees, local_rotation, parent_matrix, rotation, scale, write_scale},
};

const WIDTH: f32 = 284.;

#[derive(Default)]
pub struct TransformPanel {
    pub open: bool,
    progress: f32,
    edit: Option<(u64, Document)>,
}

pub struct PanelLayout {
    tab: Rect,
    reveal: Rect,
    card: Rect,
    pub shift: f32,
}

impl PanelLayout {
    pub fn contains(&self, point: egui::Pos2) -> bool {
        self.tab.contains(point) || self.reveal.contains(point)
    }
}

impl TransformPanel {
    pub fn layout(&mut self, ui: &Ui, outer: Rect, bottom: f32, available: bool) -> PanelLayout {
        let width = (outer.width() - 28.).clamp(0., WIDTH);
        let top = outer.top() + 52.;
        let available = available && bottom > top + 34. && width > 16.;
        let dt = ui.input(|input| input.stable_dt.min(0.05)) / 0.18;
        let target = if self.open { 1. } else { 0. };
        self.progress = if available {
            self.progress + (target - self.progress).clamp(-dt, dt)
        } else {
            0.
        };
        if available && self.progress != target {
            ui.ctx().request_repaint();
        }
        let t = self.progress;
        let ease = t * t * (3. - 2. * t);
        let revealed = width * ease;
        let left = outer.right() - 20. - revealed;
        let card = Rect::from_min_max(
            pos2(left, top),
            pos2(left + width, (top + 212.).min(bottom - 8.)),
        );
        let reveal = if revealed > 0. {
            Rect::from_min_max(card.min, pos2(left + revealed, card.bottom()))
        } else {
            Rect::NOTHING
        };
        let tab = if available {
            Rect::from_min_size(pos2(outer.right() - 14., top + 21.), vec2(14., 28.))
        } else {
            Rect::NOTHING
        };
        PanelLayout {
            tab,
            card,
            reveal,
            shift: revealed + 16. * ease,
        }
    }

    pub fn switching_tab(&self, id: u64) -> bool {
        self.edit.as_ref().is_some_and(|(tab, _)| *tab != id)
    }

    pub fn finish(&mut self, editor: &mut crate::editor::Editor) {
        if let Some((id, before)) = self.edit.take()
            && let Some(tab) = editor.tabs.iter_mut().find(|tab| tab.id == id)
        {
            tab.checkpoint(before);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, layout: PanelLayout, tab: &mut Tab, local: &mut bool) {
        if layout.tab.is_positive() {
            let response = ui.interact(
                layout.tab,
                ui.id().with("transform_panel_tab"),
                egui::Sense::click(),
            );
            let painter = ui.painter_at(layout.tab);
            painter.rect(
                layout.tab,
                4.,
                theme::CHROME,
                Stroke::new(1.0_f32, theme::EDGE),
                egui::StrokeKind::Inside,
            );
            theme::control_surface(ui, &response, self.open, 4., 1.);
            painter.text(
                layout.tab.center(),
                egui::Align2::CENTER_CENTER,
                if self.open { "›" } else { "‹" },
                egui::FontId::proportional(17.),
                theme::TEXT,
            );
            if response.on_hover_text("Преобразование · N").clicked() {
                self.open = !self.open;
            }
        }
        let mut dragging = false;
        if layout.reveal.is_positive() {
            let painter = ui.painter_at(layout.reveal);
            painter.rect(
                layout.card,
                7.,
                theme::CHROME,
                Stroke::new(1.0_f32, theme::EDGE),
                egui::StrokeKind::Inside,
            );
            let mut fields = ui.new_child(
                UiBuilder::new()
                    .id_salt("transform_panel")
                    .max_rect(layout.card.shrink(9.)),
            );
            fields.set_clip_rect(layout.reveal.intersect(ui.clip_rect()));
            let pose = Fields::read(tab, *local);
            let mut updates = Vec::new();
            egui::ScrollArea::vertical()
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .auto_shrink([false, true])
                .show(&mut fields, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong("Трансформация");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = if *local { "Локально" } else { "Мир" };
                            let button = ui.add_sized([68., 23.], egui::Button::new(label));
                            if button
                                .on_hover_text("Пространство координат инспектора и гизмо")
                                .clicked()
                            {
                                *local = !*local;
                            }
                        });
                    });
                    ui.separator();
                    for (property, label, speed) in [
                        (Property::Position, "Позиция", 0.05),
                        (Property::Rotation, "Поворот", 0.25),
                        (Property::Scale, "Масштаб", 0.01),
                    ] {
                        let values = pose.values(property);
                        if values.is_empty() {
                            continue;
                        }
                        ui.label(label);
                        ui.horizontal(|ui| {
                            for axis in 0..3 {
                                let mut value = values[0][axis];
                                let mixed = values
                                    .iter()
                                    .any(|other| (other[axis] - value).abs() > 1e-5);
                                let original = value;
                                let color = theme::VIEW_AXES[axis];
                                ui.label(RichText::new(["X", "Y", "Z"][axis]).color(color));
                                let widget = egui::DragValue::new(&mut value)
                                    .speed(speed)
                                    .fixed_decimals(2)
                                    .update_while_editing(false)
                                    .custom_formatter(move |value, _| {
                                        if mixed && (value - f64::from(original)).abs() < 1e-5 {
                                            "—".to_owned()
                                        } else {
                                            format!("{value:.2}")
                                        }
                                    });
                                let can_edit = !(pose.camera_selected
                                    && property == Property::Rotation
                                    && axis == 2);
                                let edit = ui
                                    .add_enabled_ui(can_edit, |ui| ui.add_sized([60., 22.], widget))
                                    .inner;
                                dragging |= edit.dragged();
                                if edit.changed() {
                                    updates.push((property, axis, value));
                                }
                            }
                        });
                    }
                    if let Some(mut fov) = pose.fov {
                        ui.horizontal(|ui| {
                            ui.label("Обзор, °");
                            let edit = ui.add(
                                egui::DragValue::new(&mut fov)
                                    .speed(0.2)
                                    .range(2.0..=178.)
                                    .update_while_editing(false),
                            );
                            dragging |= edit.dragged();
                            if edit.changed() {
                                updates.push((Property::Lens, 0, fov));
                            }
                        });
                    }
                });
            if !updates.is_empty() {
                self.edit
                    .get_or_insert_with(|| (tab.id, tab.document.clone()));
                for (property, axis, value) in updates {
                    set_field(tab, *local, property, axis, value);
                }
            }
        }
        if !dragging
            && let Some((id, before)) = self.edit.take()
            && id == tab.id
        {
            tab.checkpoint(before);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Property {
    Position,
    Rotation,
    Scale,
    Lens,
}

#[derive(Default)]
struct Fields {
    position: Vec<[f32; 3]>,
    rotation: Vec<[f32; 3]>,
    scale: Vec<[f32; 3]>,
    fov: Option<f32>,
    camera_selected: bool,
}

impl Fields {
    fn read(tab: &Tab, local: bool) -> Self {
        let mut result = Self::default();
        let ids: HashSet<_> = tab.selection.ids().collect();
        let world = (!local && !ids.is_empty())
            .then(|| tab.document.world_poses().ok())
            .flatten();
        let has_camera = tab.selection.contains(Target::Camera);
        result.camera_selected = has_camera;
        if has_camera {
            let camera = tab.document.camera;
            result.position.push(camera.position);
            result
                .rotation
                .push([camera.pitch_degrees, -camera.yaw_degrees, 0.]);
            if ids.is_empty() {
                result.fov = Some(camera.fov_degrees);
            }
        }
        for node in tab
            .document
            .nodes
            .iter()
            .filter(|node| ids.contains(&node.id))
        {
            if let Some(poses) = &world
                && node.parent.is_some()
            {
                let matrix = poses[&node.id].0;
                let (scale, rotation) = components(matrix, scale(node));
                result.position.push(matrix.w_axis.truncate().into());
                result.rotation.push(degrees(rotation));
                if !has_camera {
                    result.scale.push(scale.into());
                }
            } else {
                result.position.push(node.transform.translation);
                result.rotation.push(node.transform.rotation_degrees);
                if !has_camera {
                    result.scale.push(scale(node).into());
                }
            }
        }
        result
    }

    fn values(&self, property: Property) -> &[[f32; 3]] {
        match property {
            Property::Position => &self.position,
            Property::Rotation => &self.rotation,
            Property::Scale => &self.scale,
            Property::Lens => &[],
        }
    }
}

fn set_field(tab: &mut Tab, local: bool, property: Property, axis: usize, value: f32) {
    if !value.is_finite() {
        return;
    }
    if tab.selection.contains(Target::Camera) {
        let camera = &mut tab.document.camera;
        match property {
            Property::Position => camera.position[axis] = value,
            Property::Rotation if axis == 0 => camera.pitch_degrees = value.clamp(-89., 89.),
            Property::Rotation if axis == 1 => camera.yaw_degrees = -value,
            Property::Lens => camera.fov_degrees = value,
            _ => {}
        }
    }
    let ids: HashSet<_> = tab.selection.ids().collect();
    if ids.is_empty() || property == Property::Lens {
        return;
    }
    if local {
        for node in tab
            .document
            .nodes
            .iter_mut()
            .filter(|node| ids.contains(&node.id))
        {
            match property {
                Property::Position => node.transform.translation[axis] = value,
                Property::Rotation => node.transform.rotation_degrees[axis] = value,
                Property::Scale => {
                    let mut desired = scale(node);
                    desired[axis] = value;
                    write_scale(node, desired);
                }
                Property::Lens => {}
            }
        }
        return;
    }
    let Ok(poses) = tab.document.world_poses() else {
        return;
    };
    let indices: HashMap<_, _> = tab
        .document
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id, index))
        .collect();
    let mut order = Vec::new();
    for id in ids {
        let index = indices[&id];
        let mut path = vec![index];
        let mut parent = tab.document.nodes[index].parent;
        while let Some(id) = parent {
            let index = indices[&id];
            path.push(index);
            parent = tab.document.nodes[index].parent;
        }
        order.push(path);
    }
    order.sort_by_key(Vec::len);
    let mut updated = HashMap::new();
    for path in order {
        let index = path[0];
        let mut parent = parent_matrix(&tab.document.nodes[index], &poses);
        if let Some((distance, world)) =
            path.iter()
                .enumerate()
                .skip(1)
                .find_map(|(distance, ancestor)| {
                    updated
                        .get(ancestor)
                        .copied()
                        .map(|world| (distance, world))
                })
        {
            parent = path[1..distance].iter().rev().fold(world, |matrix, index| {
                matrix * tab.document.nodes[*index].local_matrix()
            });
        }
        let node = &mut tab.document.nodes[index];
        let world = poses[&node.id].0;
        let signs = scale(node);
        let (world_scale, world_rotation) = components(world, signs);
        let inverse = parent.inverse();
        match property {
            Property::Position => {
                let mut desired = world.w_axis.truncate();
                desired[axis] = value;
                node.transform.translation = inverse.transform_point3(desired).into();
            }
            Property::Rotation => {
                let mut desired = degrees(world_rotation);
                desired[axis] = value;
                node.transform.rotation_degrees =
                    degrees(local_rotation(parent, rotation(desired), signs));
            }
            Property::Scale => {
                let mut desired = world_scale;
                desired[axis] = value;
                let axes = rotation(node.transform.rotation_degrees);
                let magnitudes = crate::navigation::AXES
                    .map(|axis| parent.transform_vector3(axes * axis).length());
                write_scale(node, desired / Vec3::from_array(magnitudes));
            }
            Property::Lens => {}
        }
        updated.insert(index, parent * node.local_matrix());
    }
}
