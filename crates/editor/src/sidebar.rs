use std::{collections::HashMap, path::PathBuf};

use egui::{
    Align, Color32, Frame, Layout, PointerButton, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2, pos2,
    scroll_area::{ScrollBarVisibility, ScrollSource},
    vec2,
};
use glam::Vec3;

use crate::{
    editor::{Editor, Tab},
    effects::{StarPanel, paint_outline_button_fx, paint_regular_button_fx, paint_stars},
    selection::Target,
    theme::{
        self, ACTIVE, AMBER, CHROME_STOPS, DISABLED_TEXT, EDGE, FOCUS, HOVER, Icon, MUTED, PANEL,
        PANEL_STOPS, SIDE, TEXT, TREE_GRIP, TREE_HEADER, gradient, horizon, image,
    },
    tree_drag::{self, TreeArea, TreeDrag},
    tree_order,
    view::View,
};

const ROW: f32 = 28.;
const DISCLOSURE: f32 = 18.;
const MIN_TREE: f32 = 100.;
const MIN_INSPECTOR: f32 = 160.;

enum AddChoice {
    Folder,
    Light,
}

#[derive(Default)]
pub struct Sidebar {
    preferred_width: Option<f32>,
    preferred_height: Option<f32>,
    width_grab: Option<f32>,
    height_grab: Option<f32>,
    tree_collapsed: bool,
    tree_offset: f32,
    tree_drag: TreeDrag,
    active_gradient: Option<egui::TextureHandle>,
    search_open: bool,
    query: String,
}

impl Sidebar {
    pub fn dragging_node(&self) -> bool {
        self.tree_drag.dragging()
    }

    pub fn resizing(&self) -> bool {
        self.width_grab.is_some() || self.height_grab.is_some()
    }

    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor, view: &mut View) {
        let max = (ui.available_width() - 320.).max(0.);
        let widths = 280_f32.min(max)..=max;
        let width = self
            .preferred_width
            .unwrap_or(SIDE)
            .clamp(*widths.start(), *widths.end());
        egui::Panel::right("scene")
            .frame(Frame::NONE)
            .resizable(false)
            .exact_size(width)
            .show_separator_line(false)
            .show_inside(ui, |ui| self.panel(ui, editor, view, widths));
    }

    fn panel(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        view: &mut View,
        widths: std::ops::RangeInclusive<f32>,
    ) {
        let bounds = ui.max_rect().intersect(ui.clip_rect());
        if bounds.width() <= TREE_GRIP || !bounds.is_positive() {
            return;
        }
        let painter = ui.painter_at(bounds);
        let time = ui.input(|input| input.time as f32);
        gradient(&painter, bounds, PANEL_STOPS);
        paint_stars(&painter, bounds, time, StarPanel::Sidebar);

        let left = Rect::from_min_size(bounds.min, vec2(TREE_GRIP, bounds.height()));
        let width_grip = splitter(ui, left, false);
        if let Some(size) = drag_size(ui, &width_grip, bounds.right(), false, &mut self.width_grab)
        {
            self.preferred_width = Some(size.clamp(*widths.start(), *widths.end()));
        }
        let body = Rect::from_min_max(left.right_top(), bounds.max);
        let header =
            Rect::from_min_size(body.min, vec2(body.width(), TREE_HEADER.min(body.height())));
        if editor
            .active_scene()
            .is_some_and(|tab| tab.reveal_in_tree.is_some())
        {
            self.tree_collapsed = false;
        }
        let root_target = self.header(ui, editor, header);

        let available = (body.bottom() - header.bottom()).max(0.);
        let collapsed = self.tree_collapsed;
        let max_height = (available - MIN_TREE - TREE_GRIP).max(0.);
        let min_height = MIN_INSPECTOR.min(max_height);
        let wide_inspector = editor
            .active_tab()
            .is_some_and(|tab| tab.is_model || tab.selection.active() == Some(Target::Environment));
        let default_height = if wide_inspector {
            (body.height() * 0.65).clamp(280., 520.)
        } else {
            300.
        };
        let inspector_height = if collapsed {
            available
        } else {
            self.preferred_height
                .unwrap_or(default_height)
                .clamp(min_height, max_height)
        };
        let inspector = Rect::from_min_max(
            pos2(body.left(), body.bottom() - inspector_height),
            body.max,
        );
        if !collapsed {
            let grip_top = (inspector.top() - TREE_GRIP).max(header.bottom());
            let tree = Rect::from_min_max(header.left_bottom(), pos2(body.right(), grip_top));
            self.tree(ui, editor, tree, root_target);
            let grip = Rect::from_min_max(pos2(body.left(), grip_top), inspector.right_top());
            let response = splitter(ui, grip, true);
            if let Some(size) = drag_size(ui, &response, body.bottom(), true, &mut self.height_grab)
            {
                self.preferred_height = Some(size.clamp(min_height, max_height));
            }
        } else {
            self.tree_drag.clear();
            self.height_grab = None;
        }
        if inspector.is_positive() {
            self.inspector(ui, editor, view, inspector, time);
        }
    }

    fn header(&mut self, ui: &mut Ui, editor: &mut Editor, rect: Rect) -> Rect {
        let painter = ui.painter_at(rect);
        gradient(&painter, rect, CHROME_STOPS);
        horizon(
            &painter,
            Rect::from_min_size(rect.left_bottom() - vec2(0., 1.), vec2(rect.width(), 1.)),
        );
        let add = Rect::from_center_size(pos2(rect.right() - 36., rect.center().y), vec2(46., 29.));
        let toggle = Rect::from_min_max(rect.min + vec2(13., 0.), add.left_bottom());
        let response = ui.interact(toggle, ui.id().with("toggle_tree"), Sense::click());
        row_surface(ui, &response, 4., None, false);
        button_info(&response, "Дерево сцены");
        let icon = if self.tree_collapsed {
            Icon::Forward
        } else {
            Icon::Down
        };
        paint_icon(
            ui,
            icon,
            TEXT,
            pos2(toggle.left() + 10., toggle.center().y),
            12.,
        );
        theme::label(
            ui,
            Rect::from_min_max(toggle.min + vec2(22., 0.), toggle.max),
            "Дерево сцены",
            14.,
            TEXT,
        );
        if response.clicked() && !self.tree_drag.dragging() {
            self.tree_collapsed = !self.tree_collapsed;
        }

        if editor.active_scene().is_none() {
            return toggle;
        }
        let response = ui.interact(add, ui.id().with("scene_add"), Sense::click());
        row_surface(ui, &response, 5., None, false);
        paint_icon(ui, Icon::Plus, TEXT, add.center() - vec2(7.5, 0.), 15.);
        paint_icon(ui, Icon::Down, TEXT, add.center() + vec2(9.5, 0.), 11.);
        button_info(&response, "Добавить в сцену");
        let choice = egui::Popup::menu(&response)
            .frame(theme::chrome(PANEL).inner_margin(5).corner_radius(7.))
            .show(|ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                if add_choice(ui, Icon::Folder, "Папка", true) {
                    return Some(AddChoice::Folder);
                }
                if add_choice(ui, Icon::Lightbulb, "Свет", true) {
                    return Some(AddChoice::Light);
                }
                add_choice(ui, Icon::Fog, "Туман", false);
                None
            })
            .and_then(|menu| menu.inner);
        match choice {
            Some(AddChoice::Folder) => {
                let tab = editor.tab();
                tab.insert("Папка".into(), None, Vec3::ZERO);
                self.tree_collapsed = false;
            }
            Some(AddChoice::Light) => {
                let tab = editor.tab();
                tab.selection.replace(Some(Target::Environment));
            }
            None => {}
        }
        toggle
    }

    fn tree(&mut self, ui: &mut Ui, editor: &mut Editor, rect: Rect, header: Rect) {
        if editor.active_scene().is_none() {
            self.tree_drag.clear();
            return;
        }
        let content = rect.shrink2(vec2(6., 5.));
        if !content.is_positive() {
            self.tree_drag.clear();
            return;
        }
        let enabled = !self.resizing()
            && editor.dialog.is_none()
            && editor.dragged_model.is_none()
            && !egui::Popup::is_any_open(ui.ctx());
        let tab = editor.tab();
        let reveal = tab.reveal_in_tree.take();
        if let Some(Target::Node(target)) = reveal {
            unfold_ancestors(tab, target);
        }
        let texture = self
            .active_gradient
            .get_or_insert_with(|| theme::active_gradient_texture(ui.ctx()))
            .id();
        let rows = visible_rows(tab);
        let mut tree = region(ui, "outliner", content);
        tree.spacing_mut().item_spacing.y = 2.;
        let stride = ROW + tree.spacing().item_spacing.y;
        let mut action = None;
        let mut frame = TreeFrame::default();
        let mut scroll = egui::ScrollArea::vertical()
            .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
            .scroll_source(ScrollSource::MOUSE_WHEEL)
            .auto_shrink([false, false]);
        let reveal_index = match reveal {
            Some(Target::Environment) => Some(0),
            Some(Target::Camera) => Some(1),
            Some(Target::Node(id)) => rows
                .iter()
                .position(|row| tab.document.nodes[row.index].id == id)
                .map(|i| i + 2),
            None => None,
        };
        if let Some(index) = reveal_index {
            let top = index as f32 * stride;
            let offset = self
                .tree_offset
                .clamp((top + ROW - content.height()).clamp(0., top), top);
            scroll = scroll.vertical_scroll_offset(offset);
        }
        let output = scroll.show_rows(&mut tree, ROW, rows.len() + 2, |ui, range| {
            for index in range {
                let clicked = match index {
                    0 => special_row(ui, tab, Target::Environment, texture),
                    1 => special_row(ui, tab, Target::Camera, texture),
                    _ => node_row(ui, tab, rows[index - 2], texture, &mut frame),
                };
                action = clicked.or(action.take());
            }
        });
        let area = TreeArea {
            list: output.inner_rect.intersect(content),
            header,
            rows: &frame.rows,
        };
        let update = self.tree_drag.update(
            ui,
            tab,
            &area,
            frame.start,
            enabled && !egui::Popup::is_any_open(ui.ctx()),
        );
        let mut state = output.state;
        let max_scroll = (output.content_size.y - output.inner_rect.height()).max(0.);
        state.offset.y = (state.offset.y + update.scroll).clamp(0., max_scroll);
        self.tree_offset = state.offset.y;
        state.store(ui.ctx(), output.id);

        if let Some((source, drop)) = update.drop {
            match tree_order::place(tab, source, drop) {
                Ok(changed) => self.tree_drag.report_drop(changed),
                Err(error) => editor.report(Err(error)),
            }
        } else if !update.suppress_click
            && let Some(action) = action
        {
            action.apply(editor);
        }
        if let Some(tab) = editor.active_scene() {
            self.tree_drag.paint(ui, tab.id, &area);
        }
    }

    fn inspector(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        view: &mut View,
        rect: Rect,
        time: f32,
    ) {
        let painter = ui.painter_at(rect);
        gradient(&painter, rect, CHROME_STOPS);
        paint_stars(&painter, rect, time, StarPanel::Inspector);
        painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, EDGE));
        let (glyph, name, kind, can_search) = inspector_identity(editor.active_tab());
        if !can_search {
            self.search_open = false;
            self.query.clear();
        }
        let header_height: f32 = if self.search_open { 82. } else { 47. };
        let header = Rect::from_min_size(
            rect.min,
            vec2(rect.width(), header_height.min(rect.height())),
        );
        gradient(&painter, header, PANEL_STOPS);
        painter.hline(
            header.x_range(),
            header.bottom(),
            Stroke::new(1.0_f32, EDGE),
        );

        let identity = Rect::from_min_size(
            header.min + vec2(10., 8.),
            vec2((header.width() - 20.).max(0.), 30.),
        );
        let badge = Rect::from_min_size(identity.min, Vec2::splat(30.));
        painter.rect_filled(badge, 7., ACTIVE);
        paint_icon(ui, glyph, FOCUS, badge.center(), 16.);
        let search_button =
            Rect::from_min_size(identity.right_top() - vec2(29., 0.), vec2(29., 30.));
        let title_right = if can_search {
            search_button.left() - 4.
        } else {
            identity.right()
        };
        let title = Rect::from_min_max(
            identity.min + vec2(38., 0.),
            pos2(title_right, identity.bottom()),
        );
        theme::label(
            ui,
            Rect::from_min_max(title.min, pos2(title.right(), title.top() + 17.)),
            &name,
            15.,
            if can_search
                || editor
                    .active_tab()
                    .is_some_and(|tab| tab.is_model || tab.selection.active().is_some())
            {
                TEXT
            } else {
                MUTED
            },
        );
        theme::label(
            ui,
            Rect::from_min_max(pos2(title.left(), title.top() + 17.), title.max),
            &kind,
            11.,
            MUTED,
        );
        if can_search
            && icon_button(
                ui,
                search_button,
                "property_search",
                Icon::Search,
                TEXT,
                "Найти свойство",
            )
            .clicked()
        {
            self.search_open = !self.search_open;
            self.query.clear();
            if self.search_open {
                ui.ctx()
                    .memory_mut(|memory| memory.request_focus(ui.id().with("property_query")));
            }
        }
        if self.search_open {
            let search =
                Rect::from_min_size(header.min + vec2(10., 45.), vec2(header.width() - 20., 28.));
            region(ui, "property_filter", search).add(
                egui::TextEdit::singleline(&mut self.query)
                    .id(ui.id().with("property_query"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Поиск свойств"),
            );
        }
        let fields = Rect::from_min_max(header.left_bottom(), rect.max).shrink2(vec2(8., 6.));
        if let Some(tab) = editor.active_tab()
            && tab.is_model
        {
            if let Some(path) = tab.path.as_ref() {
                region(ui, "model_properties", fields)
                    .label(RichText::new(path.display().to_string()).color(MUTED));
            }
            return;
        }
        if editor.active_scene().is_some() && fields.is_positive() {
            egui::ScrollArea::vertical()
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                .scroll_source(ScrollSource::MOUSE_WHEEL)
                .show(&mut region(ui, "inspector", fields), |ui| {
                    if editor.dialog.is_none()
                        && editor.tab().selection.active() == Some(Target::Camera)
                        && self.query.is_empty()
                    {
                        ui.horizontal_wrapped(|ui| {
                            if theme::action(
                                ui,
                                if view.piloting() {
                                    "Выйти из камеры"
                                } else {
                                    "Управление камерой"
                                },
                            ) {
                                view.toggle_pilot(editor);
                            }
                            if !view.piloting() && theme::action(ui, "Из вида") {
                                view.camera_from_view(editor);
                            }
                        });
                    }
                    edit_properties(ui, editor.tab(), &self.query.trim().to_lowercase());
                });
        }
    }
}

fn region(ui: &mut Ui, salt: &str, rect: Rect) -> Ui {
    let mut region = ui.new_child(
        UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    region.set_clip_rect(ui.clip_rect().intersect(rect));
    region
}

fn splitter(ui: &Ui, rect: Rect, horizontal: bool) -> Response {
    let id = ui.id().with(if horizontal {
        "inspector_grip"
    } else {
        "sidebar_grip"
    });
    let response = ui.interact(rect, id, Sense::drag());
    let active = response.hovered() || response.dragged();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0., Color32::from_rgba_unmultiplied(48, 48, 56, 89));
    let size = if horizontal {
        vec2(32., 2.)
    } else {
        vec2(2., 32.)
    };
    painter.rect_filled(
        Rect::from_center_size(rect.center(), size),
        1.,
        if active { FOCUS } else { MUTED },
    );
    button_info(
        &response,
        if horizontal {
            "Изменить высоту инспектора"
        } else {
            "Изменить ширину правой панели"
        },
    );
    if active {
        ui.ctx().set_cursor_icon(if horizontal {
            egui::CursorIcon::ResizeVertical
        } else {
            egui::CursorIcon::ResizeHorizontal
        });
    }
    response
}

fn drag_size(
    ui: &Ui,
    grip: &Response,
    end: f32,
    horizontal: bool,
    offset: &mut Option<f32>,
) -> Option<f32> {
    let axis = |point: egui::Pos2| if horizontal { point.y } else { point.x };
    let button = PointerButton::Primary;
    if grip.drag_started_by(button) {
        *offset = ui.input(|input| {
            input
                .pointer
                .press_origin()
                .map(|point| axis(point) - axis(grip.rect.min))
        });
    }
    let size = if grip.dragged_by(button) || grip.drag_stopped_by(button) {
        grip.interact_pointer_pos()
            .zip(*offset)
            .map(|(point, offset)| {
                end - axis(point) + offset - if horizontal { TREE_GRIP } else { 0. }
            })
    } else {
        None
    };
    if grip.drag_stopped() {
        *offset = None;
    }
    size
}

#[derive(Default)]
struct TreeFrame {
    rows: Vec<tree_drag::Row>,
    start: Option<tree_drag::Source>,
}

fn unfold_ancestors(tab: &mut Tab, id: u64) {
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
        tab.folded.remove(&id);
        parent = parents.get(&id).copied().flatten();
    }
}

#[derive(Clone, Copy)]
struct TreeRow {
    index: usize,
    depth: usize,
    has_children: bool,
    parent_visible: bool,
}

fn visible_rows(tab: &Tab) -> Vec<TreeRow> {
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

enum TreeAction {
    Select(Target, egui::Modifiers),
    Toggle(u64),
    ToggleCamera,
    Fold(u64),
    OpenModel(PathBuf),
    Duplicate(u64),
    Delete(u64),
}

impl TreeAction {
    fn apply(self, editor: &mut Editor) {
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
            Self::Fold(id) => {
                if !tab.folded.remove(&id) {
                    tab.folded.insert(id);
                }
            }
            Self::OpenModel(path) => {
                let result = editor.open_model(path);
                editor.report(result);
            }
            Self::Duplicate(id) => {
                if !tab.selection.contains(Target::Node(id)) {
                    tab.selection.replace(Some(Target::Node(id)));
                }
                tab.clone_selected();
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

fn special_row(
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
    let id = ui.id().with(name);
    let label = Rect::from_min_max(
        rect.min + vec2(DISCLOSURE, 0.5),
        pos2(right, rect.bottom() - 0.5),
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

fn node_row(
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
    let id = ui.id().with(node.id);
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
        row_surface(ui, &response, 0., None, false);
        paint_icon(ui, icon, MUTED, disclosure.center(), 11.);
        button_info(&response, hint);
        if response.clicked() {
            return Some(TreeAction::Fold(node.id));
        }
    }
    let eye = Rect::from_min_size(rect.right_top() - vec2(30., 0.), vec2(30., ROW));
    let label_end = eye.left() - if node.mesh.is_some() { 30. } else { 0. };
    let icon = if node.mesh.is_some() {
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
    if let Some(action) = theme::context_menu(&response)
        .show(|ui| {
            if theme::menu_item(ui, Icon::Copy, "Дублировать", "Ctrl+D") {
                Some(TreeAction::Duplicate(node.id))
            } else if theme::menu_item(ui, Icon::Close, "Удалить из сцены", "Delete")
            {
                Some(TreeAction::Delete(node.id))
            } else {
                None
            }
        })
        .and_then(|menu| menu.inner)
    {
        return Some(action);
    }
    if let Some(path) = node.mesh.as_ref() {
        let open = Rect::from_min_max(pos2(label_end, rect.top()), eye.left_bottom());
        if icon_button(
            ui,
            open,
            id.with("model"),
            Icon::OpenInTab,
            TEXT,
            "Открыть 3D-модель во вкладке",
        )
        .clicked()
        {
            return Some(TreeAction::OpenModel(path.clone()));
        }
    }
    if !row.parent_visible {
        paint_icon(ui, Icon::Hidden, MUTED, eye.center(), 16.);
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
    paint_icon(
        ui,
        icon,
        icon_color,
        rect.left_center() + vec2(15., 0.),
        14.,
    );
    theme::label(
        ui,
        Rect::from_min_max(rect.min + vec2(27., 0.), rect.max - vec2(9., 0.)),
        name,
        13.,
        color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            response.enabled(),
            active.is_some(),
            name,
        )
    });
    response
}

fn paint_icon(ui: &Ui, icon: Icon, color: Color32, center: egui::Pos2, size: f32) {
    image(icon, color).paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
}

fn button_info(response: &Response, name: &str) {
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
}

fn icon_button(
    ui: &Ui,
    rect: Rect,
    id: impl std::hash::Hash,
    icon: Icon,
    color: Color32,
    name: &str,
) -> Response {
    let response = ui.interact(rect, ui.id().with(id), Sense::click());
    row_surface(ui, &response, 6., None, false);
    paint_icon(ui, icon, color, rect.center(), 16.);
    button_info(&response, name);
    response.on_hover_text(name)
}

fn row_surface(
    ui: &Ui,
    response: &Response,
    radius: f32,
    active: Option<egui::TextureId>,
    outline: bool,
) {
    if !response.enabled() {
        return;
    }
    let painter = ui.painter_at(response.rect);
    let over = response.hovered() || response.is_pointer_button_down_on();
    if let Some(texture) = active {
        if over {
            painter.rect_filled(response.rect, radius, ACTIVE);
        } else {
            theme::rounded_texture(&painter, response.rect, radius, texture);
        }
    } else if over {
        painter.rect_filled(response.rect, radius, HOVER);
    }
    if outline {
        paint_outline_button_fx(ui, response, radius);
    } else {
        paint_regular_button_fx(ui, response, radius);
    }
    if response.is_pointer_button_down_on() || theme::keyboard_focused(ui, response) {
        painter.rect_stroke(
            response.rect,
            radius,
            Stroke::new(1.0_f32, FOCUS),
            StrokeKind::Inside,
        );
    }
}

fn add_choice(ui: &mut Ui, icon: Icon, label: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(160., 27.), Sense::click());
        row_surface(ui, &response, 6., None, true);
        let color = if enabled { TEXT } else { DISABLED_TEXT };
        paint_icon(ui, icon, color, rect.left_center() + vec2(17., 0.), 15.);
        theme::label(
            ui,
            Rect::from_min_max(rect.min + vec2(31., 0.), rect.max),
            label,
            13.,
            color,
        );
        button_info(&response, label);
        if response.clicked() {
            ui.close();
            true
        } else {
            false
        }
    })
    .inner
}

fn inspector_identity(tab: Option<&Tab>) -> (Icon, String, String, bool) {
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
        let (icon, kind) = if node.mesh.is_some() {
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
        Some(Target::Environment) => (Icon::Globe, "Окружение".into(), "Свет сцены".into(), false),
        _ => (
            Icon::Cursor,
            "Выберите объект или камеру".into(),
            "В 3D-виде или в дереве сцены".into(),
            false,
        ),
    }
}

fn edit_properties(ui: &mut Ui, tab: &mut Tab, query: &str) {
    if tab.selection.active().is_none() {
        return;
    }
    let before = tab.document.clone();
    let mut found = false;
    if let Some(index) = tab
        .document
        .nodes
        .iter()
        .position(|node| tab.selected_node() == Some(node.id))
    {
        found = node_properties(ui, tab, index, query);
    } else if tab.selection.active() == Some(Target::Camera) {
        found |= section(
            ui,
            "Преобразование",
            "положение поворот наклон",
            query,
            |ui| {
                let camera = &mut tab.document.camera;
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
                number(
                    ui,
                    "Обзор, °",
                    &mut tab.document.camera.fov_degrees,
                    0.2,
                    2.0..=178.,
                );
            },
        );
    } else if tab.selection.active() == Some(Target::Environment) {
        found = section(
            ui,
            "Свет сцены",
            "направление цвет",
            query,
            |ui| {
                row3(ui, "Направление", &mut tab.document.light.direction, 0.01);
                if Vec3::from_array(tab.document.light.direction).length_squared() < 1e-8 {
                    tab.document.light.direction = before.light.direction;
                }
                ui.horizontal(|ui| {
                    ui.label("Цвет");
                    edit_color(ui, &mut tab.document.light.color);
                });
            },
        );
    }
    if !found && !query.is_empty() {
        ui.label(RichText::new("Свойства не найдены").size(12.).color(MUTED));
    }
    tab.checkpoint(before);
}

fn node_properties(ui: &mut Ui, tab: &mut Tab, index: usize, query: &str) -> bool {
    let id = tab.document.nodes[index].id;
    let parents: Vec<_> = tab
        .document
        .nodes
        .iter()
        .filter(|node| node.id != id && node.mesh.is_none())
        .map(|node| (node.id, node.name.clone()))
        .collect();
    let node = &mut tab.document.nodes[index];
    let old_parent = node.parent;
    let mut found = section(
        ui,
        "Объект",
        "имя видимость родитель",
        query,
        |ui| {
            ui.add(egui::TextEdit::singleline(&mut node.name).desired_width(f32::INFINITY));
            ui.checkbox(&mut node.visible, "Виден");
            let label = parents
                .iter()
                .find(|(id, _)| Some(*id) == node.parent)
                .map(|(_, name)| name.as_str())
                .unwrap_or("Корень");
            egui::ComboBox::from_id_salt(("parent", id))
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut node.parent, None, "Корень");
                    for (parent, name) in &parents {
                        ui.selectable_value(&mut node.parent, Some(*parent), name);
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
    if node.parent != old_parent && tab.document.world_poses().is_err() {
        tab.document.nodes[index].parent = old_parent;
        ui.label(RichText::new("Группа уже находится внутри объекта").color(AMBER));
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
            let id = ui.id().with(name);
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
            paint_icon(
                ui,
                if reveal { Icon::Down } else { Icon::Forward },
                MUTED,
                rect.left_center() + vec2(8., 0.),
                11.,
            );
            theme::label(
                ui,
                Rect::from_min_max(rect.min + vec2(19., 0.), rect.max),
                name,
                13.,
                TEXT,
            );
            button_info(&response, name);
            if reveal {
                fields(ui);
            }
        });
    true
}

fn edit_color(ui: &mut Ui, value: &mut [f32; 3]) {
    let mut color = *value;
    if ui.color_edit_button_rgb(&mut color).changed() {
        *value = color;
    }
}

fn number(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    speed: f32,
    range: std::ops::RangeInclusive<f32>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).size(12.).color(MUTED));
        ui.add(
            egui::DragValue::new(value)
                .speed(speed)
                .range(range)
                .clamp_existing_to_range(false),
        );
    });
}

fn row3(ui: &mut Ui, label: &str, values: &mut [f32; 3], step: f32) {
    ui.label(RichText::new(label).size(11.).color(MUTED));
    ui.horizontal(|ui| {
        let width = ((ui.available_width() - ui.spacing().item_spacing.x * 2.) / 3.).max(0.);
        for (value, axis) in values.iter_mut().zip(["X ", "Y ", "Z "]) {
            ui.add_sized(
                [width, 25.],
                egui::DragValue::new(value)
                    .speed(step)
                    .max_decimals(3)
                    .prefix(axis),
            );
        }
    });
}
