use std::{collections::HashMap, path::PathBuf};

use egui::{Color32, PointerButton, Rect, Response, Sense, Ui, pos2, vec2};

use super::{DISCLOSURE, ROW};

use crate::{
    components::{
        button::Button,
        icon, menu,
        surface::{Effect, FocusRing, Surface},
        text::{self, TextWrap},
    },
    editor::{Editor, Tab},
    selection::Target,
    theme::{AMBER, Icon, MUTED, TEXT},
    tree_drag,
};

#[derive(Default)]
pub(super) struct TreeFrame {
    pub(super) rows: Vec<tree_drag::Row>,
    pub(super) start: Option<tree_drag::Source>,
}

pub(super) fn unfold_ancestors(tab: &mut Tab, id: u64) {
    if tab.folded.is_empty() {
        return;
    }
    let parents: HashMap<_, _> = tab
        .document
        .nodes
        .iter()
        .map(|node| (node.id, node.parent))
        .collect();
    let mut parent = parents.get(&id).copied().flatten();
    while let Some(id) = parent {
        tab.unfold(id);
        parent = parents.get(&id).copied().flatten();
    }
}

#[derive(Clone, Copy)]
pub(super) struct TreeRow {
    pub(super) index: usize,
    depth: usize,
    has_children: bool,
    parent_visible: bool,
}

pub(super) fn visible_rows(tab: &Tab) -> Vec<TreeRow> {
    let mut children = HashMap::<Option<u64>, Vec<usize>>::new();
    for (index, node) in tab.document.nodes.iter().enumerate() {
        children.entry(node.parent).or_default().push(index);
    }
    let mut pending: Vec<_> = children
        .get(&None)
        .into_iter()
        .flatten()
        .rev()
        .map(|&index| (index, 0, true))
        .collect();
    let mut rows = Vec::with_capacity(tab.document.nodes.len());
    while let Some((index, depth, parent_visible)) = pending.pop() {
        let node = &tab.document.nodes[index];
        let descendants = children.get(&Some(node.id));
        rows.push(TreeRow {
            index,
            depth,
            has_children: descendants.is_some(),
            parent_visible,
        });
        if !tab.folded.contains(&node.id) {
            pending.extend(
                descendants
                    .into_iter()
                    .flatten()
                    .rev()
                    .map(|&index| (index, depth + 1, parent_visible && node.visible)),
            );
        }
    }
    rows
}

pub(super) enum TreeAction {
    Select(Target, egui::Modifiers),
    Toggle(u64),
    ToggleCamera,
    Fold(u64),
    OpenModel(PathBuf),
    OpenSource(PathBuf),
    Unpack(u64),
    Rename(u64),
    Duplicate(u64),
    Delete(u64),
}

impl TreeAction {
    pub(super) fn apply(self, editor: &mut Editor) {
        let tab = editor.tab();
        match self {
            Self::Select(target, modifiers) => tab.selection.apply([target], modifiers, true),
            Self::Toggle(id) => {
                let before = tab.document.clone();
                if let Some(node) = tab.document.nodes.iter_mut().find(|node| node.id == id) {
                    node.visible = !node.visible;
                }
                tab.checkpoint(before);
            }
            Self::ToggleCamera => tab.camera_visible = !tab.camera_visible,
            Self::Fold(id) => tab.toggle_fold(id),
            Self::OpenModel(path) => {
                let result = editor.open_model(path);
                editor.report(result);
            }
            Self::OpenSource(path) => {
                let result = editor.open(path);
                editor.report(result);
            }
            Self::Unpack(id) => {
                let result = editor.unpack_scene_instance(id);
                editor.report(result);
            }
            Self::Rename(id) => editor.request_node_rename(id),
            Self::Duplicate(id) => {
                if !tab.selection.contains(Target::Node(id)) {
                    tab.selection.replace(Some(Target::Node(id)));
                }
                let result = editor.duplicate_selection();
                editor.report(result);
            }
            Self::Delete(id) => {
                if !tab.selection.contains(Target::Node(id)) {
                    tab.selection.replace(Some(Target::Node(id)));
                }
                tab.delete_selected();
            }
        }
    }
}

pub(super) fn special_row(
    ui: &mut Ui,
    tab: &Tab,
    special: Target,
    texture: egui::TextureId,
) -> Option<TreeAction> {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let camera = special == Target::Camera;
    let name = if camera {
        "Главная камера"
    } else {
        "Окружение"
    };
    let icon = if camera { Icon::Camera } else { Icon::Globe };
    let color = if camera && !tab.camera_visible {
        MUTED
    } else {
        TEXT
    };
    let right = rect.right() - if camera { ROW } else { 0. };
    let icon_color = if camera { color } else { AMBER };
    let id = ui.scope_id().with(name);
    let label = Rect::from_min_max(
        rect.min + vec2(DISCLOSURE, 0.5),
        pos2(right, rect.bottom() - 0.5),
    );
    crate::mcp::inspect::target(
        ui,
        if camera {
            "tree.camera"
        } else {
            "tree.environment"
        },
        "node",
        label,
    );
    let selected = tab.selection.contains(special);
    if outline_label(
        ui,
        label,
        id,
        name,
        icon,
        icon_color,
        color,
        selected.then_some(texture),
        Sense::click(),
    )
    .clicked()
    {
        return Some(TreeAction::Select(
            special,
            ui.input(|input| input.modifiers),
        ));
    }
    if camera {
        let eye = Rect::from_min_max(pos2(right, rect.top()), rect.max);
        crate::mcp::inspect::target(ui, "tree.camera.visibility", "toggle", eye);
        if icon_button(
            ui,
            eye,
            id.with("eye"),
            eye_icon(tab.camera_visible),
            color,
            "Видимость камеры в редакторе",
        )
        .clicked()
        {
            return Some(TreeAction::ToggleCamera);
        }
    }
    None
}

pub(super) fn node_row(
    ui: &mut Ui,
    tab: &Tab,
    row: TreeRow,
    texture: egui::TextureId,
    frame: &mut TreeFrame,
) -> Option<TreeAction> {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let node = &tab.document.nodes[row.index];
    frame.rows.push(tree_drag::Row { id: node.id, rect });
    let id = ui.scope_id().with(node.id);
    let folded = tab.folded.contains(&node.id);
    let visible = row.parent_visible && node.visible;
    let color = if visible { TEXT } else { MUTED };
    let depth = (row.depth.min(24) as f32 * 14.).min(rect.width() * 0.45);
    let disclosure = Rect::from_min_size(rect.min + vec2(depth, 0.), vec2(DISCLOSURE, ROW));
    if row.has_children {
        let (icon, hint) = if folded {
            (Icon::Forward, "Развернуть ветку")
        } else {
            (Icon::Down, "Свернуть ветку")
        };
        let response = ui.interact(disclosure, id.with("fold"), Sense::click());
        crate::mcp::inspect::response(
            ui,
            format_args!("tree.{}.fold", node.id),
            "toggle",
            &response,
        );
        row_surface(ui, &response, 0., None, false);
        icon::paint(ui, icon, MUTED, disclosure.center(), 11.);
        button_info(&response, hint);
        if response.clicked() {
            return Some(TreeAction::Fold(node.id));
        }
    }
    let eye = Rect::from_min_size(rect.right_top() - vec2(30., 0.), vec2(30., ROW));
    crate::mcp::inspect::target(
        ui,
        format_args!("tree.{}.visibility", node.id),
        "toggle",
        eye,
    );
    let source = tab
        .document
        .native
        .as_ref()
        .and_then(|native| native.instance_path(node.id));
    let label_end = eye.left()
        - if node.mesh.is_some() || source.is_some() {
            30.
        } else {
            0.
        };
    let icon = if node.camera.is_some() {
        Icon::Camera
    } else if node.light.is_some() {
        Icon::Lightbulb
    } else if source.is_some() {
        Icon::Layer
    } else if node.mesh.is_some() {
        Icon::Box
    } else if row.has_children && !folded {
        Icon::Open
    } else {
        Icon::Folder
    };
    let selected = tab.selection.contains(Target::Node(node.id));
    let label = Rect::from_min_max(
        disclosure.right_top() + vec2(0., 0.5),
        pos2(label_end, rect.bottom() - 0.5),
    );
    let response = outline_label(
        ui,
        label,
        id,
        &node.name,
        icon,
        color,
        color,
        selected.then_some(texture),
        Sense::click_and_drag(),
    );
    crate::mcp::inspect::response(ui, format_args!("tree.{}", node.id), "node", &response);
    if response.is_pointer_button_down_on()
        && let Some(origin) = ui.input(|input| {
            input
                .pointer
                .button_pressed(PointerButton::Primary)
                .then(|| input.pointer.press_origin())
                .flatten()
        })
        && response.rect.contains(origin)
    {
        frame.start = Some(tree_drag::Source {
            id: node.id,
            name: node.name.clone(),
            icon,
            origin,
        });
    }
    if response.clicked() {
        return Some(TreeAction::Select(
            Target::Node(node.id),
            ui.input(|input| input.modifiers),
        ));
    }
    if let Some(action) = menu::context(&response)
        .show(|ui| {
            let mut item = |icon, label| {
                ui.add(Button::menu(icon, label, "").size([190., 32.]))
                    .clicked()
            };
            if item(Icon::Pencil, "Переименовать…") {
                Some(TreeAction::Rename(node.id))
            } else if item(Icon::Copy, "Дублировать") {
                Some(TreeAction::Duplicate(node.id))
            } else if source.is_some() && item(Icon::Layer, "Распаковать экземпляр")
            {
                Some(TreeAction::Unpack(node.id))
            } else if item(Icon::Close, "Удалить из сцены") {
                Some(TreeAction::Delete(node.id))
            } else {
                None
            }
        })
        .and_then(|menu| menu.inner)
    {
        return Some(action);
    }
    if let Some(path) = source.or(node.mesh.as_deref()) {
        let open = Rect::from_min_max(pos2(label_end, rect.top()), eye.left_bottom());
        if icon_button(
            ui,
            open,
            id.with("model"),
            Icon::OpenInTab,
            TEXT,
            if source.is_some() {
                "Открыть исходную сцену"
            } else {
                "Открыть 3D-модель во вкладке"
            },
        )
        .clicked()
        {
            return Some(if source.is_some() {
                TreeAction::OpenSource(path.to_owned())
            } else {
                TreeAction::OpenModel(path.to_owned())
            });
        }
    }
    if !row.parent_visible {
        icon::paint(ui, Icon::Hidden, MUTED, eye.center(), 16.);
        ui.interact(eye, id.with("inherited_visibility"), Sense::hover())
            .on_hover_text("Скрыто родителем. Сначала покажите родителя");
    } else if icon_button(
        ui,
        eye,
        id.with("eye"),
        eye_icon(visible),
        color,
        "Видимость объекта и его дочерних объектов",
    )
    .clicked()
    {
        return Some(TreeAction::Toggle(node.id));
    }
    None
}

fn eye_icon(visible: bool) -> Icon {
    if visible { Icon::Visible } else { Icon::Hidden }
}

#[allow(clippy::too_many_arguments)]
fn outline_label(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    name: &str,
    icon: Icon,
    icon_color: Color32,
    color: Color32,
    active: Option<egui::TextureId>,
    sense: Sense,
) -> Response {
    let response = ui.interact(rect, id, sense);
    row_surface(ui, &response, 6., active, true);
    icon::paint(
        ui,
        icon,
        icon_color,
        rect.left_center() + vec2(15., 0.),
        14.,
    );
    text::paint(
        ui,
        Rect::from_min_max(rect.min + vec2(27., 0.), rect.max - vec2(9., 0.)),
        name,
        13.,
        color,
        TextWrap::SingleLine,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            response.enabled(),
            active.is_some(),
            name,
        )
    });
    response
}

pub(super) fn button_info(response: &Response, name: &str) {
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), name));
}

pub(super) fn icon_button(
    ui: &Ui,
    rect: Rect,
    id: impl egui::AsIdSalt,
    icon: Icon,
    color: Color32,
    name: &str,
) -> Response {
    Button::icon_only(icon, name)
        .tint(color)
        .show_at(ui, rect, id)
}

pub(super) fn row_surface(
    ui: &Ui,
    response: &Response,
    radius: f32,
    active: Option<egui::TextureId>,
    outline: bool,
) {
    Surface::new(radius)
        .active_texture(active)
        .effect(if outline {
            Effect::Outline
        } else {
            Effect::Regular
        })
        .focus(FocusRing::PressOrKeyboard)
        .paint(ui, response);
}

pub(super) fn add_choice(ui: &mut Ui, icon: Icon, label: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        ui.add(Button::menu_choice(icon, label)).clicked()
    })
    .inner
}
