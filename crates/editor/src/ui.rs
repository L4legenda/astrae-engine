use std::path::{Path, PathBuf};

use astrae_render::EditorShading;
use egui::{
    Align, Button, Color32, Frame, Layout, Rect, RichText, Ui, UiBuilder, Vec2,
    scroll_area::{ScrollBarVisibility, ScrollSource},
};
use winit::{keyboard::KeyCode, window::Window};

use crate::{
    browser_ui::Drawer,
    editor::{CloseRequest, Dialog, Editor, Tab},
    effects::{StarPanel, button_fx, paint_button_fx, paint_orbital, paint_stars},
    files,
    navigation::SceneInput,
    selection::Target,
    sidebar::Sidebar,
    theme::{
        self, AMBER, CHROME, EDGE, ERROR, FOCUS, FOOT, GOLD, Icon, LOGO, MUTED, OK, PANEL, TEXT,
        TOP, chrome, control_surface, gradient, horizon, image,
    },
    transform,
    view::{Preview, Tool, View, shading_rect},
};

fn flat_icon(ui: &mut Ui, icon: Icon, size: f32, button: [f32; 2], hint: &str) -> egui::Response {
    let (_, response) = ui.allocate_exact_size(button.into(), egui::Sense::click());
    control_surface(ui, &response, false, 6., 1.);
    image(icon, if response.enabled() { TEXT } else { MUTED }).paint_at(
        ui,
        Rect::from_center_size(response.rect.center(), Vec2::splat(size)),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), hint)
    });
    response.on_hover_text(hint)
}

pub struct Shell {
    logo: Option<egui::TextureHandle>,
    drawer_progress: f32,
    drawer_height: Option<f32>,
    drawer_grab_offset: Option<f32>,
    drawer: Drawer,
    sidebar: Sidebar,
    model_view: View,
    viewing_model: Option<PathBuf>,
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            logo: None,
            drawer_progress: 0.,
            drawer_height: None,
            drawer_grab_offset: None,
            drawer: Drawer::default(),
            sidebar: Sidebar::default(),
            model_view: View::model_view(),
            viewing_model: None,
        }
    }
}

impl Shell {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        view: &mut View,
        preview: &Preview,
        window: &Window,
        keys: &SceneInput,
    ) {
        let ctx = ui.ctx().clone();
        theme::track_focus(&ctx);
        let logo = self
            .logo
            .get_or_insert_with(|| {
                ctx.load_texture(
                    "Astrae logo",
                    egui::ColorImage::from_rgba_unmultiplied([48, 48], LOGO),
                    egui::TextureOptions::LINEAR,
                )
            })
            .id();
        if editor.dialog.is_none() && !self.sidebar.dragging_node() {
            shortcuts(&ctx, editor, view, keys);
        }
        egui::Panel::top("chrome")
            .frame(chrome(CHROME).inner_margin(egui::Margin::symmetric(12, 4)))
            .exact_size(TOP)
            .show_inside(ui, |ui| {
                gradient(
                    ui.painter(),
                    ui.max_rect().expand2(egui::vec2(13., 5.)),
                    theme::CHROME_STOPS,
                );
                stars(ui, StarPanel::Header);
                let rect = ui.clip_rect();
                horizon(
                    ui.painter(),
                    Rect::from_min_size(
                        rect.left_bottom() - egui::vec2(0., 1.),
                        egui::vec2(rect.width(), 1.),
                    ),
                );
                ui.spacing_mut().item_spacing.y = 3.;
                let tool_top = ui.max_rect().top() + 38.;
                title_bar(ui, editor, view, window, logo);
                toolbar(ui, tool_top, editor, view);
            });
        egui::Panel::bottom("status")
            .frame(Frame::NONE)
            .show_separator_line(false)
            .exact_size(FOOT)
            .show_inside(ui, |ui| footer(ui, editor));
        let drawer_rect = self.file_drawer(&ctx, ui.available_rect_before_wrap(), editor, view);
        self.sidebar.show(ui, editor, view);
        let resizing = self.sidebar.resizing()
            || self.sidebar.dragging_node()
            || self.drawer_grab_offset.is_some();
        let viewing_model = editor
            .active_tab()
            .filter(|tab| tab.is_model)
            .and_then(|tab| tab.path.clone());
        if self.viewing_model != viewing_model {
            self.model_view = View::model_view();
            self.viewing_model = viewing_model;
        }
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show_inside(ui, |ui| {
                if self.viewing_model.is_some() {
                    view.clear_interaction(editor);
                    let outer = ui.available_rect_before_wrap();
                    self.model_view
                        .show(ui, editor, preview, drawer_rect, keys, resizing);
                    shading_buttons(ui, &mut self.model_view, outer);
                } else if editor.active_tab().is_some() {
                    let outer = ui.available_rect_before_wrap();
                    view.show(ui, editor, preview, drawer_rect, keys, resizing);
                    shading_buttons(ui, view, outer);
                } else {
                    view.clear_interaction(editor);
                    empty_workspace(ui);
                }
            });
        if ui.input(|input| input.pointer.any_released() || input.key_pressed(egui::Key::Escape)) {
            editor.dragged_model = None;
        }
        dialogs(&ctx, editor);
    }

    pub fn render_view<'a>(&'a self, editor: &Editor, scene_view: &'a View) -> &'a View {
        if editor.active_tab().is_some_and(|tab| tab.is_model) && self.viewing_model.is_some() {
            &self.model_view
        } else {
            scene_view
        }
    }

    fn file_drawer(
        &mut self,
        ctx: &egui::Context,
        workspace: Rect,
        editor: &mut Editor,
        view: &View,
    ) -> Option<Rect> {
        let target = if editor.browser.visible { 1. } else { 0. };
        if self.drawer_progress != target {
            let step = ctx.input(|input| input.stable_dt) / theme::DRAWER_TIME;
            let delta = target - self.drawer_progress;
            self.drawer_progress += delta.clamp(-step, step);
            ctx.request_repaint();
        }
        let progress = self.drawer_progress;
        let settled = progress == 1. && editor.browser.visible;
        if !settled || editor.dialog.is_some() {
            self.drawer_grab_offset = None;
        }
        let max_height = (workspace.height() - 80.).max(0.);
        if progress == 0. || max_height == 0. {
            return None;
        }
        let min_height = theme::DRAWER_MIN.min(max_height);
        let default_height = ctx.content_rect().height() * theme::DRAWER_RATIO;
        let height = self
            .drawer_height
            .unwrap_or(default_height)
            .clamp(min_height, max_height);
        let eased = progress * progress * (3. - 2. * progress);
        let visible = Rect::from_min_max(
            egui::pos2(workspace.left(), workspace.bottom() - height * eased),
            workspace.right_bottom(),
        );
        egui::Area::new(egui::Id::new("browser_overlay"))
            .fixed_pos(visible.min)
            .default_size(visible.size())
            .sense(egui::Sense::hover())
            .constrain_to(workspace)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.set_min_size(visible.size());
                ui.set_clip_rect(visible);
                let panel = Rect::from_min_size(visible.min, egui::vec2(visible.width(), height));
                let mut drawer = ui.new_child(UiBuilder::new().max_rect(panel));
                if !settled || editor.dialog.is_some() {
                    drawer.visuals_mut().disabled_alpha = 1.;
                    drawer.disable();
                }
                self.drawer.show(&mut drawer, editor, view);
                if !settled || editor.dialog.is_some() {
                    return;
                }
                let grip_rect = Rect::from_min_size(
                    visible.min,
                    egui::vec2(visible.width(), theme::DRAWER_GRIP),
                );
                let grip = ui.interact(grip_rect, ui.id().with("resize"), egui::Sense::drag());
                let primary = egui::PointerButton::Primary;
                if grip.drag_started_by(primary) {
                    self.drawer_grab_offset = ui.input(|input| {
                        input
                            .pointer
                            .press_origin()
                            .map(|pos| pos.y - visible.top())
                    });
                }
                if (grip.dragged_by(primary) || grip.drag_stopped_by(primary))
                    && let Some(offset) = self.drawer_grab_offset
                    && let Some(pointer) = grip.interact_pointer_pos()
                {
                    self.drawer_height = Some(
                        (workspace.bottom() - pointer.y + offset).clamp(min_height, max_height),
                    );
                    ctx.request_repaint();
                }
                if grip.hovered() || grip.dragged_by(primary) {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    ui.painter_at(grip_rect).rect_filled(
                        Rect::from_center_size(grip_rect.center(), egui::vec2(38., 2.)),
                        1.,
                        if grip.dragged_by(primary) {
                            FOCUS
                        } else {
                            theme::BLUE
                        },
                    );
                }
                if grip.drag_stopped() {
                    self.drawer_grab_offset = None;
                }
            });
        Some(visible)
    }
}

fn shortcuts(ctx: &egui::Context, editor: &mut Editor, view: &mut View, keys: &SceneInput) {
    use egui::{Key, Modifiers};
    let clicked = |key| ctx.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    let ctrl = |key| ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, key));
    let mods = ctx.input(|input| input.modifiers);
    if ctrl(Key::Space) {
        view.cancel_gesture(editor);
        editor.browser.visible = !editor.browser.visible;
    }
    if editor.browser.visible
        && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::N))
    {
        view.cancel_gesture(editor);
        editor.request_new_folder();
        return;
    }
    if editor.browser.visible
        && !view.piloting()
        && !view.interacting()
        && !egui::Popup::is_any_open(ctx)
        && clicked(Key::Escape)
    {
        editor.browser.visible = false;
    }
    let has_scene = editor.active_scene().is_some();
    if (has_scene || editor.play.is_some()) && clicked(Key::F5) {
        view.cancel_gesture(editor);
        let result = editor.toggle_play();
        editor.report(result);
    }
    if egui::Popup::is_any_open(ctx) {
        return;
    }
    if mods.ctrl && !ctx.text_edit_focused() && ctrl(Key::O) {
        view.cancel_gesture(editor);
        editor.browser.visible = true;
    }
    if !ctx.text_edit_focused() && ctrl(Key::N) {
        view.clear_interaction(editor);
        editor.create();
        return;
    }
    if has_scene && ctrl(Key::S) {
        view.finish_editing(editor);
        let result = editor.begin_save(editor.active, false);
        editor.report(result);
    }
    if ctx.text_edit_focused() {
        return;
    }
    if editor.active_tab().is_some() && ctrl(Key::W) {
        view.finish_editing(editor);
        editor.ask_close(editor.active);
        return;
    }
    if !has_scene {
        return;
    }
    if mods.ctrl
        && mods.shift
        && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Z))
        || ctrl(Key::Y)
    {
        view.cancel_gesture(editor);
        editor.tab().redo();
    } else if ctrl(Key::Z) {
        view.cancel_gesture(editor);
        editor.tab().undo();
    }
    if view.interacting() || view.piloting() || editor.dragged_model.is_some() {
        return;
    }
    if ctrl(Key::D) {
        editor.tab().clone_selected();
    }
    if clicked(Key::Delete) {
        editor.tab().delete_selected();
    }
    if clicked(Key::F2)
        && let Some(tab) = editor.active_scene()
        && let Some(id) = tab.selected_node()
        && let Some(node) = tab.document.nodes.iter().find(|node| node.id == id)
    {
        editor.dialog = Some(Dialog::Rename {
            tab: tab.id,
            node: id,
            name: node.name.clone(),
            focus: true,
        });
        return;
    }
    if mods.ctrl || mods.command {
        return;
    }
    for (key, tool) in [
        (KeyCode::KeyQ, Tool::Select),
        (KeyCode::KeyW, Tool::Move),
        (KeyCode::KeyE, Tool::Rotate),
        (KeyCode::KeyR, Tool::Scale),
    ] {
        if keys.pressed(key) {
            if mods.alt {
                transform::reset(editor.tab(), key);
            } else if !mods.shift {
                view.tool = tool;
            }
        }
    }
    if !mods.alt && !mods.shift {
        if keys.pressed(KeyCode::KeyF) || keys.pressed(KeyCode::NumpadDecimal) {
            view.focus_on_selection(editor.tab());
        }
        if keys.pressed(KeyCode::KeyG) {
            view.grid = !view.grid;
        }
        if keys.pressed(KeyCode::KeyN)
            && matches!(
                editor.tab().selection.active(),
                Some(Target::Node(_) | Target::Camera)
            )
        {
            view.toggle_panel();
        }
    }
}

fn empty_workspace(ui: &mut Ui) {
    let rect = ui.max_rect().intersect(ui.clip_rect());
    if !rect.is_positive() {
        return;
    }
    let painter = ui.painter_at(rect);
    gradient(
        &painter,
        rect,
        [
            Color32::from_rgb(15, 17, 22),
            Color32::from_rgb(6, 8, 10),
            Color32::from_rgb(17, 14, 21),
        ],
    );
    let time = ui.input(|input| input.time as f32);
    paint_stars(&painter, rect, time, StarPanel::Space);
    let art_height = (rect.height() - 65.).clamp(0., 240.);
    let art_width = (rect.width() - 48.).clamp(0., 440.);
    let art = Rect::from_center_size(
        rect.center() - egui::vec2(0., 19.),
        egui::vec2(art_width, art_height),
    );
    if art.is_positive() {
        paint_orbital(&painter, art, time);
    }
    painter.text(
        art.center_bottom() + egui::vec2(0., 12.),
        egui::Align2::CENTER_TOP,
        "Нет открытых вкладок",
        egui::FontId::proportional(23.),
        TEXT,
    );
}

fn stars(ui: &Ui, panel: StarPanel) {
    let bounds = ui.max_rect().intersect(ui.clip_rect());
    if bounds.is_positive() {
        paint_stars(
            ui.painter(),
            bounds,
            ui.input(|input| input.time as f32),
            panel,
        );
    }
}

fn footer(ui: &mut Ui, editor: &mut Editor) {
    use egui::{Align2, FontId, Sense, Stroke, pos2, vec2};

    let rect = ui.max_rect();
    let painter = ui.painter_at(rect);
    gradient(&painter, rect, theme::CHROME_STOPS);
    painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, EDGE));

    let browser = Rect::from_min_size(
        pos2(rect.left(), rect.top() + 1.),
        vec2(230., rect.height() - 1.),
    );
    let toggle = ui.interact(browser, ui.id().with("browser_toggle"), Sense::click())
        .on_hover_text("Ctrl+Space · Открыть или свернуть ассеты проекта.\nВерхний край панели можно перетаскивать.");
    toggle.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            true,
            editor.browser.visible,
            "Файловый менеджер · Ctrl+Space",
        )
    });
    if toggle.clicked() {
        editor.browser.visible = !editor.browser.visible;
    }
    if editor.browser.visible || toggle.hovered() {
        if editor.browser.visible {
            gradient(
                &painter,
                browser,
                [theme::ACTIVE, Color32::from_rgb(32, 30, 35), PANEL],
            );
        } else {
            painter.rect_filled(browser, 0., Color32::from_rgb(40, 38, 47));
        }
    }
    paint_button_fx(ui, &toggle, 1., 0.);
    let center = browser.center().y;
    let icon = Rect::from_center_size(pos2(browser.left() + 18., center), Vec2::splat(16.));
    image(Icon::Folder, theme::FOLDER).paint_at(ui, icon);
    let caption = painter.text(
        pos2(icon.right() + 8., center),
        Align2::LEFT_CENTER,
        "Файловый менеджер",
        FontId::proportional(13.),
        TEXT,
    );
    painter.text(
        pos2(caption.right() + 8., center),
        Align2::LEFT_CENTER,
        "Ctrl+Space",
        FontId::proportional(10.),
        TEXT,
    );

    let generation = Rect::from_min_size(
        pos2(browser.right() + 8., browser.top()),
        vec2(127., browser.height()),
    );
    ui.interact(
        generation,
        ui.id().with("generation_unavailable"),
        Sense::hover(),
    )
    .on_hover_text("3D-генерация пока недоступна в Astrae");
    let icon = Rect::from_center_size(pos2(generation.left() + 18., center), Vec2::splat(16.));
    image(Icon::Box, FOCUS).paint_at(ui, icon);
    painter.text(
        pos2(icon.right() + 7., center),
        Align2::LEFT_CENTER,
        "3D генерация",
        FontId::proportional(13.),
        TEXT,
    );

    let notice_right = if let Some(tab) = editor.active_scene() {
        let (state, color) = if tab.dirty() {
            ("Изменено", AMBER)
        } else {
            ("Сохранено", OK)
        };
        let status = painter.text(
            pos2(rect.right() - 8., center),
            Align2::RIGHT_CENTER,
            state,
            FontId::proportional(11.),
            color,
        );
        let dot = pos2(status.left() - 7., center);
        painter.circle_filled(dot, 2.3, color);
        dot.x - 12.
    } else {
        rect.right() - 8.
    };
    let notice = Rect::from_min_max(
        pos2(generation.right() + 8., rect.top()),
        pos2(notice_right, rect.bottom()),
    );
    if !editor.status.is_empty() && notice.is_positive() {
        painter.with_clip_rect(notice).text(
            pos2(notice.right(), center),
            Align2::RIGHT_CENTER,
            &editor.status,
            FontId::proportional(11.),
            MUTED,
        );
    }
}

fn shading_buttons(ui: &mut Ui, view: &mut View, outer: Rect) {
    egui::Area::new(egui::Id::new("shading"))
        .fixed_pos(shading_rect(outer).min)
        .movable(false)
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(Color32::from_rgb(12, 13, 17))
                .corner_radius(6.)
                .stroke(egui::Stroke::new(1.0_f32, EDGE))
                .inner_margin(2)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.;
                        for (mode, icon, hint) in [
                            (EditorShading::Wire, Icon::Globe, "Каркас"),
                            (EditorShading::Solid, Icon::Solid, "Сплошной"),
                            (EditorShading::Material, Icon::Material, "Материал"),
                            (EditorShading::Lit, Icon::Rendered, "Свет сцены"),
                        ] {
                            let response = ui.add_sized(
                                [29., 28.],
                                Button::image(image(icon, TEXT)).selected(view.shading == mode),
                            );
                            if button_fx(ui, response).on_hover_text(hint).clicked() {
                                view.shading = mode;
                            }
                        }
                    });
                });
        });
}

fn title_bar(
    ui: &mut Ui,
    editor: &mut Editor,
    view: &mut View,
    window: &Window,
    logo: egui::TextureId,
) {
    let (header, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.), egui::Sense::hover());
    let controls = Rect::from_min_max(
        header.right_top() - egui::vec2(111., 0.),
        header.right_bottom(),
    );
    let brand = Rect::from_min_size(
        header.min,
        egui::vec2(
            (controls.left() - header.left() - 65.).clamp(75., 190.),
            header.height(),
        ),
    );
    let tabs = Rect::from_min_max(
        brand.right_top() + egui::vec2(8., -3.),
        controls.left_bottom() - egui::vec2(8., 3.),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(brand)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(brand));
            ui.add(egui::Image::new((logo, Vec2::splat(30.))));
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(&editor.project).size(16.)).truncate());
                ui.add(
                    egui::Label::new(RichText::new("РЕДАКТОР СЦЕН").size(9.).color(MUTED))
                        .truncate(),
                );
            });
        },
    );
    title_drag(ui, brand, window, "brand_drag");
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(tabs)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(tabs.expand2(egui::vec2(0., 4.))));
            let tabs_content = egui::ScrollArea::horizontal()
                .id_salt("tabs")
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                .scroll_source(ScrollSource::MOUSE_WHEEL)
                .show(ui, |ui| {
                    let mut close = None;
                    let mut action = None;
                    let mut activate = None;
                    if editor.tabs.is_empty() {
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(150., 30.), egui::Sense::click());
                        theme::label(ui, rect, "Нет открытых вкладок", 12., MUTED);
                        if let Some(command) = scene_menu(&response, false) {
                            action = Some((editor.active, command));
                        }
                    }
                    for (i, tab) in editor.tabs.iter().enumerate() {
                        let (open, dismiss) = scene_tab(ui, tab, editor.active == i);
                        if let Some(command) = scene_menu(&open, !tab.is_model) {
                            action = Some((i, command));
                        }
                        if open.clicked() {
                            activate = Some(i);
                        }
                        if dismiss.clicked()
                            || open.clicked_by(egui::PointerButton::Middle)
                            || dismiss.clicked_by(egui::PointerButton::Middle)
                        {
                            close = Some(i);
                        }
                    }
                    if let Some(index) = close {
                        if index == editor.active || editor.tabs[index].dirty() {
                            view.finish_editing(editor);
                        }
                        editor.ask_close(index);
                    } else if let Some((index, action)) = action {
                        view.finish_editing(editor);
                        action.apply(editor, index);
                    } else if let Some(index) = activate {
                        editor.activate(index);
                    }
                    ui.min_rect().right()
                });
            let end = tabs_content.inner + 4.;
            if end < tabs.right() {
                title_drag(
                    ui,
                    Rect::from_min_max(egui::pos2(end, tabs.top()), tabs.max),
                    window,
                    "tabs_drag",
                );
            }
        },
    );
    ui.painter().vline(
        controls.left(),
        (controls.top() + 3.)..=(controls.bottom() - 3.),
        egui::Stroke::new(1.0_f32, EDGE),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(controls)
            .layout(Layout::right_to_left(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            if flat_icon(ui, Icon::Close, 14., [34., 30.], "Закрыть окно").clicked() {
                view.finish_editing(editor);
                editor.request_exit();
            }
            let (glyph, hint) = if window.is_maximized() {
                (Icon::Copy, "Восстановить окно")
            } else {
                (Icon::Maximize, "Развернуть окно")
            };
            if flat_icon(ui, glyph, 14., [34., 30.], hint).clicked() {
                window.set_maximized(!window.is_maximized());
            }
            if flat_icon(ui, Icon::Minimize, 14., [34., 30.], "Свернуть окно").clicked()
            {
                window.set_minimized(true);
            }
        },
    );
}

pub(crate) fn scene_tab(ui: &mut Ui, tab: &Tab, active: bool) -> (egui::Response, egui::Response) {
    let dirty = tab.dirty();
    ui.push_id(tab.id, |ui| {
        Frame::new()
            .corner_radius(10.)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .stroke(egui::Stroke::new(
                1.0_f32,
                if active {
                    GOLD.gamma_multiply(0.7)
                } else {
                    EDGE
                },
            ))
            .fill(if active {
                Color32::from_rgb(42, 35, 32)
            } else {
                PANEL
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let name = &tab.document.name;
                    let font = egui::FontId::proportional(13.);
                    let width = ui
                        .fonts_mut(|fonts| fonts.layout_no_wrap(name.clone(), font, TEXT).size().x);
                    let (rect, open) = ui.allocate_exact_size(
                        egui::vec2((width + 31.).clamp(120., 240.), 26.),
                        egui::Sense::click(),
                    );
                    control_surface(ui, &open, false, 6., 1.);
                    let tile = Rect::from_center_size(
                        egui::pos2(rect.left() + 13., rect.center().y),
                        Vec2::splat(20.),
                    );
                    ui.painter().rect(
                        tile,
                        5.,
                        theme::ACTIVE,
                        egui::Stroke::new(1.0_f32, EDGE),
                        egui::StrokeKind::Inside,
                    );
                    image(if tab.is_model { Icon::Box } else { Icon::Layer }, FOCUS)
                        .paint_at(ui, tile.shrink(3.));
                    theme::label(
                        ui,
                        Rect::from_min_max(rect.min + egui::vec2(29., 0.), rect.max),
                        name,
                        13.,
                        if active { TEXT } else { MUTED },
                    );
                    open.widget_info(|| {
                        let label = if dirty {
                            format!("{name} · есть несохранённые изменения")
                        } else {
                            name.clone()
                        };
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Button,
                            open.enabled(),
                            active,
                            label,
                        )
                    });

                    let (close_rect, close) =
                        ui.allocate_exact_size(egui::vec2(24., 26.), egui::Sense::click());
                    if !dirty || open.hovered() || close.hovered() || close.has_focus() {
                        control_surface(ui, &close, false, 6., 1.);
                        let tint = if close.hovered() || close.has_focus() {
                            TEXT
                        } else {
                            MUTED
                        };
                        image(Icon::Close, tint).paint_at(
                            ui,
                            Rect::from_center_size(close_rect.center(), Vec2::splat(12.)),
                        );
                    } else {
                        ui.painter_at(close_rect)
                            .circle_filled(close_rect.center(), 2.5, FOCUS);
                    }
                    close.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            close.enabled(),
                            format!("Закрыть вкладку «{name}»"),
                        )
                    });
                    (open, close.on_hover_text("Закрыть вкладку"))
                })
                .inner
            })
            .inner
    })
    .inner
}

enum SceneAction {
    New,
    Save,
    SaveAs,
    Undo,
    Redo,
    Import,
}

impl SceneAction {
    fn apply(self, editor: &mut Editor, index: usize) {
        match self {
            Self::New => editor.create(),
            Self::Save | Self::SaveAs => {
                let result = editor.begin_save(index, matches!(self, Self::SaveAs));
                editor.report(result);
            }
            Self::Undo => editor.tabs[index].undo(),
            Self::Redo => editor.tabs[index].redo(),
            Self::Import => editor.dialog = Some(Dialog::Import(String::new())),
        }
    }
}

fn scene_menu(response: &egui::Response, has_scene: bool) -> Option<SceneAction> {
    theme::context_menu(response)
        .show(|ui| {
            let mut action = None;
            for (command, icon, label, shortcut) in [
                (SceneAction::New, Icon::Layer, "Новая сцена", "Ctrl+N"),
                (SceneAction::Save, Icon::File, "Сохранить", "Ctrl+S"),
                (SceneAction::SaveAs, Icon::Copy, "Сохранить как…", ""),
                (SceneAction::Undo, Icon::Back, "Отменить", "Ctrl+Z"),
                (SceneAction::Redo, Icon::Forward, "Повторить", "Ctrl+Y"),
                (SceneAction::Import, Icon::Open, "Импорт из Bevy…", ""),
            ] {
                if !has_scene && !matches!(command, SceneAction::New | SceneAction::Import) {
                    continue;
                }
                if theme::menu_item(ui, icon, label, shortcut) {
                    action = Some(command);
                }
            }
            action
        })
        .and_then(|popup| popup.inner)
}

fn title_drag(ui: &Ui, rect: Rect, window: &Window, salt: &str) {
    let drag = ui.interact(rect, ui.id().with(salt), egui::Sense::click_and_drag());
    if drag.drag_started() {
        let _ = window.drag_window();
    }
    if drag.double_clicked() {
        window.set_maximized(!window.is_maximized());
    }
}

fn toolbar(ui: &mut Ui, top: f32, editor: &mut Editor, view: &mut View) {
    let rect = Rect::from_min_size(
        egui::pos2(ui.max_rect().left(), top),
        egui::vec2(ui.available_width(), 37.),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            let has_scene = editor.active_scene().is_some();
            Frame::new()
                .fill(Color32::from_rgb(26, 27, 34))
                .stroke(egui::Stroke::new(1.0_f32, EDGE))
                .corner_radius(7.)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if !has_scene {
                            ui.disable();
                        }
                        ui.spacing_mut().item_spacing.x = 0.;
                        for (index, (tool, icon, tip)) in [
                            (Tool::Select, Icon::Cursor, "Выделение · Q"),
                            (Tool::Move, Icon::Move, "Двигать · W"),
                            (Tool::Rotate, Icon::Rotate, "Поворот · E"),
                            (Tool::Scale, Icon::Scale, "Масштаб · R"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if index > 0 {
                                let (border, _) = ui
                                    .allocate_exact_size(egui::vec2(1., 29.), egui::Sense::hover());
                                ui.painter().vline(
                                    border.center().x,
                                    border.y_range(),
                                    egui::Stroke::new(1.0_f32, EDGE),
                                );
                            }
                            let active = view.tool == tool;
                            let color = if active {
                                Color32::from_rgb(25, 19, 14)
                            } else {
                                MUTED
                            };
                            let mut button = Button::image(
                                image(icon, color).fit_to_exact_size(Vec2::splat(18.)),
                            )
                            .corner_radius(2.);
                            button = if active {
                                button.fill(GOLD)
                            } else {
                                button.frame_when_inactive(false)
                            };
                            let response = ui.add_sized([30., 29.], button);
                            if button_fx(ui, response).on_hover_text(tip).clicked() {
                                view.tool = tool;
                            }
                        }
                    });
                });
            Frame::new()
                .fill(theme::WELL)
                .stroke(egui::Stroke::new(1.0_f32, EDGE))
                .corner_radius(9.)
                .inner_margin(3)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if !has_scene {
                            ui.disable();
                        }
                        ui.spacing_mut().item_spacing.x = 2.;
                        if toolbar_toggle(ui, Icon::Box, view.local_space, "Локальное пространство")
                        {
                            view.local_space = !view.local_space;
                        }
                        if toolbar_toggle(
                            ui,
                            Icon::Magnet,
                            view.snap,
                            "Привязка · 0,25 ед. / 15° / 0,1",
                        ) {
                            view.snap = !view.snap;
                        }
                    });
                });
            if !has_scene && editor.play.is_none() {
                ui.label(
                    RichText::new("Откройте сцену в файловом менеджере")
                        .size(12.)
                        .color(MUTED),
                );
                return;
            }
            let (glyph, label) = if editor.play.is_some() {
                (Icon::Stop, "Остановить")
            } else {
                (Icon::Play, "Запустить")
            };
            let galley = ui.painter().layout_no_wrap(
                label.to_owned(),
                egui::FontId::proportional(13.),
                TEXT,
            );
            let (rect, play) = ui
                .allocate_exact_size(egui::vec2(galley.size().x + 45., 29.), egui::Sense::click());
            control_surface(ui, &play, false, 6., 1.);
            image(glyph, Color32::from_rgb(115, 219, 102)).paint_at(
                ui,
                Rect::from_center_size(
                    egui::pos2(rect.left() + 19., rect.center().y),
                    Vec2::splat(16.),
                ),
            );
            ui.painter_at(rect).galley(
                egui::pos2(rect.left() + 34., rect.center().y - galley.size().y * 0.5),
                galley,
                TEXT,
            );
            play.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, play.enabled(), label)
            });
            if play.on_hover_text("F5").clicked() {
                let result = editor.toggle_play();
                editor.report(result);
            }
        },
    );
}

fn toolbar_toggle(ui: &mut Ui, icon: Icon, active: bool, hint: &str) -> bool {
    let response = ui.add_sized(
        [30., 29.],
        Button::image(image(icon, if active { GOLD } else { TEXT }))
            .frame_when_inactive(false)
            .selected(active),
    );
    button_fx(ui, response).on_hover_text(hint).clicked()
}

fn dialogs(ctx: &egui::Context, editor: &mut Editor) {
    let Some(mut dialog) = editor.dialog.take() else {
        return;
    };
    let keep = match &mut dialog {
        Dialog::Folder { name, focus, error } => {
            Some(folder_dialog(ctx, editor, name, focus, error))
        }
        Dialog::ConfirmClose {
            request,
            focus,
            error,
        } => Some(close_dialog(ctx, editor, *request, focus, error)),
        Dialog::Save {
            tab,
            path,
            after,
            focus,
            error,
        } => Some(save_dialog(ctx, editor, *tab, path, *after, focus, error)),
        _ => None,
    };
    if let Some(keep) = keep {
        if keep && editor.dialog.is_none() {
            editor.dialog = Some(dialog);
        }
        return;
    }
    let title = match dialog {
        Dialog::Save { .. } | Dialog::ConfirmClose { .. } | Dialog::Folder { .. } => unreachable!(),
        Dialog::Move { .. } => "Переименование / перенос",
        Dialog::Import(_) => "Импорт из Bevy",
        Dialog::Report(_) => "Результат импорта",
        Dialog::Rename { .. } => "Переименовать объект",
    };
    let mut keep = true;
    let mut open = !ctx.input(|input| input.key_pressed(egui::Key::Escape));
    egui::Window::new(title)
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0., 0.])
        .default_width(420.)
        .frame(chrome(PANEL).inner_margin(12).corner_radius(10.))
        .show(ctx, |ui| {
            let mut result = Ok(());
            match &mut dialog {
                Dialog::Save { .. } | Dialog::ConfirmClose { .. } | Dialog::Folder { .. } => {
                    unreachable!()
                }
                Dialog::Move { old, path } => {
                    ui.label("Новый путь внутри assets");
                    ui.text_edit_singleline(path);
                    if theme::action(ui, "Применить") {
                        result = editor.move_file(old, Path::new(path.trim()));
                        keep = result.is_err();
                    }
                }
                Dialog::Import(path) => {
                    ui.label("Полный путь к сцене Bevy");
                    ui.text_edit_singleline(path);
                    if theme::action(ui, "Импортировать копию") {
                        result = editor.import(Path::new(path.trim()));
                        keep = result.is_err();
                    }
                }
                Dialog::Rename {
                    tab,
                    node,
                    name,
                    focus,
                } => {
                    let field = ui.text_edit_singleline(name);
                    if std::mem::take(focus) {
                        field.request_focus();
                    }
                    let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if (theme::action(ui, "Переименовать") || enter) && !name.trim().is_empty()
                    {
                        if let Some(tab) = editor.tabs.iter_mut().find(|item| item.id == *tab) {
                            let before = tab.document.clone();
                            if let Some(node) =
                                tab.document.nodes.iter_mut().find(|item| item.id == *node)
                            {
                                node.name = name.trim().to_owned();
                            }
                            tab.checkpoint(before);
                        }
                        keep = false;
                    }
                }
                Dialog::Report(warnings) => {
                    egui::ScrollArea::vertical()
                        .max_height(380.)
                        .show(ui, |ui| {
                            for warning in warnings {
                                ui.label(warning.as_str());
                            }
                        });
                }
            }
            if let Err(error) = result {
                ui.label(RichText::new(format!("{error:#}")).color(ERROR));
                editor.status = format!("{error:#}");
            }
            if theme::action(ui, "Закрыть") {
                keep = false;
            }
        });
    if keep && open && editor.dialog.is_none() {
        editor.dialog = Some(dialog);
    }
}

fn scene_modal<R>(
    ctx: &egui::Context,
    key: &str,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::ModalResponse<R> {
    let id = egui::Id::new(key);
    let width = (ctx.content_rect().width() * 0.9).min(480.);
    egui::Modal::new(id)
        .area(
            egui::Modal::default_area(id)
                .default_width(width)
                .fade_in(false),
        )
        .frame(chrome(PANEL).inner_margin(24).corner_radius(12.))
        .backdrop_color(Color32::from_black_alpha(166))
        .show(ctx, |ui| {
            ui.set_width((width - 48.).max(0.));
            ui.spacing_mut().item_spacing.y = 16.;
            contents(ui)
        })
}

fn modal_key<R>(
    ctx: &egui::Context,
    modal: &egui::ModalResponse<R>,
    modifiers: egui::Modifiers,
    key: egui::Key,
) -> bool {
    modal.is_top_modal
        && !modal.any_popup_open
        && ctx.input_mut(|input| input.consume_key(modifiers, key))
}

fn close_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    request: CloseRequest,
    focus: &mut bool,
    error: &mut Option<String>,
) -> bool {
    let Some(index) = editor.tab_index(request.tab()) else {
        editor.cancel_close();
        return false;
    };
    let name = &editor.tabs[index].document.name;
    let destination = match request {
        CloseRequest::Tab(_) => "закрытием вкладки",
        CloseRequest::Exit(_) => "закрытием редактора",
    };
    let modal =
        scene_modal(ctx, "confirm_scene_close", |ui| {
            ui.label(RichText::new("Сохранить изменения?").size(21.));
            ui.label(RichText::new(format!(
            "В сцене «{name}» есть несохранённые изменения. Сохранить их перед {destination}?"
        )).size(14.));
            if let Some(error) = error.as_deref() {
                ui.label(RichText::new(error).size(12.).color(AMBER));
            }
            ui.with_layout(
                Layout::right_to_left(Align::Center).with_main_wrap(true),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let save = dialog_button(ui, "Сохранить", true);
                    let discard = dialog_button(ui, "Не сохранять", false);
                    let cancel = dialog_button(ui, "Отмена", false);
                    if *focus && !ui.is_sizing_pass() {
                        cancel.request_focus();
                        *focus = false;
                    }
                    (save.clicked(), discard.clicked(), cancel.clicked())
                },
            )
            .inner
        });
    let (save, discard, cancel) = modal.inner;
    if cancel || modal_key(ctx, &modal, egui::Modifiers::NONE, egui::Key::Escape) {
        editor.cancel_close();
        false
    } else if save || modal_key(ctx, &modal, egui::Modifiers::CTRL, egui::Key::S) {
        match editor.save_before_close(request) {
            Ok(()) => false,
            Err(failure) => {
                *error = Some(format!("{failure:#}"));
                true
            }
        }
    } else if discard {
        editor.continue_close(request);
        false
    } else {
        true
    }
}

fn save_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    tab: u64,
    path: &mut String,
    after: Option<CloseRequest>,
    focus: &mut bool,
    error: &mut Option<String>,
) -> bool {
    let modal = scene_modal(ctx, "save_scene_path", |ui| {
        ui.label(RichText::new("Сохранение сцены").size(21.));
        let caption = ui.label(
            RichText::new("Путь сцены внутри assets")
                .size(12.)
                .color(MUTED),
        );
        let mut field = egui::TextEdit::singleline(path)
            .id(egui::Id::new("save_scene_path_field"))
            .desired_width(f32::INFINITY)
            .show(ui);
        let response = (*field.response).clone().labelled_by(caption.id);
        if *focus && !ui.is_sizing_pass() {
            use egui::text::{CCursor, CCursorRange};
            response.request_focus();
            field.state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(0),
                CCursor::new(path.chars().count()),
            )));
            field.state.store(ctx, response.id);
            *focus = false;
        }
        if response.changed() {
            *error = None;
        }
        if let Some(error) = error.as_deref() {
            ui.label(RichText::new(error).size(12.).color(AMBER));
        }
        let enter = response.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter));
        ui.with_layout(
            Layout::right_to_left(Align::Center).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let save = dialog_button(ui, "Сохранить", true).clicked();
                let cancel = dialog_button(ui, "Отмена", false).clicked();
                (save || enter, cancel)
            },
        )
        .inner
    });
    let (save, cancel) = modal.inner;
    if cancel || modal_key(ctx, &modal, egui::Modifiers::NONE, egui::Key::Escape) {
        editor.cancel_close();
        false
    } else if save || modal_key(ctx, &modal, egui::Modifiers::CTRL, egui::Key::S) {
        match editor.complete_save(tab, path.trim().into(), after) {
            Ok(()) => false,
            Err(failure) => {
                *error = Some(format!("{failure:#}"));
                true
            }
        }
    } else {
        true
    }
}

fn folder_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    name: &mut String,
    focus: &mut bool,
    error: &mut Option<String>,
) -> bool {
    let id = egui::Id::new("create_folder");
    let width = (ctx.content_rect().width() * 0.9).min(440.);
    let modal = egui::Modal::new(id)
        .area(
            egui::Modal::default_area(id)
                .default_width(width)
                .fade_in(false),
        )
        .frame(chrome(PANEL).inner_margin(22).corner_radius(12.))
        .backdrop_color(Color32::from_black_alpha(166))
        .show(ctx, |ui| {
            ui.set_width((width - 46.).max(0.));
            ui.spacing_mut().item_spacing.y = 13.;
            ui.label(RichText::new("Создать папку").size(21.));
            let location = crate::browser_ui::asset_location(&editor.browser.folder);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("В папке: {location}"))
                        .size(12.)
                        .color(MUTED),
                )
                .truncate(),
            );
            let field = ui
                .vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.;
                    let caption = ui.label(RichText::new("Название папки").size(12.).color(MUTED));
                    ui.visuals_mut().widgets.inactive.corner_radius = egui::CornerRadius::same(6);
                    ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, EDGE);
                    let mut field = egui::TextEdit::singleline(name)
                        .id(id.with("name"))
                        .font(egui::FontId::proportional(14.))
                        .margin(egui::Margin::symmetric(9, 10))
                        .desired_width(f32::INFINITY)
                        .show(ui);
                    let response = (*field.response).clone().labelled_by(caption.id);
                    if *focus && !ui.is_sizing_pass() {
                        use egui::text::{CCursor, CCursorRange};
                        field.response.request_focus();
                        field.state.cursor.set_char_range(Some(CCursorRange::two(
                            CCursor::new(0),
                            CCursor::new(name.chars().count()),
                        )));
                        field.state.store(ctx, field.response.id);
                        *focus = false;
                        ctx.request_repaint();
                    }
                    response
                })
                .inner;
            if field.changed() {
                *error = None;
            }
            if let Some(error) = error.as_deref() {
                ui.label(RichText::new(error).size(12.).color(ERROR));
            }
            let enter =
                field.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let create = dialog_button(ui, "Создать", true).clicked();
                let cancel = dialog_button(ui, "Отмена", false).clicked();
                (create || enter, cancel)
            })
            .inner
        });
    let (create, cancel) = modal.inner;
    if cancel || modal.should_close() {
        return false;
    }
    if create {
        let result = (|| {
            let name = Path::new(name.trim());
            anyhow::ensure!(
                matches!(
                    name.components().next(),
                    Some(std::path::Component::Normal(_))
                ) && name.file_name() == Some(name.as_os_str()),
                "Укажите название одной папки"
            );
            let path = editor.browser.folder.join(name);
            let destination = files::destination(&editor.root, &path)?;
            std::fs::create_dir(destination).map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    anyhow::anyhow!("Файл или папка с таким названием уже существует")
                } else {
                    anyhow::anyhow!("Не удалось создать папку: {error}")
                }
            })
        })();
        match result {
            Ok(()) => {
                let result = editor.refresh();
                editor.report(result);
                return false;
            }
            Err(failure) => {
                *error = Some(format!("{failure:#}"));
                modal
                    .response
                    .ctx
                    .memory_mut(|memory| memory.request_focus(id.with("name")));
            }
        }
    }
    true
}

fn dialog_button(ui: &mut Ui, label: &str, primary: bool) -> egui::Response {
    let font = egui::FontId::proportional(13.);
    let width = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(label.into(), font.clone(), TEXT)
            .size()
            .x
    });
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2((width + 26.).max(88.), 34.),
        egui::Sense::click(),
    );
    let painter = ui.painter_at(rect);
    let color = if primary {
        let accent = if response.hovered() { FOCUS } else { GOLD };
        painter.rect_filled(rect, 6., accent);
        paint_button_fx(ui, &response, 0.6, 6.);
        theme::WELL
    } else {
        control_surface(ui, &response, false, 6., 1.);
        TEXT
    };
    if !primary || response.has_focus() {
        painter.rect_stroke(
            rect,
            6.,
            egui::Stroke::new(1.0_f32, if response.has_focus() { FOCUS } else { EDGE }),
            egui::StrokeKind::Inside,
        );
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.),
        color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    response
}
