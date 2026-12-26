mod animations;
#[cfg(test)]
#[path = "../../../ai-tests/editor/browser_ui.rs"]
mod browser_tests;
mod creation;
mod dialogs;
mod empty;
mod file_dialog;
mod footer;
mod image_viewer;
mod images;
mod music;
mod narrative;
mod settings;
mod shortcuts;
#[cfg(test)]
pub(crate) use narrative::{show as story_canvas, toolbar as story_toolbar};
mod title_bar;
mod toolbar;

use empty::empty_workspace;
use footer::footer;
use shortcuts::shortcuts;
#[cfg(test)]
pub(crate) use title_bar::scene_tab;
use title_bar::title_bar;
use toolbar::{shading_buttons, toolbar};

use std::path::PathBuf;

use egui::{Frame, Rect, Ui, UiBuilder};
use winit::window::Window;

use crate::{
    browser_ui::Drawer,
    components::panel::PanelBackground,
    editor::Editor,
    effects::StarPanel,
    navigation::SceneInput,
    preview::ViewportContent,
    sidebar::Sidebar,
    theme::{self, CHROME, FOCUS, FOOT, LOGO, TOP, chrome, horizon},
    view::View,
};

pub struct Shell {
    logo: Option<egui::TextureHandle>,
    title_drag_regions: [Rect; 2],
    drawer_progress: f32,
    drawer_height: Option<f32>,
    drawer_grab_offset: Option<f32>,
    drawer: Drawer,
    images: images::Studio,
    music: music::Music,
    animations: animations::Animations,
    showing_music: bool,
    sidebar: Sidebar,
    model_view: View,
    viewing_model: Option<PathBuf>,
    viewer: image_viewer::Viewer,
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            logo: None,
            title_drag_regions: [Rect::NOTHING; 2],
            drawer_progress: 0.,
            drawer_height: None,
            drawer_grab_offset: None,
            drawer: Drawer::default(),
            images: Default::default(),
            music: music::Music::default(),
            animations: animations::Animations::default(),
            showing_music: false,
            sidebar: Sidebar::default(),
            model_view: View::model_view(),
            viewing_model: None,
            viewer: Default::default(),
        }
    }
}

impl Shell {
    pub(crate) fn for_project(editor: &Editor) -> Self {
        let mut shell = Self::default();
        if let Some(shading) = editor.shading.model {
            shell.model_view.shading = shading.into();
        }
        shell
    }

    pub fn window_moved(&mut self) {
        self.music.window_moved();
    }

    pub fn can_drag_window(&self, point: egui::Pos2) -> bool {
        self.title_drag_regions
            .iter()
            .any(|rect| rect.contains(point))
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        view: &mut View,
        preview: ViewportContent<'_>,
        window: (&Window, &mut crate::project_manager::window::Placement),
        keys: &SceneInput,
    ) {
        let (window, placement) = window;
        let ctx = ui.ctx().clone();
        theme::track_focus(&ctx);
        editor.poll_imports(&ctx);
        editor.poll_browser(&ctx);
        self.images.begin_frame(&ctx, editor);
        if editor.active_scene().is_some() {
            view.bind_tab(editor);
        }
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
        self.music.tick(&ctx, editor);
        let music_was_open = self.music.open;
        let animations_were_open = self.animations.open;
        if editor.dialog.is_none()
            && !self.sidebar.dragging_node()
            && !self.images.modal(editor)
            && !self
                .animations
                .shortcut(&ctx, editor, &mut self.music, preview.scene)
            && !self.music.keys(&ctx, editor)
        {
            shortcuts(&ctx, editor, view, keys);
        }
        egui::Panel::top("chrome")
            .frame(chrome(CHROME).inner_margin(egui::Margin::symmetric(12, 4)))
            .exact_size(
                if editor.images.active.is_some()
                    || editor.stories.active.is_some()
                    || editor.active_tab().is_some_and(|tab| tab.is_image())
                {
                    52.
                } else {
                    TOP
                },
            )
            .show(ui, |ui| {
                PanelBackground::new(theme::CHROME_STOPS)
                    .stars(StarPanel::Header)
                    .paint(ui, ui.max_rect().expand2(egui::vec2(13., 5.)));
                let rect = ui.clip_rect();
                horizon(
                    ui.painter(),
                    Rect::from_min_size(
                        rect.left_bottom() - egui::vec2(0., 1.),
                        egui::vec2(rect.width(), 1.),
                    ),
                );
                ui.spacing_mut().item_spacing.y = 3.;
                let tool_top = ui.next_widget_position().y + 38.;
                self.title_drag_regions = title_bar(ui, editor, view, window, placement, logo);
                if editor.images.active.is_none()
                    && editor.stories.active.is_none()
                    && !editor.active_tab().is_some_and(|tab| tab.is_image())
                {
                    toolbar(ui, tool_top, editor, view, &mut self.model_view);
                }
            });
        if editor.stories.active.is_some() {
            egui::Panel::top("story-tools")
                .exact_size(narrative::TOOLBAR_HEIGHT)
                .show_separator_line(false)
                .frame(Frame::NONE)
                .show(ui, |ui| narrative::toolbar(ui, ui.max_rect().top(), editor));
        }
        egui::Panel::bottom("status")
            .frame(Frame::NONE)
            .show_separator_line(false)
            .exact_size(FOOT)
            .show(ui, |ui| footer(ui, editor, self, preview.scene));
        if self.music.open || editor.browser.visible {
            self.animations.open = false;
        } else if self.animations.open {
            self.drawer_progress = 0.;
        }
        let allow_keys = editor.dialog.is_none()
            && !view.gesture_active()
            && !self.model_view.gesture_active()
            && !view.piloting()
            && !self.sidebar.dragging_node();
        let focus = self.animations.show(ui, editor, preview.scene, allow_keys);
        let drawer_rect = self.bottom_drawer(&ctx, ui.available_rect_before_wrap(), editor, view);
        if (!music_was_open && self.music.open) || (!animations_were_open && self.animations.open) {
            view.cancel_gesture(editor);
            self.model_view.cancel_gesture(editor);
        }
        if drawer_rect.is_none() || self.showing_music {
            editor.note_browser_card_rects(&[]);
        }
        editor.advance_browser_deletion(ctx.input(|input| input.time), &ctx);
        if editor.deletion.needs_frame() {
            ctx.request_repaint();
        }
        editor.sync_model_environment();
        let showing_image = editor.active_tab().is_some_and(|tab| tab.is_image());
        // The open inspector must opt in each frame, including after changing
        // tabs, filtering the inspector or collapsing the hair section.
        if let Some(tab) = editor.tabs.get_mut(editor.active) {
            tab.hair_highlight = None;
        }
        if editor.images.active.is_none()
            && editor.stories.active.is_none()
            && !editor.active_tab().is_some_and(|tab| tab.is_preview())
        {
            self.sidebar.sync_materials(editor, preview.scene);
            self.sidebar.show(ui, editor, view);
        }
        if std::mem::take(&mut editor.environments.show_rendered) {
            use crate::project_manifest::settings::Shading;
            if editor.active_tab().is_some_and(|tab| tab.is_model) {
                self.model_view.shading = Shading::Lit.into();
                editor.shading.model = Some(Shading::Lit);
            } else if editor.active_scene().is_some() {
                view.shading = Shading::Lit.into();
                editor.shading.scene = Some(Shading::Lit);
            }
        }
        if !showing_image {
            self.viewer.release();
        }
        let resizing = self.sidebar.resizing()
            || self.sidebar.dragging_node()
            || self.drawer_grab_offset.is_some();
        let viewing_model = editor
            .active_tab()
            .filter(|tab| tab.is_model)
            .and_then(|tab| tab.path.clone());
        self.viewing_model = viewing_model;
        if let Some(bounds) = focus
            && let Some(tab) = editor.active_tab()
        {
            self.render_view(editor, view).focus_on_bounds(tab, bounds);
        }
        egui::CentralPanel::default()
            .frame(Frame::NONE)
            .show(ui, |ui| {
                if editor.images.active.is_some() {
                    view.clear_interaction(editor);
                    self.images.show(ui, editor, drawer_rect);
                } else if editor.stories.active.is_some() {
                    view.clear_interaction(editor);
                    narrative::show(ui, editor);
                } else if showing_image {
                    view.clear_interaction(editor);
                    self.viewer.show(ui, editor, drawer_rect);
                } else if self.viewing_model.is_some() {
                    view.clear_interaction(editor);
                    let outer = ui.available_rect_before_wrap();
                    crate::mcp::inspect::target(ui, "scene.viewport", "viewport", outer);
                    self.model_view
                        .show(ui, editor, preview, drawer_rect, keys, resizing);
                    shading_buttons(ui, &mut self.model_view, outer, &mut editor.shading.model);
                } else if editor.active_tab().is_some() {
                    let outer = ui.available_rect_before_wrap();
                    crate::mcp::inspect::target(ui, "scene.viewport", "viewport", outer);
                    view.show(ui, editor, preview, drawer_rect, keys, resizing);
                    shading_buttons(ui, view, outer, &mut editor.shading.scene);
                } else {
                    view.clear_interaction(editor);
                    empty_workspace(ui);
                }
            });
        if ui.input(|input| {
            !input.focused || input.pointer.any_released() || input.key_pressed(egui::Key::Escape)
        }) {
            editor.dragged_model = None;
        }
        dialogs::show(&ctx, editor, view);
    }

    pub(crate) fn poll_animations(
        &mut self,
        editor: &mut Editor,
        scene: &mut crate::preview::PreviewScene,
    ) {
        scene.prune_animations(&editor.tabs);
        self.animations.poll(editor, scene);
    }

    pub(crate) fn animation_sample(&self) -> Option<crate::preview::AnimationSample> {
        self.animations.sample()
    }

    pub fn render_view<'a>(
        &'a mut self,
        editor: &Editor,
        scene_view: &'a mut View,
    ) -> &'a mut View {
        if editor.active_tab().is_some_and(|tab| tab.is_model) && self.viewing_model.is_some() {
            &mut self.model_view
        } else {
            scene_view
        }
    }

    fn bottom_drawer(
        &mut self,
        ctx: &egui::Context,
        workspace: Rect,
        editor: &mut Editor,
        view: &View,
    ) -> Option<Rect> {
        if editor.browser.visible {
            self.music.set_open(false);
        }
        let open = editor.browser.visible || self.music.open;
        if open && self.showing_music != self.music.open {
            self.drawer_grab_offset = None;
            self.showing_music = self.music.open;
        }
        let music = self.showing_music;
        let target = if open { 1. } else { 0. };
        if self.drawer_progress != target {
            let step = ctx.input(|input| input.stable_dt) / theme::DRAWER_TIME;
            let delta = target - self.drawer_progress;
            self.drawer_progress += delta.clamp(-step, step);
            ctx.request_repaint();
        }
        let progress = self.drawer_progress;
        let settled = progress == 1. && open;
        if !settled || editor.dialog.is_some() {
            self.drawer_grab_offset = None;
        }
        // Image tools, including project settings, are inside the central panel.
        let reserved = if !music {
            80.
        } else if editor.images.active.is_some()
            || editor.active_tab().is_some_and(|tab| tab.is_image())
        {
            image_viewer::TOOLBAR_HEIGHT
        } else {
            0.
        };
        let max_height = (workspace.height() - reserved).max(0.);
        if progress == 0. || max_height == 0. {
            self.drawer.suspend_thumbnails();
            return None;
        }
        let min_height = if music { 368_f32 } else { theme::DRAWER_MIN }.min(max_height);
        let height = if music {
            self.drawer.suspend_thumbnails();
            self.music
                .height
                .unwrap_or_else(|| (ctx.content_rect().height() * 0.68).clamp(448., 840.))
        } else {
            self.drawer_height
                .unwrap_or(ctx.content_rect().height() * theme::DRAWER_RATIO)
        }
        .clamp(min_height, max_height);
        let eased = progress * progress * (3. - 2. * progress);
        let visible = Rect::from_min_max(
            egui::pos2(workspace.left(), workspace.bottom() - height * eased),
            workspace.right_bottom(),
        );
        egui::Area::new(egui::Id::unique(if music {
            "music_overlay"
        } else {
            "browser_overlay"
        }))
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
            if music {
                crate::mcp::inspect::target(&drawer, "music.panel", "panel", visible);
                self.music.content(&mut drawer);
                if settled && editor.dialog.is_none() {
                    self.music.deletion_ui(ctx, editor);
                }
            } else {
                crate::mcp::inspect::target(&drawer, "browser.panel", "panel", visible);
                self.drawer.show(&mut drawer, editor, view);
            }
            if !settled || editor.dialog.is_some() {
                return;
            }
            let grip_rect =
                Rect::from_min_size(visible.min, egui::vec2(visible.width(), theme::DRAWER_GRIP));
            let grip = ui.interact(grip_rect, ui.scope_id().with("resize"), egui::Sense::drag());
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
                let next =
                    Some((workspace.bottom() - pointer.y + offset).clamp(min_height, max_height));
                if music {
                    self.music.height = next;
                } else {
                    self.drawer_height = next;
                }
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
