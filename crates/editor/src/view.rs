use astrae_assets::authoring::Document;
use astrae_render::EditorShading;
use egui::{Pos2, Rect};
use glam::Vec3;

mod camera;
pub(crate) mod image_reference;
mod interaction;
mod placement;

use crate::{
    editor::{Editor, Tab},
    navigation::{CameraView, FocusFlight, Navigation, Navigator},
    project_manifest::settings::{SnapSteps, Viewport},
    selection::Target,
    transform::TransformDrag,
    transform_panel::TransformPanel,
};

pub use crate::navigation::project;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Move,
    Rotate,
    Scale,
}

struct Pilot {
    tab: u64,
    target: Target,
    camera: CameraView,
    before: Option<Document>,
}

pub struct View {
    pub rect: Rect,
    pub tool: Tool,
    pub grid: bool,
    pub shading: EditorShading,
    pub local_space: bool,
    pub snap: bool,
    pub steps: SnapSteps,
    free: CameraView,
    viewed_tab: Option<u64>,
    pub(crate) placement_preview: Option<placement::PlacementPreview>,
    placement_job: Option<placement::PlacementJob>,
    placement_drops: std::collections::VecDeque<(Vec3, placement::PlacementJob)>,
    pilot: Option<Pilot>,
    toggle_pilot_next_frame: bool,
    navigation: Option<Navigation>,
    navigator: Navigator,
    drag: Option<(u64, TransformDrag)>,
    marquee: Option<Pos2>,
    focus_flight: Option<FocusFlight>,
    panel: TransformPanel,
    pub camera_card_visible: bool,
}

impl Default for View {
    fn default() -> Self {
        Self::for_project(Viewport::default())
    }
}

impl View {
    pub(crate) fn for_project(settings: Viewport) -> Self {
        Self {
            rect: Rect::NOTHING,
            tool: Tool::Select,
            grid: settings.grid,
            shading: settings.shading.into(),
            local_space: settings.local_space,
            snap: settings.snap,
            steps: settings.steps,
            free: CameraView::default(),
            viewed_tab: None,
            placement_preview: None,
            placement_job: None,
            placement_drops: Default::default(),
            pilot: None,
            toggle_pilot_next_frame: false,
            navigation: None,
            navigator: Navigator::default(),
            drag: None,
            marquee: None,
            focus_flight: None,
            panel: TransformPanel::default(),
            camera_card_visible: false,
        }
    }
    /// An unrelated preference must not reset temporary toolbar choices.
    pub(crate) fn update_defaults(&mut self, old: Viewport, new: Viewport) {
        if old.grid != new.grid {
            self.grid = new.grid;
        }
        if old.shading != new.shading {
            self.shading = new.shading.into();
        }
        if old.local_space != new.local_space {
            self.local_space = new.local_space;
        }
        if old.snap != new.snap {
            self.snap = new.snap;
        }
        self.steps = new.steps;
    }

    pub(crate) fn gesture_active(&self) -> bool {
        self.drag.is_some()
            || self.marquee.is_some()
            || self.navigation.is_some()
            || self.pilot.is_some()
            || !self.placement_drops.is_empty()
    }

    pub(crate) fn set_free_camera(&mut self, camera: CameraView) {
        self.focus_flight = None;
        self.free = camera;
    }
    pub fn model_view() -> Self {
        let mut view = Self {
            grid: false,
            shading: EditorShading::Material,
            ..Self::default()
        };
        view.free.pivot = Vec3::ZERO;
        view.free.distance = 3.;
        view
    }

    pub(crate) fn reset_model_camera(&mut self) {
        self.navigation = None;
        self.set_free_camera(Self::model_view().free);
    }

    pub fn bind_tab(&mut self, editor: &mut Editor) {
        let tab = editor.active_tab().map(|tab| tab.id);
        if self.viewed_tab == tab {
            return;
        }
        self.clear_interaction(editor);
        self.viewed_tab = tab;
        self.free = editor
            .active_tab()
            .and_then(|tab| tab.free_view)
            .unwrap_or_else(|| {
                if editor.active_tab().is_some_and(|tab| tab.is_model) {
                    Self::model_view().free
                } else {
                    CameraView::default()
                }
            });
    }

    pub fn clear_interaction(&mut self, editor: &mut Editor) {
        self.toggle_pilot_next_frame = false;
        self.placement_preview = None;
        self.placement_job = None;
        self.placement_drops.clear();
        self.finish_editing(editor);
        self.stop_pilot(editor);
        self.camera_card_visible = false;
    }

    pub fn finish_editing(&mut self, editor: &mut Editor) {
        self.panel.finish(editor);
        self.cancel_gesture(editor);
    }

    pub fn cancel_gesture(&mut self, editor: &mut Editor) {
        if let Some((id, drag)) = self.drag.take()
            && let Some(tab) = editor.tabs.iter_mut().find(|tab| tab.id == id)
        {
            tab.cancel_edit(drag.before);
        }
        self.marquee = None;
        self.navigator.cancel();
        self.focus_flight = None;
        self.finish_navigation(editor);
    }

    pub fn interacting(&self) -> bool {
        self.navigation.is_some() || self.drag.is_some() || self.marquee.is_some()
    }

    fn finish_navigation(&mut self, editor: &mut Editor) {
        self.navigation = None;
        self.commit_pilot(editor);
    }

    fn commit_pilot(&mut self, editor: &mut Editor) {
        if let Some(pilot) = &mut self.pilot
            && let Some(before) = pilot.before.take()
            && let Some(tab) = editor.tabs.iter_mut().find(|tab| tab.id == pilot.tab)
        {
            tab.checkpoint(before);
        }
    }

    pub fn piloting(&self) -> bool {
        self.pilot.is_some()
    }

    pub fn toggle_pilot(&mut self, editor: &mut Editor) {
        if self.piloting() {
            self.stop_pilot(editor);
        } else if let Some((target, camera)) = editor.active_scene().and_then(Tab::selected_camera)
        {
            self.cancel_gesture(editor);
            let tab = editor.tab();
            self.pilot = Some(Pilot {
                tab: tab.id,
                target,
                camera: CameraView::from_camera(camera, 3.),
                before: None,
            });
        }
    }

    pub fn stop_pilot(&mut self, editor: &mut Editor) {
        if self.pilot.is_some() {
            self.finish_navigation(editor);
            self.pilot = None;
        }
    }

    pub fn camera(&self) -> CameraView {
        self.pilot.as_ref().map_or(self.free, |pilot| pilot.camera)
    }

    pub fn camera_from_view(&mut self, editor: &mut Editor) {
        let tab = editor.tab();
        let Some((target, mut camera)) = tab.selected_camera() else {
            return;
        };
        let before = tab.document.clone();
        self.free.write_pose(&mut camera);
        tab.write_camera(target, camera);
        tab.checkpoint(before);
    }

    pub fn placement(&self) -> Vec3 {
        self.camera().pivot
    }

    pub fn toggle_panel(&mut self) {
        self.panel.open = !self.panel.open;
    }

    pub fn focus_on_selection(&mut self, tab: &Tab) {
        if !self.piloting() {
            self.focus_flight = Some(FocusFlight::new(self.free, tab));
        }
    }

    pub(crate) fn focus_on_bounds(&mut self, tab: &Tab, bounds: astrae_assets::model::MeshBounds) {
        if !self.piloting() {
            self.focus_flight = Some(FocusFlight::fit(self.free, tab, self.rect, bounds));
        }
    }

    fn track_camera(&mut self, editor: &mut Editor) {
        if let Some(pilot) = &mut self.pilot
            && let Some((target, mut camera)) = editor.active_scene().and_then(Tab::selected_camera)
            && target == pilot.target
        {
            let tab = editor.tab();
            pilot.before.get_or_insert_with(|| tab.document.clone());
            pilot.camera.write_pose(&mut camera);
            tab.write_camera(target, camera);
            if matches!(target, Target::Node(_)) {
                tab.mark_scene_changed();
            } else {
                tab.mark_document_changed();
            }
        }
    }
}

pub fn shading_rect(outer: Rect) -> Rect {
    Rect::from_min_size(
        outer.right_top() + egui::vec2(-143., 12.),
        egui::vec2(138., 34.),
    )
}

#[cfg(test)]
mod tests {
    use egui::{Event, PointerButton, RawInput, pos2};

    use crate::{navigation::SceneInput, preview::ViewportContent};

    use super::*;
    use winit::{
        dpi::PhysicalPosition,
        event::{DeviceId, ElementState, MouseButton, WindowEvent},
    };

    #[test]
    fn each_scene_tab_retains_its_free_camera() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join("assets")).unwrap();
        let mut editor = Editor::new(project.path(), Default::default()).unwrap();
        let mut view = View::default();
        let scene = crate::preview::PreviewScene::default();
        let ctx = egui::Context::default();
        let draw = |view: &mut View, editor: &mut Editor| {
            crate::checks::ui_frame(
                &ctx,
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                    ..Default::default()
                },
                |ui| {
                    view.show(
                        ui,
                        editor,
                        ViewportContent {
                            scene: &scene,
                            viewport: None,
                            camera: None,
                            placement: None,
                        },
                        None,
                        &SceneInput::default(),
                        false,
                    );
                },
            );
        };
        draw(&mut view, &mut editor);
        let first = editor.active;
        view.free.pivot = Vec3::new(10., 1., 2.);
        draw(&mut view, &mut editor);
        editor.create();
        draw(&mut view, &mut editor);
        let second = editor.active;
        view.free.pivot = Vec3::new(-4., 3., 9.);
        draw(&mut view, &mut editor);
        editor.activate(first);
        draw(&mut view, &mut editor);
        assert_eq!(view.camera().pivot, Vec3::new(10., 1., 2.));
        editor.activate(second);
        draw(&mut view, &mut editor);
        assert_eq!(view.camera().pivot, Vec3::new(-4., 3., 9.));
    }

    #[test]
    fn viewport_camera_rotates_only_during_a_right_drag_started_inside() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join("assets")).unwrap();
        let mut editor = Editor::new(project.path(), Default::default()).unwrap();
        let mut view = View::default();
        let scene = crate::preview::PreviewScene::default();
        let mut keys = SceneInput::default();
        let ctx = egui::Context::default();
        let mut frame = |pos: Pos2, button: Option<bool>| {
            keys.event(&WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(f64::from(pos.x), f64::from(pos.y)),
            });
            let mut events = vec![Event::PointerMoved(pos)];
            if let Some(pressed) = button {
                keys.event(&WindowEvent::MouseInput {
                    device_id: DeviceId::dummy(),
                    state: if pressed {
                        ElementState::Pressed
                    } else {
                        ElementState::Released
                    },
                    button: MouseButton::Right,
                });
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                events,
                ..Default::default()
            };
            crate::checks::ui_frame(&ctx, input, |ui| {
                view.show(
                    ui,
                    &mut editor,
                    ViewportContent {
                        scene: &scene,
                        viewport: None,
                        camera: None,
                        placement: None,
                    },
                    None,
                    &keys,
                    false,
                );
            });
            keys.end_frame();
            view.camera().back()
        };

        let initial = frame(pos2(100., 150.), None);
        assert_eq!(frame(pos2(170., 160.), None), initial);
        assert_eq!(frame(pos2(-10., 175.), Some(true)), initial);
        assert_eq!(frame(pos2(190., 180.), None), initial);
        assert_eq!(frame(pos2(190., 180.), Some(false)), initial);
        assert_eq!(frame(pos2(220., 200.), Some(true)), initial);
        let rotated = frame(pos2(300., 220.), None);
        assert_ne!(rotated, initial);
        assert_eq!(frame(pos2(300., 220.), Some(false)), rotated);
        assert_eq!(frame(pos2(390., 220.), None), rotated);
    }
}
