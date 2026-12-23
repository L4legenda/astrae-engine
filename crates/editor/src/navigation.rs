use std::{collections::HashSet, ops::Range};

use astrae_assets::Camera;
use egui::{
    Color32, Event, FontId, MouseWheelUnit, Painter, PointerButton, Pos2, Rect, Stroke, Vec2, pos2,
    vec2,
};
use glam::{Mat4, Vec3, Vec4};
use winit::{
    event::{MouseButton, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
};

use crate::{
    editor::Tab,
    selection::{Selection, Target},
    theme,
};

pub const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
pub const ASPECT: f32 = 16. / 9.;
const FREE_FOV: f32 = 58.;

#[derive(Default)]
pub struct SceneInput {
    held: HashSet<KeyCode>,
    pressed: HashSet<KeyCode>,
    cursor: Option<winit::dpi::PhysicalPosition<f64>>,
    right_down: bool,
    motion: Vec2,
}

impl SceneInput {
    pub(crate) fn inject(&mut self, key: egui::Key, down: bool) {
        use KeyCode::*;
        let code = match key {
            egui::Key::W => KeyW,
            egui::Key::A => KeyA,
            egui::Key::S => KeyS,
            egui::Key::D => KeyD,
            egui::Key::E => KeyE,
            egui::Key::Q => KeyQ,
            egui::Key::F => KeyF,
            egui::Key::G => KeyG,
            egui::Key::N => KeyN,
            egui::Key::Period => NumpadDecimal,
            _ => return,
        };
        if down {
            self.pressed.insert(code);
            self.held.insert(code);
        } else {
            self.held.remove(&code);
        }
    }

    pub fn event(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::Focused(false) => *self = Self::default(),
            WindowEvent::MouseInput {
                button: MouseButton::Right,
                state,
                ..
            } => {
                self.right_down = state.is_pressed();
                self.motion = Vec2::ZERO;
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(previous) = self.cursor.replace(*position)
                    && self.right_down
                {
                    self.motion += vec2(
                        (position.x - previous.x) as f32,
                        (position.y - previous.y) as f32,
                    );
                }
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } if !is_synthetic && let PhysicalKey::Code(key) = event.physical_key => {
                if event.state.is_pressed() {
                    self.held.insert(key);
                    if !event.repeat {
                        self.pressed.insert(key);
                    }
                } else {
                    self.held.remove(&key);
                }
            }
            _ => {}
        }
    }

    pub fn pressed(&self, key: KeyCode) -> bool {
        self.pressed.contains(&key)
    }

    pub fn motion(&mut self, delta: Vec2) {
        self.motion += delta;
    }

    pub fn end_frame(&mut self) {
        self.motion = Vec2::ZERO;
        self.pressed.clear();
    }
}

pub struct Pointer {
    pub pos: Option<Pos2>,
    pub modifiers: egui::Modifiers,
    pub focused: bool,
    pub escape: bool,
    pub pressed: [bool; 3],
    pub released: [bool; 3],
    pub down: [bool; 3],
    pub delta: Vec2,
    pub wheel: f32,
    pub right_press: Option<Pos2>,
    pub dt: f32,
}

const BUTTONS: [PointerButton; 3] = [
    PointerButton::Primary,
    PointerButton::Secondary,
    PointerButton::Middle,
];

impl Pointer {
    pub fn read(ui: &egui::Ui) -> Self {
        ui.input(|input| Self {
            pos: input.pointer.interact_pos(),
            modifiers: input.modifiers,
            focused: input.focused,
            escape: input.key_pressed(egui::Key::Escape),
            pressed: BUTTONS.map(|button| input.pointer.button_pressed(button)),
            released: BUTTONS.map(|button| input.pointer.button_released(button)),
            down: BUTTONS.map(|button| input.pointer.button_down(button)),
            delta: input.pointer.delta(),
            right_press: input.events.iter().rev().find_map(|event| match event {
                Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: true,
                    ..
                } => Some(*pos),
                _ => None,
            }),
            wheel: input
                .events
                .iter()
                .filter_map(|event| match event {
                    Event::MouseWheel { unit, delta, .. } => Some(
                        delta.y
                            * match unit {
                                MouseWheelUnit::Line => 0.13,
                                MouseWheelUnit::Point => 0.002,
                                MouseWheelUnit::Page => 0.8,
                            },
                    ),
                    _ => None,
                })
                .sum(),
            dt: input.stable_dt.min(0.05),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct CameraView {
    pub pivot: Vec3,
    pub distance: f32,
    yaw: f32,
    pitch: f32,
    axis: Option<usize>,
    fov: f32,
    near: f32,
    far: f32,
}

impl Default for CameraView {
    fn default() -> Self {
        Self {
            pivot: Vec3::new(0., 0.35, 0.),
            distance: 9.,
            yaw: 0.65,
            pitch: 0.36,
            axis: None,
            fov: FREE_FOV,
            near: 0.035,
            far: 500.,
        }
    }
}

impl CameraView {
    /// Editor orbit only. Do not inject camera entities into shared actors.
    pub(crate) fn character(origin: Vec3, scale: f32) -> Self {
        Self {
            pivot: origin + Vec3::Y * (0.58 * scale),
            distance: 1.65 * scale,
            yaw: 0.16,
            pitch: 0.08,
            ..Self::default()
        }
    }

    pub fn from_camera(camera: Camera, distance: f32) -> Self {
        let mut view = Self {
            yaw: -camera.yaw_degrees.to_radians(),
            pitch: -camera.pitch_degrees.to_radians(),
            distance,
            fov: camera.fov_degrees,
            near: camera.near,
            far: camera.far,
            ..Self::default()
        };
        view.pivot = Vec3::from_array(camera.position) - view.back() * distance;
        view
    }

    pub fn write_pose(self, camera: &mut Camera) {
        camera.position = self.eye().into();
        camera.yaw_degrees = (-self.yaw.to_degrees()).rem_euclid(360.);
        camera.pitch_degrees = (-self.pitch.to_degrees()).clamp(-89., 89.);
    }

    pub fn orthographic(self) -> bool {
        self.axis.is_some()
    }

    pub fn eye(self) -> Vec3 {
        self.pivot + self.back() * self.distance
    }

    pub fn back(self) -> Vec3 {
        if let Some(axis) = self.axis {
            return axis_direction(axis);
        }
        Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.cos() * self.pitch.cos(),
        )
    }

    pub fn basis(self) -> (Vec3, Vec3) {
        let back = self.back();
        let reference_up = if self.axis == Some(1) {
            -Vec3::Z
        } else if self.axis == Some(4) {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let right = reference_up.cross(back).normalize();
        (right, back.cross(right))
    }

    pub fn matrix(self, aspect: f32) -> Mat4 {
        let half_height = self.distance * (0.5 * self.fov.to_radians()).tan();
        let projection = if self.orthographic() {
            let x = aspect * half_height;
            Mat4::orthographic_rh(-x, x, -half_height, half_height, -200., 200.)
        } else {
            Mat4::perspective_rh(self.fov.to_radians(), aspect, self.near, self.far)
        };
        projection * Mat4::look_to_rh(self.eye(), -self.back(), self.basis().1)
    }

    pub fn ray(self, rect: Rect, point: Pos2) -> (Vec3, Vec3) {
        let t = (point - rect.min) / rect.size();
        let inverse = self.matrix(aspect(rect)).inverse();
        let near = inverse.project_point3(Vec3::new(2. * t.x - 1., 1. - 2. * t.y, 0.));
        let far = inverse.project_point3(Vec3::new(2. * t.x - 1., 1. - 2. * t.y, 1.));
        (near, (far - near).normalize())
    }

    fn set_axis(&mut self, axis: usize) {
        let axis = if self.axis == Some(axis) {
            (axis + 3) % 6
        } else {
            axis
        };
        self.axis = Some(axis);
        let back = axis_direction(axis);
        self.pitch = back.y.asin();
        if back.y == 0. {
            self.yaw = back.x.atan2(back.z);
        } else {
            self.yaw = if back.y > 0. {
                0.
            } else {
                std::f32::consts::PI
            };
        }
    }

    fn orbit(&mut self, delta: Vec2) {
        self.axis = None;
        self.yaw -= delta.x * 0.006;
        self.pitch = (self.pitch + delta.y * 0.006).clamp(-1.5, 1.5);
    }

    fn fly(&mut self, delta: Vec2, input: &SceneInput, dt: f32) -> bool {
        use KeyCode::*;
        let component = |positive, negative| {
            f32::from(input.held.contains(&positive)) - f32::from(input.held.contains(&negative))
        };
        let movement = Vec3::new(
            component(KeyD, KeyA),
            component(KeyE, KeyQ),
            component(KeyW, KeyS),
        );
        if movement == Vec3::ZERO && delta == Vec2::ZERO {
            return false;
        }
        let eye = self.eye();
        self.axis = None;
        self.yaw -= delta.x * 0.004;
        self.pitch = (self.pitch + delta.y * 0.004).clamp(-1.53, 1.53);
        let back = self.back();
        let shift = input.held.contains(&ShiftLeft) || input.held.contains(&ShiftRight);
        let velocity = self.basis().0 * movement.x + Vec3::Y * movement.y - back * movement.z;
        self.pivot = eye - back * self.distance
            + velocity.normalize_or_zero() * dt * if shift { 11. } else { 4. };
        true
    }
}

pub fn aspect(rect: Rect) -> f32 {
    (rect.width() / rect.height().max(1.)).max(0.01)
}

pub fn camera_rect(rect: Rect) -> Rect {
    let width = rect.width().min(rect.height() * ASPECT);
    Rect::from_center_size(rect.center(), vec2(width, width / ASPECT))
}

fn axis_direction(axis: usize) -> Vec3 {
    AXES[axis % 3] * if axis < 3 { 1. } else { -1. }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    Fly,
    Pan,
    ModelOrbit,
}

impl Navigation {
    pub fn start(pointer: &Pointer, model: bool) -> Option<Self> {
        if !pointer.down[1] || pointer.right_press.is_none() {
            return None;
        }
        Some(if model {
            Self::ModelOrbit
        } else if pointer.modifiers.alt {
            Self::Pan
        } else {
            Self::Fly
        })
    }

    pub fn advance(self, camera: &mut CameraView, pointer: &Pointer, keys: &SceneInput) -> bool {
        if !keys.right_down {
            return false;
        }
        let delta = keys.motion;
        if self == Self::Fly {
            return camera.fly(delta, keys, pointer.dt);
        }
        if delta == Vec2::ZERO {
            return false;
        }
        match self {
            Self::ModelOrbit => camera.orbit(delta),
            Self::Pan => {
                let (right, up) = camera.basis();
                camera.pivot += (-right * delta.x + up * delta.y) * camera.distance * 0.0016;
            }
            Self::Fly => unreachable!(),
        }
        true
    }
}

pub fn zoom(view: &mut CameraView, wheel: f32) -> bool {
    let distance = (view.distance * (-wheel).exp()).clamp(0.35, 80.);
    if distance == view.distance {
        return false;
    }
    view.distance = distance;
    true
}

pub struct FocusFlight {
    start: Vec3,
    target: Vec3,
    distance: f32,
    target_distance: f32,
    elapsed: f32,
    tab: u64,
    selection: Selection,
}

impl FocusFlight {
    pub fn new(camera: CameraView, tab: &Tab) -> Self {
        let target = match tab.selection.active() {
            Some(Target::Camera) => Some(tab.document.camera.position.into()),
            Some(Target::Node(id)) => tab
                .document
                .world_poses()
                .ok()
                .and_then(|poses| poses.get(&id).map(|(matrix, _)| matrix.w_axis.truncate())),
            _ => None,
        };
        Self::to(
            camera,
            tab,
            target.unwrap_or(Vec3::ZERO),
            if target.is_some() { 3. } else { 8. },
        )
    }

    /// Fit a posed actor without changing the viewing angle or the scene camera.
    pub fn fit(
        camera: CameraView,
        tab: &Tab,
        rect: Rect,
        bounds: astrae_assets::model::MeshBounds,
    ) -> Self {
        let (right, up) = camera.basis();
        let half = (bounds.max - bounds.min) * 0.5;
        let extent = up.abs().dot(half).max(right.abs().dot(half) / aspect(rect));
        let depth = if camera.orthographic() {
            0.
        } else {
            camera.back().abs().dot(half)
        };
        let distance = depth + 1.2 * extent / (camera.fov.to_radians() * 0.5).tan();
        Self::to(camera, tab, bounds.min + half, distance.clamp(0.35, 80.))
    }

    fn to(camera: CameraView, tab: &Tab, target: Vec3, target_distance: f32) -> Self {
        Self {
            start: camera.pivot,
            target,
            distance: camera.distance,
            target_distance,
            elapsed: 0.,
            tab: tab.id,
            selection: tab.selection.clone(),
        }
    }

    pub fn advance(&mut self, camera: &mut CameraView, tab: &Tab, dt: f32) -> bool {
        if self.tab != tab.id || self.selection != tab.selection {
            return true;
        }
        self.elapsed += dt;
        let t = (self.elapsed / 0.5).min(1.);
        let ease = t * t * (3. - 2. * t);
        camera.pivot = self.start.lerp(self.target, ease);
        camera.distance = self.distance + (self.target_distance - self.distance) * ease;
        t == 1.
    }
}

const ARM: f32 = 37.;
const RADIUS: f32 = 11.;

#[derive(Default)]
pub struct Navigator {
    drag: Option<(Pos2, bool)>,
}

impl Navigator {
    pub fn cancel(&mut self) {
        self.drag = None;
    }

    pub fn rect(view: Rect, shift: f32) -> Rect {
        Rect::from_min_size(
            view.right_top() + vec2(-128. - shift, 52.),
            Vec2::splat(116.),
        )
    }

    fn tips(view: CameraView, center: Pos2) -> [(usize, Pos2, f32); 6] {
        let (right, up) = view.basis();
        let mut tips = std::array::from_fn(|index| {
            let axis = axis_direction(index);
            (
                index,
                center + vec2(axis.dot(right), -axis.dot(up)) * ARM,
                axis.dot(view.back()),
            )
        });
        tips.sort_by(|a, b| a.2.total_cmp(&b.2));
        tips
    }

    pub fn update(
        &mut self,
        view: &mut CameraView,
        rect: Rect,
        pointer: &Pointer,
        enabled: bool,
        inside: bool,
    ) -> bool {
        if !enabled || pointer.escape {
            self.drag = None;
            return false;
        }
        let Some(cursor) = pointer.pos else {
            if !pointer.down[0] {
                self.drag = None;
            }
            return self.drag.is_some();
        };
        if inside && pointer.pressed[0] {
            self.drag = Some((cursor, false));
        }
        let Some((start, was_dragged)) = self.drag else {
            return false;
        };
        let dragged = was_dragged || cursor.distance(start) > 3.;
        if pointer.down[0] && dragged {
            view.orbit(if was_dragged {
                pointer.delta
            } else {
                cursor - start
            });
            self.drag = Some((start, true));
        }
        if pointer.released[0] || !pointer.down[0] {
            if !dragged
                && inside
                && let Some((index, _, _)) = Self::tips(*view, rect.center())
                    .into_iter()
                    .rev()
                    .find(|(_, point, _)| point.distance(cursor) <= RADIUS)
            {
                view.set_axis(index);
            }
            self.drag = None;
        }
        true
    }

    pub fn paint(&self, painter: &Painter, view: CameraView, rect: Rect, hover: Option<Pos2>) {
        let center = rect.center();
        let tips = Self::tips(view, center);
        for (index, point, _) in tips.into_iter().filter(|tip| tip.0 < 3) {
            painter.line_segment(
                [center, point],
                Stroke::new(1.5_f32, theme::VIEW_AXES[index]),
            );
        }
        let highlighted = hover.and_then(|cursor| {
            tips.into_iter()
                .rev()
                .find(|(_, point, _)| point.distance(cursor) <= RADIUS)
                .map(|tip| tip.0)
        });
        for (index, point, _) in tips {
            let mut color = theme::VIEW_AXES[index % 3];
            if highlighted == Some(index) {
                color = color.lerp_to_gamma(Color32::WHITE, 0.4);
            }
            let fill = if index < 3 {
                color
            } else {
                color.gamma_multiply(0.2)
            };
            painter.circle(point, RADIUS, fill, Stroke::new(1.0_f32, color));
            if index < 3 {
                painter.text(
                    point,
                    egui::Align2::CENTER_CENTER,
                    ["X", "Y", "Z"][index],
                    FontId::proportional(13.),
                    Color32::BLACK,
                );
            }
        }
    }
}

pub(crate) fn from_clip(clip: Vec4, rect: Rect, depth: Range<f32>) -> Option<Pos2> {
    if !clip.is_finite() || clip.w <= 0. || !depth.contains(&(clip.z / clip.w)) {
        return None;
    }
    Some(pos2(
        rect.left() + (0.5 + 0.5 * clip.x / clip.w) * rect.width(),
        rect.top() + (0.5 - 0.5 * clip.y / clip.w) * rect.height(),
    ))
}

pub fn project(matrix: Mat4, rect: Rect, point: Vec3) -> Option<Pos2> {
    from_clip(matrix * point.extend(1.), rect, 0.0..1.00001)
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::{
        dpi::PhysicalPosition,
        event::{DeviceId, ElementState},
    };

    #[test]
    fn camera_motion_excludes_cursor_events_before_press_and_after_release() {
        let mut input = SceneInput::default();
        let move_cursor = |x| WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x, 100.),
        };
        let right_button = |state| WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Right,
        };

        input.event(&move_cursor(50.));
        input.event(&move_cursor(150.));
        input.event(&right_button(ElementState::Pressed));
        assert_eq!(input.motion, Vec2::ZERO);
        input.event(&move_cursor(155.));
        assert_eq!(input.motion, vec2(5., 0.));

        input.event(&right_button(ElementState::Released));
        input.event(&move_cursor(260.));
        assert_eq!(input.motion, Vec2::ZERO);

        input.event(&right_button(ElementState::Pressed));
        input.event(&WindowEvent::Focused(false));
        input.event(&move_cursor(400.));
        assert!(!input.right_down);
        assert_eq!(input.motion, Vec2::ZERO);
    }
}
