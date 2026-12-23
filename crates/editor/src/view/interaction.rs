use astrae_render::EditorShading;
use egui::{Color32, Rect, Stroke, Vec2, pos2};

use crate::{
    components::button::Button,
    editor::Editor,
    navigation::{self, CameraView, Navigation, Navigator, Pointer, SceneInput, aspect},
    preview::ViewportContent,
    selection::Target,
    theme,
    transform::{Gizmo, TransformDrag},
};

use super::camera::{CameraMarker, camera_card_rect, paint_camera_card, uv};
use super::{Tool, View, shading_rect};

impl View {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        preview: ViewportContent<'_>,
        drawer: Option<Rect>,
        keys: &SceneInput,
        resizing: bool,
    ) {
        let (outer, response) = ui.allocate_exact_size(
            ui.available_size().max(Vec2::splat(1.)),
            egui::Sense::click_and_drag(),
        );
        self.bind_tab(editor);
        if let Some(placement) = &mut self.placement_preview {
            placement.visible = false;
        }
        let model = editor.active_tab().is_some_and(|tab| tab.is_model);
        let tab_id = editor.tab().id;
        if std::mem::take(&mut self.toggle_pilot_next_frame) {
            self.toggle_pilot(editor);
        }
        if self.panel.switching_tab(tab_id) {
            self.panel.finish(editor);
        }
        if self.pilot.as_ref().is_some_and(|pilot| {
            pilot.tab != tab_id || editor.tab().selection.active() != Some(pilot.target)
        }) {
            self.stop_pilot(editor);
        }
        if self.drag.as_ref().is_some_and(|(id, _)| *id != tab_id) {
            self.cancel_gesture(editor);
        }
        let pointer = Pointer::read(ui);
        let overlay_enabled = pointer.focused
            && !resizing
            && editor.dialog.is_none()
            && !egui::Popup::is_any_open(ui.ctx())
            && editor.dragged_model.is_none();
        let enabled = overlay_enabled && !ui.ctx().text_edit_focused();
        if !enabled || pointer.escape {
            self.cancel_gesture(editor);
        }
        if pointer.escape && !model && editor.dialog.is_none() {
            self.stop_pilot(editor);
        }
        if let Some(pilot) = &mut self.pilot
            && pilot.before.is_none()
            && self.navigation.is_none()
            && let Some((_, camera)) = editor.tab().selected_camera()
        {
            pilot.camera = CameraView::from_camera(camera, pilot.camera.distance);
        }

        self.rect = if self.piloting() {
            navigation::camera_rect(outer)
        } else {
            outer
        };
        let panel_available = !model
            && editor.dialog.is_none()
            && !self.piloting()
            && matches!(
                editor.tab().selection.active(),
                Some(Target::Camera | Target::Node(_))
            );
        let panel_bottom = drawer.map_or(outer.bottom(), |rect| rect.top());
        let panel = self.panel.layout(ui, outer, panel_bottom, panel_available);
        let navigator = Navigator::rect(outer, panel.shift);
        let card = (!model
            && !self.piloting()
            && editor.tab().selected_camera().is_some()
            && outer.width() >= 330.
            && outer.height() >= 270.)
            .then(|| camera_card_rect(outer, drawer));
        let pilot_button = self.piloting().then(|| {
            Rect::from_min_size(
                outer.left_top() + egui::vec2(12., 12.),
                egui::vec2(176., 29.),
            )
        });
        let shading = shading_rect(outer);
        let excluded = |pos| {
            drawer.is_some_and(|rect| rect.contains(pos))
                || card.is_some_and(|rect| rect.contains(pos))
                || panel.contains(pos)
                || shading.contains(pos)
                || pilot_button.is_some_and(|rect| rect.contains(pos))
        };
        let layer_contains = |pos| {
            ui.ctx()
                .layer_id_at(pos)
                .is_none_or(|layer| layer == response.layer_id)
        };
        let in_viewport = |pos| {
            self.rect.contains(pos)
                && !excluded(pos)
                && layer_contains(pos)
                && (self.piloting() || model || !navigator.contains(pos))
        };
        let inside = pointer.pos.is_some_and(in_viewport);
        let right_press_inside = pointer.right_press.is_some_and(in_viewport);
        let can_start = enabled && inside && !pointer.escape;
        let can_orient = enabled && !model && !self.piloting() && !self.interacting();
        let over_navigator = pointer
            .pos
            .is_some_and(|pos| navigator.contains(pos) && !excluded(pos) && layer_contains(pos));
        if self.navigator.update(
            &mut self.free,
            navigator,
            &pointer,
            can_orient,
            over_navigator,
        ) {
            self.focus_flight = None;
        }

        if self.navigation.is_some() && !pointer.down[1] {
            self.finish_navigation(editor);
        }
        if enabled
            && !pointer.escape
            && right_press_inside
            && self.drag.is_none()
            && self.marquee.is_none()
            && self.navigation.is_none()
            && !pointer.modifiers.ctrl
        {
            self.navigation = Navigation::start(&pointer, model);
        }
        if model && can_start && ui.input(|i| i.key_pressed(egui::Key::F)) {
            self.reset_model_camera();
        }
        let mut camera = self.camera();
        let can_zoom = (self.navigation.is_some() || (model && can_start))
            && inside
            && pointer.right_press.is_none();
        if (can_start && pointer.pressed[0])
            || self.navigation.is_some()
            || (can_zoom && pointer.wheel != 0.)
        {
            self.focus_flight = None;
        }
        let moved = self
            .navigation
            .is_some_and(|mode| mode.advance(&mut camera, &pointer, keys));
        let zoomed =
            can_zoom && pointer.wheel != 0. && navigation::zoom(&mut camera, pointer.wheel);
        if moved || zoomed {
            if let Some(pilot) = &mut self.pilot {
                pilot.camera = camera;
                self.track_camera(editor);
                if self.navigation.is_none() {
                    self.commit_pilot(editor);
                }
            } else {
                self.free = camera;
            }
        }
        if let Some(flight) = &mut self.focus_flight
            && flight.advance(&mut self.free, editor.tab(), pointer.dt)
        {
            self.focus_flight = None;
        }

        if self.navigation.is_some() || self.focus_flight.is_some() {
            ui.ctx().request_repaint();
        }
        let camera = self.camera();
        let matrix = camera.matrix(aspect(self.rect));
        if self.piloting() {
            ui.painter_at(outer).rect_filled(outer, 0., Color32::BLACK);
        }
        let painter = ui.painter_at(self.rect);
        if let Some(texture) = preview.viewport {
            painter.image(texture, self.rect, uv(), Color32::WHITE);
        }
        editor.tab().free_view = Some(self.free);
        if let Some(error) = preview.scene.render_error() {
            let mut visible = self.rect;
            visible.max.y = visible.bottom().min(panel_bottom);
            if visible.height() >= 30. && visible.width() >= 40. {
                let mut lines = error.lines();
                let first = lines.next().unwrap_or(error);
                let summary = match lines.count() {
                    0 => first.to_owned(),
                    n => format!("{first} · ещё {n}"),
                };
                let bounds = Rect::from_min_max(
                    visible.left_bottom() + egui::vec2(12., -26.),
                    visible.right_bottom() - egui::vec2(12., 6.),
                );
                let message = egui::RichText::new(summary)
                    .size(12.)
                    .color(theme::ERROR)
                    .background_color(theme::CHROME);
                ui.place(
                    bounds,
                    egui::Label::new(message).truncate().selectable(false),
                )
                .on_hover_text(error);
            }
        }
        if model {
            return;
        }

        let rect = self.rect;
        if !self.piloting() {
            self.place_asset(ui, editor, &preview, &pointer, inside && !resizing, camera);
            let make_gizmo = |tab: &crate::editor::Tab| {
                Gizmo::new(
                    tab,
                    camera,
                    rect,
                    self.tool,
                    self.local_space,
                    preview.scene.poses_for(tab),
                )
            };
            let mut gizmo = make_gizmo(editor.tab());
            let mut hot = if can_start && self.navigation.is_none() {
                pointer.pos.and_then(|pos| gizmo.as_ref()?.hit(pos))
            } else {
                None
            };
            if can_start
                && self.navigation.is_none()
                && !pointer.modifiers.alt
                && pointer.pressed[0]
                && let Some(pos) = pointer.pos
            {
                if self.tool == Tool::Select {
                    self.marquee = Some(pos);
                } else if let (Some(handle), Some(gizmo)) = (hot, gizmo.take())
                    && let Some(drag) = TransformDrag::new(editor.tab(), gizmo, handle, pos)
                {
                    self.drag = Some((tab_id, drag));
                }
            }
            if let Some((_, drag)) = &self.drag {
                hot = Some(drag.handle);
                if let Some(pos) = pointer.pos {
                    let tab = editor.tab();
                    let (nodes, camera) =
                        drag.apply(&mut tab.document, pos, self.snap.then_some(self.steps));
                    if nodes {
                        tab.mark_scene_changed();
                    } else if camera {
                        tab.mark_document_changed();
                    }
                }
                if (pointer.released[0] || !pointer.down[0])
                    && let Some((_, drag)) = self.drag.take()
                {
                    editor.tab().checkpoint(drag.before);
                }
                gizmo = make_gizmo(editor.tab());
            }
            let tab = editor.tab();
            let camera_markers: Vec<_> = preview
                .scene
                .cameras
                .iter()
                .map(|&(id, camera)| (Target::Node(id), camera))
                .chain(
                    tab.camera_visible
                        .then_some((Target::Camera, tab.document.camera)),
                )
                .filter_map(|(target, camera)| {
                    CameraMarker::new(camera, matrix, rect).map(|marker| (target, marker))
                })
                .collect();
            let light_markers: Vec<_> = preview
                .scene
                .lights()
                .iter()
                .filter_map(|light| {
                    let point = navigation::project(matrix, rect, light.position)?;
                    rect.contains(point)
                        .then_some((Target::Node(light.id), point))
                })
                .collect();
            if let Some(start) = self.marquee
                && let Some(cursor) = pointer.pos
            {
                let allowed = Rect::from_min_max(
                    rect.min,
                    pos2(rect.right(), panel_bottom.clamp(rect.top(), rect.bottom())),
                );
                let end = cursor.clamp(allowed.min, allowed.max);
                let area = Rect::from_two_pos(start, end).intersect(allowed);
                let boxed = start.distance(end) >= 4.;
                if pointer.released[0] {
                    if boxed {
                        let mut hits = preview.scene.pick_box(matrix, rect, area);
                        hits.extend(camera_markers.iter().filter_map(|(target, marker)| {
                            marker.bounds().intersects(area).then_some(*target)
                        }));
                        hits.extend(
                            light_markers.iter().filter_map(|&(target, point)| {
                                area.contains(point).then_some(target)
                            }),
                        );
                        editor
                            .tab()
                            .select_in_viewport(hits, pointer.modifiers, false);
                    } else if inside {
                        let hit = if let Some((target, _)) = camera_markers
                            .iter()
                            .rev()
                            .find(|(_, marker)| marker.hit(cursor))
                        {
                            Some(*target)
                        } else if let Some(&(target, _)) = light_markers
                            .iter()
                            .filter(|(_, point)| point.distance_sq(cursor) <= 100.)
                            .min_by(|(_, a), (_, b)| {
                                a.distance_sq(cursor).total_cmp(&b.distance_sq(cursor))
                            })
                        {
                            Some(target)
                        } else {
                            let (origin, ray) = camera.ray(rect, cursor);
                            preview.scene.pick(origin, ray).map(Target::Node)
                        };
                        editor
                            .tab()
                            .select_in_viewport(hit, pointer.modifiers, true);
                    }
                    self.marquee = None;
                } else if boxed {
                    painter.rect(
                        area,
                        1.,
                        Color32::from_rgba_unmultiplied(15, 184, 255, 26),
                        Stroke::new(1.5_f32, Color32::from_rgb(46, 212, 255)),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            if !pointer.down[0] {
                self.marquee = None;
            }
            for (target, marker) in camera_markers {
                marker.paint(&painter, editor.tab().selection.contains(target));
            }
            for (target, point) in light_markers {
                let selected = editor.tab().selection.contains(target);
                painter.circle_filled(point, 10., Color32::from_black_alpha(160));
                crate::components::icon::paint(
                    ui,
                    theme::Icon::Lightbulb,
                    if selected { theme::FOCUS } else { theme::AMBER },
                    point,
                    15.,
                );
            }
            preview
                .scene
                .paint_selection(&painter, editor.tab(), camera, rect);
            if let Some(gizmo) = gizmo {
                gizmo.paint(&painter, hot);
            }
            self.navigator.paint(
                &painter,
                camera,
                navigator,
                pointer.pos.filter(|_| over_navigator),
            );
            self.badge(&painter, outer, camera);
            let mut local = self.local_space;
            ui.add_enabled_ui(overlay_enabled, |ui| {
                let tab = editor.tab();
                let poses = preview.scene.poses_for(tab);
                self.panel.show(ui, panel, tab, &mut local, poses);
            });
            self.local_space = local;
        }
        self.camera_card_visible =
            card.is_some_and(|card| drawer.is_none_or(|drawer| !drawer.contains_rect(card)));
        if let Some(card) = card
            && self.camera_card_visible
            && ui
                .add_enabled_ui(overlay_enabled, |ui| {
                    let tab = editor.active_scene().unwrap();
                    let name = tab
                        .selected_node()
                        .and_then(|id| tab.document.nodes.iter().find(|node| node.id == id))
                        .map_or("Главная камера", |node| node.name.as_str());
                    paint_camera_card(ui, card, preview.camera, name)
                })
                .inner
        {
            self.toggle_pilot_next_frame = true;
        }
        if let Some(button) = pilot_button
            && ui
                .add_enabled_ui(overlay_enabled, |ui| {
                    Button::overlay("Выйти из камеры · Esc")
                        .show_at(ui, button, "exit_pilot")
                        .clicked()
                })
                .inner
        {
            self.toggle_pilot_next_frame = true;
        }
    }

    fn badge(&self, painter: &egui::Painter, outer: Rect, camera: CameraView) {
        let projection = if camera.orthographic() {
            "Ортографический вид"
        } else {
            "Перспектива"
        };
        let shading = match self.shading {
            EditorShading::Lit => "Рендер",
            EditorShading::Wire => "Каркас",
            EditorShading::Solid => "Сплошной",
            EditorShading::Material => "Предпросмотр материалов",
        };
        // Keep the centre of a compact viewport clear for the character.
        // The selected shading mode is also indicated by the toolbar.
        let label = if outer.width() < 650. {
            projection.to_owned()
        } else {
            format!("{projection} · {shading}")
        };
        let galley = painter.layout_no_wrap(label, egui::FontId::proportional(12.), theme::TEXT);
        let rect = Rect::from_min_size(
            outer.left_top() + egui::vec2(12., 12.),
            egui::vec2(galley.size().x + 24., 27.),
        );
        painter.rect(
            rect,
            8.,
            theme::PANEL.gamma_multiply(0.84),
            Stroke::new(1.0_f32, theme::EDGE),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.center() - galley.size() / 2., galley, theme::TEXT);
    }
}
