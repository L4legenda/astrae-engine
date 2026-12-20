use astrae_assets::lighting::LightKind;
use egui::{
    Frame, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2,
    scroll_area::{ScrollBarVisibility, ScrollSource},
    vec2,
};
use glam::Vec3;

use crate::{
    components::{
        button::Button,
        icon,
        input::{self, SearchStyle},
        menu,
        panel::PanelBackground,
        region as region_ui,
        text::{self, TextWrap},
    },
    editor::Editor,
    effects::StarPanel,
    selection::Target,
    theme::{self, ACTIVE, EDGE, FOCUS, Icon, MUTED, SIDE, TEXT, TREE_GRIP, TREE_HEADER, horizon},
    tree_drag::{TreeArea, TreeDrag},
    tree_order,
    view::View,
};

const ROW: f32 = 28.;
const DISCLOSURE: f32 = 18.;
const MIN_TREE: f32 = 100.;
const MIN_INSPECTOR: f32 = 160.;

enum AddChoice {
    Folder,
    Light(LightKind),
    Camera,
}

mod inspector;
mod outliner;
mod splitter;

use inspector::{edit_properties, inspector_identity};
use outliner::{
    TreeFrame, TreeRow, add_choice, button_info, icon_button, node_row, row_surface, special_row,
    unfold_ancestors, visible_rows,
};
use splitter::{drag_size, splitter};

#[derive(Default)]
pub struct Sidebar {
    preferred_width: Option<f32>,
    preferred_height: Option<f32>,
    width_grab: Option<f32>,
    height_grab: Option<f32>,
    tree_collapsed: bool,
    tree_offset: f32,
    tree_scroll_pending: bool,
    tree_drag: TreeDrag,
    tree_key: Option<(u64, u64, u64)>,
    tree_rows: Vec<TreeRow>,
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
            .show(ui, |ui| self.panel(ui, editor, view, widths));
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
        PanelBackground::panel()
            .stars(StarPanel::Sidebar)
            .paint(ui, bounds);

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
        let root_target = self.header(ui, editor, view, header);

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
            self.inspector(ui, editor, view, inspector);
        }
    }

    fn header(&mut self, ui: &mut Ui, editor: &mut Editor, view: &View, rect: Rect) -> Rect {
        let painter = ui.painter_at(rect);
        PanelBackground::chrome().paint(ui, rect);
        horizon(
            &painter,
            Rect::from_min_size(rect.left_bottom() - vec2(0., 1.), vec2(rect.width(), 1.)),
        );
        let add = Rect::from_center_size(pos2(rect.right() - 36., rect.center().y), vec2(46., 29.));
        let toggle = Rect::from_min_max(rect.min + vec2(13., 0.), add.left_bottom());
        let response = ui.interact(toggle, ui.scope_id().with("toggle_tree"), Sense::click());
        row_surface(ui, &response, 4., None, false);
        crate::mcp::inspect::response(ui, "tree.toggle", "button", &response);
        button_info(&response, "Дерево сцены");
        let icon = if self.tree_collapsed {
            Icon::Forward
        } else {
            Icon::Down
        };
        icon::paint(
            ui,
            icon,
            TEXT,
            pos2(toggle.left() + 10., toggle.center().y),
            12.,
        );
        text::paint(
            ui,
            Rect::from_min_max(toggle.min + vec2(22., 0.), toggle.max),
            "Дерево сцены",
            14.,
            TEXT,
            TextWrap::SingleLine,
        );
        if response.clicked() && !self.tree_drag.dragging() {
            self.tree_collapsed = !self.tree_collapsed;
        }

        if editor.active_scene().is_none() {
            return toggle;
        }
        let response = ui.interact(add, ui.scope_id().with("scene_add"), Sense::click());
        row_surface(ui, &response, 5., None, false);
        icon::paint(ui, Icon::Plus, TEXT, add.center() - vec2(7.5, 0.), 15.);
        icon::paint(ui, Icon::Down, TEXT, add.center() + vec2(9.5, 0.), 11.);
        crate::mcp::inspect::response(ui, "tree.add", "button", &response);
        button_info(&response, "Добавить в сцену");
        let choice = menu::popup(&response)
            .show(|ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                if add_choice(ui, Icon::Folder, "Папка", true) {
                    return Some(AddChoice::Folder);
                }
                if add_choice(ui, Icon::Camera, "Камера", true) {
                    return Some(AddChoice::Camera);
                }
                for kind in inspector::LIGHT_KINDS {
                    if add_choice(ui, Icon::Lightbulb, inspector::light_label(kind), true) {
                        return Some(AddChoice::Light(kind));
                    }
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
            Some(AddChoice::Light(kind)) => {
                let name = inspector::light_label(kind);
                editor.tab().insert_light(name.into(), kind, Vec3::Y * 2.);
                self.tree_collapsed = false;
            }
            Some(AddChoice::Camera) => {
                let tab = editor.tab();
                let mut camera = tab.document.camera;
                view.camera().write_pose(&mut camera);
                tab.insert_camera(camera);
                self.tree_collapsed = false;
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
        let tree_key = (tab.id, tab.tree_revision, tab.fold_revision);
        if self.tree_key != Some(tree_key) {
            self.tree_rows = visible_rows(tab);
            self.tree_key = Some(tree_key);
        }
        let rows = &self.tree_rows;
        let mut tree = region_ui::top_down(ui, "outliner", content);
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
        } else if self.tree_scroll_pending {
            scroll = scroll.vertical_scroll_offset(self.tree_offset);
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
        let max_scroll = (output.content_size.y - output.inner_rect.height()).max(0.);
        let offset = output.state.clamped_offset().y;
        self.tree_offset = (offset + update.scroll).clamp(0., max_scroll);
        self.tree_scroll_pending = self.tree_offset != offset;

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

    fn inspector(&mut self, ui: &mut Ui, editor: &mut Editor, view: &mut View, rect: Rect) {
        let painter = ui.painter_at(rect);
        PanelBackground::chrome()
            .stars(StarPanel::Inspector)
            .paint(ui, rect);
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
        PanelBackground::panel().paint(ui, header);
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
        icon::paint(ui, glyph, FOCUS, badge.center(), 16.);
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
        text::paint(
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
            TextWrap::SingleLine,
        );
        text::paint(
            ui,
            Rect::from_min_max(pos2(title.left(), title.top() + 17.), title.max),
            &kind,
            11.,
            MUTED,
            TextWrap::SingleLine,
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
                ui.ctx().memory_mut(|memory| {
                    memory.request_focus(ui.scope_id().with("property_query"))
                });
            }
        }
        if self.search_open {
            let search =
                Rect::from_min_size(header.min + vec2(10., 45.), vec2(header.width() - 20., 28.));
            input::search(
                ui,
                search,
                &mut self.query,
                "Поиск свойств",
                ui.scope_id().with("property_query"),
                SearchStyle::Compact,
            );
        }
        let fields = Rect::from_min_max(header.left_bottom(), rect.max).shrink2(vec2(8., 6.));
        if let Some(tab) = editor.active_tab()
            && tab.is_model
        {
            if let Some(path) = tab.path.as_ref() {
                region_ui::top_down(ui, "model_properties", fields)
                    .label(RichText::new(path.display().to_string()).color(MUTED));
            }
            return;
        }
        if editor.active_scene().is_some() && fields.is_positive() {
            egui::ScrollArea::vertical()
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                .scroll_source(ScrollSource::MOUSE_WHEEL)
                .show(&mut region_ui::top_down(ui, "inspector", fields), |ui| {
                    if editor.dialog.is_none()
                        && editor.tab().selected_camera().is_some()
                        && self.query.is_empty()
                    {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add(Button::action(if view.piloting() {
                                    "Выйти из камеры"
                                } else {
                                    "Управление камерой"
                                }))
                                .clicked()
                            {
                                view.toggle_pilot(editor);
                            }
                            if !view.piloting() && ui.add(Button::action("Из вида")).clicked()
                            {
                                view.camera_from_view(editor);
                            }
                        });
                    }
                    if self.query.is_empty()
                        && let Some((target, _)) = editor.tab().selected_camera()
                    {
                        let tab = editor.tab();
                        let id = match target {
                            Target::Node(id) => Some(id),
                            _ => None,
                        };
                        if tab.document.play_camera == id {
                            ui.label(egui::RichText::new("Камера запуска · F5").color(FOCUS));
                        } else if editor.dialog.is_none()
                            && ui.add(Button::action("Использовать для F5")).clicked()
                        {
                            let tab = editor.tab();
                            let before = tab.document.clone();
                            tab.document.play_camera = id;
                            tab.checkpoint(before);
                        }
                    }
                    edit_properties(
                        ui,
                        &mut editor.tabs[editor.active],
                        &self.query.trim().to_lowercase(),
                        &editor.browser.entries,
                    );
                    if self.query.is_empty()
                        && let Some(id) = editor.tab().selected_node()
                        && editor.tab().document.native.as_ref().is_some_and(|source| {
                            source.is_inherited(id) || source.instance_path(id).is_some()
                        })
                    {
                        ui.label(egui::RichText::new("Узел вложенной сцены").color(MUTED));
                        if ui.add(Button::action("Сбросить переопределения")).clicked()
                        {
                            let result = editor.reset_scene_override(id);
                            editor.report(result);
                        }
                    }
                });
        }
    }
}
