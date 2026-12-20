use std::{collections::HashMap, f32::consts::TAU};

use astrae_assets::{
    Camera,
    authoring::{Document, Node},
};
use egui::{Color32, Painter, Pos2, Rect, Stroke, Vec2, vec2};
use glam::{EulerRot, Mat3, Mat4, Quat, Vec3};
use winit::keyboard::KeyCode;

use crate::{
    editor::Tab,
    effects::paint_handles,
    navigation::{AXES, CameraView, aspect},
    project_manifest::settings::SnapSteps,
    selection::Target,
    theme,
    view::{Tool, project},
};

pub fn rotation(degrees: [f32; 3]) -> Quat {
    let [x, y, z] = degrees.map(f32::to_radians);
    Quat::from_euler(EulerRot::XYZ, x, y, z)
}

pub fn degrees(rotation: Quat) -> [f32; 3] {
    let (x, y, z) = rotation.to_euler(EulerRot::XYZ);
    [x, y, z].map(f32::to_degrees)
}

pub fn scale(node: &Node) -> Vec3 {
    Vec3::from_array(node.axis_scale.unwrap_or([1.; 3])) * node.transform.scale
}

pub fn write_scale(node: &mut Node, scale: Vec3) {
    fn clamp(value: f32) -> f32 {
        value.signum() * value.abs().clamp(0.001, 1000.)
    }
    let scale = Vec3::new(clamp(scale.x), clamp(scale.y), clamp(scale.z));
    if scale.x > 0. && (scale - Vec3::splat(scale.x)).abs().max_element() < 1e-5 {
        node.transform.scale = scale.x;
        node.axis_scale = None;
    } else {
        node.transform.scale = 1.;
        node.axis_scale = Some(scale.into());
    }
}

// A rotated child under a nonuniform parent can have a sheared world basis.
// Recover a proper rotation while keeping the authored mirror signs.
pub fn components(matrix: Mat4, signs: Vec3) -> (Vec3, Quat) {
    let source = [
        matrix.x_axis.truncate(),
        matrix.y_axis.truncate(),
        matrix.z_axis.truncate(),
    ];
    let mut signs = signs.signum();
    if matrix.determinant().signum() != signs.element_product() {
        signs.x = -signs.x;
    }
    let x = (source[0] * signs.x).normalize();
    let z = x.cross(source[1] * signs.y).normalize();
    let y = z.cross(x);
    let rotation = Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize();
    let scale = Vec3::new(source[0].length(), source[1].length(), source[2].length()) * signs;
    (scale, rotation)
}

pub fn local_rotation(parent: Mat4, world_rotation: Quat, signs: Vec3) -> Quat {
    let mut world_signs = signs.signum();
    if parent.determinant() < 0. {
        world_signs.x = -world_signs.x;
    }
    let desired = Mat4::from_scale_rotation_translation(world_signs, world_rotation, Vec3::ZERO);
    components(parent.inverse() * desired, signs).1
}

pub fn parent_matrix(node: &Node, poses: &HashMap<u64, (Mat4, bool)>) -> Mat4 {
    node.parent
        .and_then(|id| poses.get(&id))
        .map_or(Mat4::IDENTITY, |pose| pose.0)
}

pub fn camera_rotation(camera: Camera) -> Quat {
    Quat::from_euler(
        EulerRot::YXZ,
        -camera.yaw_degrees.to_radians(),
        camera.pitch_degrees.to_radians(),
        0.,
    )
}

fn rotate_camera(camera: &mut Camera, turn: Quat) {
    let forward = turn * camera_rotation(*camera) * -Vec3::Z;
    camera.yaw_degrees = forward.x.atan2(-forward.z).to_degrees();
    camera.pitch_degrees = forward
        .y
        .clamp(-1., 1.)
        .asin()
        .to_degrees()
        .clamp(-89., 89.);
}

pub fn reset(tab: &mut Tab, key: KeyCode) {
    use KeyCode::*;
    let before = tab.document.clone();
    let ids: std::collections::HashSet<_> = tab.selection.ids().collect();
    for node in tab
        .document
        .nodes
        .iter_mut()
        .filter(|node| ids.contains(&node.id))
    {
        if matches!(key, KeyQ | KeyW) {
            node.transform.translation = [0.; 3];
        }
        if matches!(key, KeyQ | KeyE) {
            node.transform.rotation_degrees = [0.; 3];
        }
        if matches!(key, KeyQ | KeyR) {
            write_scale(node, Vec3::ONE);
        }
    }
    if tab.selection.contains(Target::Camera) {
        let original = tab.initial_camera;
        let camera = &mut tab.document.camera;
        if matches!(key, KeyQ | KeyW) {
            camera.position = original.position;
        }
        if matches!(key, KeyQ | KeyE) {
            camera.yaw_degrees = original.yaw_degrees;
            camera.pitch_degrees = original.pitch_degrees;
        }
        if key == KeyQ {
            camera.fov_degrees = original.fov_degrees;
        }
    }
    if tab.selection.contains(Target::Environment) && key == KeyQ {
        tab.document.light = Document::new(String::new()).light;
    }
    tab.checkpoint(before);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    MoveAxis(usize),
    MovePlane(usize, usize),
    MoveScreen,
    Rotate(usize),
    Scale(usize),
}

pub struct Gizmo {
    pivot: Vec3,
    axes: [Vec3; 3],
    normal: Vec3,
    center: Pos2,
    tips: [Pos2; 3],
    size: f32,
    tool: Tool,
    camera: CameraView,
    rect: Rect,
}

const COLORS: [Color32; 3] = [
    Color32::from_rgb(244, 81, 83),
    Color32::from_rgb(77, 213, 124),
    Color32::from_rgb(75, 150, 255),
];
const RING_RADIUS: f32 = 76.;
const SCREEN_RING: f32 = 88.;
const RING_SEGMENTS: usize = 96;
const EDGE_ON: f32 = 0.025;

impl Gizmo {
    pub fn new(
        tab: &Tab,
        camera: CameraView,
        rect: Rect,
        tool: Tool,
        local: bool,
        poses: Option<&std::collections::HashMap<u64, (Mat4, bool)>>,
    ) -> Option<Self> {
        if tool == Tool::Select {
            return None;
        }
        let (pivot, orientation) = match tab.selection.active()? {
            Target::Node(id) => {
                let (world, visible) = match poses {
                    Some(poses) => *poses.get(&id)?,
                    None => *tab.document.world_poses().ok()?.get(&id)?,
                };
                if !visible {
                    return None;
                }
                let node = tab.document.nodes.iter().find(|node| node.id == id)?;
                (world.w_axis.truncate(), components(world, scale(node)).1)
            }
            Target::Camera if tab.camera_visible && tool != Tool::Scale => (
                tab.document.camera.position.into(),
                camera_rotation(tab.document.camera),
            ),
            _ => return None,
        };
        let matrix = camera.matrix(aspect(rect));
        let center = project(matrix, rect, pivot)?;
        let axes = if local {
            AXES.map(|axis| orientation * axis)
        } else {
            AXES
        };
        let right = camera.basis().0;
        let unit = project(matrix, rect, pivot + right)?
            .distance(center)
            .max(0.0001);
        let size = RING_RADIUS / unit;
        let tips = axes.map(|axis| project(matrix, rect, pivot + size * axis).unwrap_or(center));
        Some(Self {
            pivot,
            axes,
            normal: camera.back(),
            center,
            tips,
            size,
            tool,
            camera,
            rect,
        })
    }

    fn plane(&self, a: usize, b: usize) -> Option<[Pos2; 4]> {
        let projection = self.camera.matrix(aspect(self.rect));
        let mut points = [Pos2::ZERO; 4];
        for (point, (u, v)) in
            points
                .iter_mut()
                .zip([(0.22, 0.22), (0.48, 0.22), (0.48, 0.48), (0.22, 0.48)])
        {
            *point = project(
                projection,
                self.rect,
                self.pivot + self.size * (self.axes[a] * u + self.axes[b] * v),
            )?;
        }
        (cross(points[1] - points[0], points[3] - points[0]).abs() > 20.).then_some(points)
    }

    fn screen_direction(&self, direction: Vec3) -> Vec2 {
        let (right, up) = self.camera.basis();
        vec2(direction.dot(right), -direction.dot(up))
    }

    fn ring_basis(&self, index: usize) -> [Vec2; 2] {
        if index == 3 {
            return [Vec2::X, -Vec2::Y];
        }
        [(index + 1) % 3, (index + 2) % 3].map(|axis| self.screen_direction(self.axes[axis]))
    }

    fn edge_on_tangent(&self, index: usize) -> Vec2 {
        self.screen_direction(self.axes[index].cross(self.normal))
            .normalized()
    }

    fn ring(&self, index: usize) -> Vec<Pos2> {
        // Project only the orientation into screen space. Perspective positions
        // the pivot, but never skews the rings or changes their radius.
        let [x, y] = self.ring_basis(index);
        if cross(x, y).abs() < EDGE_ON {
            let offset = self.edge_on_tangent(index) * RING_RADIUS;
            return vec![self.center - offset, self.center + offset];
        }
        (0..RING_SEGMENTS)
            .map(|step| {
                let (s, c) = (step as f32 * TAU / RING_SEGMENTS as f32).sin_cos();
                self.center + (x * c + y * s) * RING_RADIUS
            })
            .collect()
    }

    fn rotation_delta(&self, index: usize, from: Pos2, to: Pos2) -> f32 {
        let [x, y] = self.ring_basis(index);
        let determinant = cross(x, y);
        if determinant.abs() < EDGE_ON {
            return (to - from).dot(self.edge_on_tangent(index)) / RING_RADIUS;
        }
        // Invert the same projected basis used to draw the handle. The common
        // scale cancels when measuring the angle between the two directions.
        let in_plane = |point: Pos2| {
            let offset = point - self.center;
            vec2(cross(offset, y), cross(x, offset))
        };
        let from = in_plane(from);
        let to = in_plane(to);
        cross(from, to).atan2(from.dot(to))
    }

    pub fn hit(&self, cursor: Pos2) -> Option<Handle> {
        if self.tool == Tool::Rotate {
            let best = (0..3)
                .map(|axis| {
                    let ring = self.ring(axis);
                    let distance = ring
                        .iter()
                        .zip(ring.iter().cycle().skip(1))
                        .map(|(&a, &b)| distance_segment(cursor, a, b))
                        .fold(f32::INFINITY, f32::min);
                    (axis, distance)
                })
                .chain([(3, (cursor.distance(self.center) - SCREEN_RING).abs())])
                .min_by(|a, b| a.1.total_cmp(&b.1))?;
            return (best.1 <= 7.).then_some(Handle::Rotate(best.0));
        }
        if self.tool == Tool::Move {
            if self.center.distance(cursor) < 8. {
                return Some(Handle::MoveScreen);
            }
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                if let Some(points) = self.plane(a, b)
                    && in_quad(points, cursor)
                {
                    return Some(Handle::MovePlane(a, b));
                }
            }
        }
        let best = self
            .tips
            .iter()
            .enumerate()
            .filter(|(_, tip)| tip.distance(self.center) > 10.)
            .map(|(axis, tip)| {
                let start = self
                    .center
                    .lerp(*tip, if self.tool == Tool::Scale { 0.25 } else { 0.1 });
                (axis, distance_segment(cursor, start, *tip))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        (best.1 <= 8.).then_some(if self.tool == Tool::Scale {
            Handle::Scale(best.0)
        } else {
            Handle::MoveAxis(best.0)
        })
    }

    pub fn paint(&self, painter: &Painter, active: Option<Handle>) {
        let color = |index, handle| {
            if active == Some(handle) {
                theme::FOCUS
            } else {
                COLORS[index]
            }
        };
        if self.tool == Tool::Rotate {
            for axis in 0..3 {
                let stroke = Stroke::new(2.0_f32, color(axis, Handle::Rotate(axis)));
                let ring = self.ring(axis);
                painter.add(if ring.len() == 2 {
                    egui::Shape::line(ring, stroke)
                } else {
                    egui::Shape::closed_line(ring, stroke)
                });
            }
            painter.circle_stroke(
                self.center,
                SCREEN_RING,
                Stroke::new(
                    2.0_f32,
                    if active == Some(Handle::Rotate(3)) {
                        theme::FOCUS
                    } else {
                        theme::TEXT
                    },
                ),
            );
        } else {
            let scaled = self.tool == Tool::Scale;
            if !scaled {
                for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                    if let Some(points) = self.plane(a, b) {
                        let tint = color((3 - a - b) % 3, Handle::MovePlane(a, b));
                        painter.add(egui::Shape::convex_polygon(
                            points.to_vec(),
                            tint.gamma_multiply(0.38),
                            Stroke::new(1.0_f32, tint),
                        ));
                    }
                }
            }
            paint_handles(
                painter,
                self.center,
                self.tips,
                std::array::from_fn(|axis| {
                    color(
                        axis,
                        if scaled {
                            Handle::Scale(axis)
                        } else {
                            Handle::MoveAxis(axis)
                        },
                    )
                }),
                scaled,
            );
            if !scaled {
                painter.circle_filled(
                    self.center,
                    5.,
                    if active == Some(Handle::MoveScreen) {
                        theme::FOCUS
                    } else {
                        theme::TEXT
                    },
                );
            }
        }
    }
}

pub fn distance_segment(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let line = b - a;
    let t = ((point - a).dot(line) / line.length_sq().max(1e-5)).clamp(0., 1.);
    point.distance(a + line * t)
}

fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

fn in_quad(quad: [Pos2; 4], point: Pos2) -> bool {
    let cross =
        std::array::from_fn::<_, 4, _>(|i| cross(quad[(i + 1) % 4] - quad[i], point - quad[i]));
    cross.iter().all(|&x| x >= 0.) || cross.iter().all(|&x| x <= 0.)
}

struct NodeStart {
    index: usize,
    parent: Mat4,
    inverse: Mat4,
    world: Mat4,
}

pub struct TransformDrag {
    pub handle: Handle,
    pub before: Document,
    gizmo: Gizmo,
    start: Pos2,
    nodes: Vec<NodeStart>,
    camera: bool,
}

enum Change {
    Move(Vec3),
    Rotate(Quat),
    Scale(Vec3, f32),
}

impl TransformDrag {
    pub fn new(tab: &Tab, gizmo: Gizmo, handle: Handle, start: Pos2) -> Option<Self> {
        let roots = tab.selection.roots(&tab.document);
        let poses = tab.document.world_poses().ok()?;
        let nodes = tab
            .document
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| roots.contains(&node.id))
            .map(|(index, node)| {
                let parent = parent_matrix(node, &poses);
                NodeStart {
                    index,
                    parent,
                    inverse: parent.inverse(),
                    world: poses[&node.id].0,
                }
            })
            .collect();
        Some(Self {
            handle,
            before: tab.document.clone(),
            gizmo,
            start,
            nodes,
            camera: tab.selection.contains(Target::Camera),
        })
    }

    fn change(&self, cursor: Pos2, snap: Option<SnapSteps>) -> Change {
        let gizmo = &self.gizmo;
        let difference = cursor - self.start;
        let step = |value: f32, size: fn(SnapSteps) -> f32| {
            if let Some(steps) = snap {
                let size = size(steps);
                (value / size).round() * size
            } else {
                value
            }
        };
        let movement = |value| step(value, |s| s.movement);
        let plane_delta = |normal| -> Option<Vec3> {
            Some(self.intersection(cursor, normal)? - self.intersection(self.start, normal)?)
        };
        match self.handle {
            Handle::MoveAxis(index) => {
                let axis = gizmo.axes[index];
                let normal = axis.cross(gizmo.normal.cross(axis)).normalize_or_zero();
                let projected = gizmo.tips[index] - gizmo.center;
                let amount = plane_delta(normal).map_or_else(
                    || difference.dot(projected) / projected.length_sq().max(1.) * gizmo.size,
                    |delta| delta.dot(axis),
                );
                Change::Move(axis * movement(amount))
            }
            Handle::MovePlane(a, b) => {
                let [x, y] = [gizmo.axes[a], gizmo.axes[b]];
                let delta = plane_delta(x.cross(y)).unwrap_or(Vec3::ZERO);
                Change::Move(x * movement(delta.dot(x)) + y * movement(delta.dot(y)))
            }
            Handle::MoveScreen => {
                let (x, y) = gizmo.camera.basis();
                let delta = plane_delta(gizmo.normal).unwrap_or(Vec3::ZERO);
                Change::Move(x * movement(delta.dot(x)) + y * movement(delta.dot(y)))
            }
            Handle::Rotate(index) => {
                let axis = gizmo.axes.get(index).copied().unwrap_or(gizmo.normal);
                let angle = gizmo.rotation_delta(index, self.start, cursor);
                Change::Rotate(Quat::from_axis_angle(
                    axis,
                    step(angle, |s| s.rotation.to_radians()),
                ))
            }
            Handle::Scale(index) => {
                let projected = gizmo.tips[index] - gizmo.center;
                let factor = 1. + difference.dot(projected) / projected.length_sq().max(1.);
                Change::Scale(
                    gizmo.axes[index],
                    (1. + step(factor - 1., |s| s.scale)).clamp(0.01, 100.),
                )
            }
        }
    }

    fn intersection(&self, cursor: Pos2, normal: Vec3) -> Option<Vec3> {
        let (start, ray) = self.gizmo.camera.ray(self.gizmo.rect, cursor);
        let alignment = ray.dot(normal);
        if alignment.abs() < 0.045 {
            return None;
        }
        let distance = (self.gizmo.pivot - start).dot(normal) / alignment;
        (distance > 0.).then(|| start + ray * distance)
    }

    pub fn apply(&self, doc: &mut Document, cursor: Pos2, snap: Option<SnapSteps>) -> (bool, bool) {
        let pivot = self.gizmo.pivot;
        let change = self.change(cursor, snap);
        let mut nodes_changed = false;
        let mut camera_changed = false;
        for start in &self.nodes {
            let original = &self.before.nodes[start.index];
            let node = &mut doc.nodes[start.index];
            let previous = (node.transform, node.axis_scale);
            node.transform = original.transform;
            node.axis_scale = original.axis_scale;
            let point = start.world.w_axis.truncate();
            match change {
                Change::Move(delta) if delta != Vec3::ZERO => {
                    node.transform.translation = (Vec3::from_array(original.transform.translation)
                        + start.inverse.transform_vector3(delta))
                    .into();
                }
                Change::Rotate(turn) if turn != Quat::IDENTITY => {
                    let signs = scale(original);
                    let world_rotation = components(start.world, signs).1;
                    node.transform.rotation_degrees =
                        degrees(local_rotation(start.parent, turn * world_rotation, signs));
                    node.transform.translation = start
                        .inverse
                        .transform_point3(pivot + turn * (point - pivot))
                        .into();
                }
                Change::Scale(axis, factor) if factor != 1. => {
                    let stretch = |vector: Vec3| vector + axis * vector.dot(axis) * (factor - 1.);
                    let stretch_axis = |i: usize| stretch(start.world.col(i).truncate()).extend(0.);
                    let matrix = start.inverse
                        * Mat4::from_cols(
                            stretch_axis(0),
                            stretch_axis(1),
                            stretch_axis(2),
                            (pivot + stretch(point - pivot)).extend(1.),
                        );
                    let (scale, rotation) = components(matrix, scale(original));
                    write_scale(node, scale);
                    node.transform.rotation_degrees = degrees(rotation);
                    node.transform.translation = matrix.w_axis.truncate().into();
                }
                _ => {}
            }
            nodes_changed |= previous != (node.transform, node.axis_scale);
        }
        if self.camera {
            let mut camera = self.before.camera;
            match change {
                Change::Move(delta) => {
                    camera.position = (Vec3::from_array(camera.position) + delta).into()
                }
                Change::Rotate(turn) if turn != Quat::IDENTITY => {
                    camera.position =
                        (pivot + turn * (Vec3::from_array(camera.position) - pivot)).into();
                    rotate_camera(&mut camera, turn);
                }
                _ => {}
            }
            camera_changed = doc.camera != camera;
            doc.camera = camera;
        }
        (nodes_changed, camera_changed)
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::Editor;

    use super::*;

    #[test]
    fn rotation_gizmo_rings_are_centered_and_drags_follow_the_drawn_axes() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join("assets")).unwrap();
        let mut editor = Editor::new(project.path(), "astrae".into()).unwrap();
        let tab = editor.tab();
        let pivot = Vec3::new(2.5, 1., 1.);
        tab.insert("Object".into(), None, pivot);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1200., 420.));
        let camera = CameraView::default();
        let gizmo = Gizmo::new(tab, camera, rect, Tool::Rotate, false, None).unwrap();
        assert!(gizmo.center.distance(rect.center()) > RING_RADIUS);
        for axis in 0..3 {
            let ring = gizmo.ring(axis);
            assert_eq!(ring.len(), RING_SEGMENTS);
            for (&a, &b) in ring.iter().zip(&ring[RING_SEGMENTS / 2..]) {
                assert!(a.lerp(b, 0.5).distance(gizmo.center) < 0.001);
                assert!(a.distance(gizmo.center) <= RING_RADIUS + 0.001);
            }
            let angle = gizmo.rotation_delta(axis, ring[0], ring[RING_SEGMENTS / 4]);
            assert!((angle - TAU / 4.).abs() < 0.001);
        }
        let right = gizmo.center + Vec2::X * SCREEN_RING;
        let top = gizmo.center - Vec2::Y * SCREEN_RING;
        assert!(gizmo.hit(right) == Some(Handle::Rotate(3)));
        assert!((gizmo.rotation_delta(3, right, top) - TAU / 4.).abs() < 0.001);

        let camera = CameraView::from_camera(
            Camera {
                position: [0., 0., 9.],
                yaw_degrees: 0.,
                pitch_degrees: 0.,
                ..tab.document.camera
            },
            9.,
        );
        let gizmo = Gizmo::new(tab, camera, rect, Tool::Rotate, false, None).unwrap();
        let ring = gizmo.ring(0);
        assert_eq!(ring.len(), 2);
        let from = gizmo.center + Vec2::Y * 40.;
        let to = from + Vec2::Y * 20.;
        assert!(gizmo.hit(from) == Some(Handle::Rotate(0)));
        let drag = TransformDrag::new(tab, gizmo, Handle::Rotate(0), from).unwrap();
        let mut document = tab.document.clone();
        drag.apply(&mut document, to, Some(SnapSteps::default()));
        let transform = document.nodes[0].transform;
        assert!((transform.rotation_degrees[0] - 15.).abs() < 0.001);
        assert_eq!(transform.translation, pivot.to_array());
        let custom = SnapSteps {
            rotation: 10.,
            ..Default::default()
        };
        drag.apply(&mut document, to, Some(custom));
        let rotation = document.nodes[0].transform.rotation_degrees[0];
        assert!(rotation.abs() > 0.01 && (rotation - (rotation / 10.).round() * 10.).abs() < 0.001);
    }
}
