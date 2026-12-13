use std::collections::HashMap;

use astrae_assets::authoring::Node;
use egui::{Color32, Painter, Pos2, Rect, Stroke, vec2};
use glam::{Mat4, Vec3, Vec4};

use crate::{
    navigation::{CameraView, aspect},
    selection::Selection,
    view::project,
};

const COLOR: Color32 = Color32::from_rgb(255, 163, 43);
const CORNER_FRACTION: f32 = 0.16;

pub fn children(nodes: &[Node]) -> HashMap<u64, Vec<u64>> {
    let mut children = HashMap::<_, Vec<_>>::new();
    for node in nodes {
        if let Some(parent) = node.parent {
            children.entry(parent).or_default().push(node.id);
        }
    }
    children
}

pub fn bounds(
    root: u64,
    poses: &HashMap<u64, (Mat4, bool)>,
    children: &HashMap<u64, Vec<u64>>,
    mesh_bounds: impl Fn(u64) -> Option<(Vec3, Vec3)>,
) -> Option<(Vec3, Vec3, Mat4)> {
    let &(basis, visible) = poses.get(&root)?;
    if !visible || basis.determinant().abs() < 1e-8 {
        return None;
    }
    let inverse = basis.inverse();
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        let (world, visible) = poses[&id];
        if !visible {
            continue;
        }
        pending.extend(children.get(&id).into_iter().flatten().copied());
        if let Some((lower, upper)) = mesh_bounds(id) {
            let local = inverse * world;
            let center = local.transform_point3((lower + upper) * 0.5);
            let half = (upper - lower).abs() * 0.5;
            let extent = local.x_axis.truncate().abs() * half.x
                + local.y_axis.truncate().abs() * half.y
                + local.z_axis.truncate().abs() * half.z;
            if center.is_finite() && extent.is_finite() {
                min = min.min(center - extent);
                max = max.max(center + extent);
            }
        }
    }
    (min.is_finite() && max.is_finite()).then_some((min, max, basis))
}

pub fn paint(
    painter: &Painter,
    viewport: Rect,
    camera: CameraView,
    selection: &Selection,
    poses: &HashMap<u64, (Mat4, bool)>,
    children: &HashMap<u64, Vec<u64>>,
    mesh_bounds: impl Fn(u64) -> Option<(Vec3, Vec3)>,
) {
    let matrix = camera.matrix(aspect(viewport));
    let right = camera.basis().0;
    for root in selection.ids() {
        let Some((mut min, mut max, basis)) = bounds(root, poses, children, &mesh_bounds) else {
            continue;
        };
        let center = basis.transform_point3((min + max) * 0.5);
        let Some((a, b)) =
            project(matrix, viewport, center).zip(project(matrix, viewport, center + right))
        else {
            continue;
        };
        let world_gap = 3. / a.distance(b).max(0.001);
        let axis_lengths = Vec3::new(
            basis.x_axis.truncate().length(),
            basis.y_axis.truncate().length(),
            basis.z_axis.truncate().length(),
        );
        let gap = Vec3::splat(world_gap) / axis_lengths;
        min -= gap;
        max += gap;
        for (start, end) in corner_segments(min, max) {
            if let Some(segment) = project_segment(matrix * basis, viewport, start, end) {
                painter.line_segment(segment, Stroke::new(1.5_f32, COLOR));
            }
        }
    }
}

fn corner_segments(min: Vec3, max: Vec3) -> impl Iterator<Item = (Vec3, Vec3)> {
    (0..8).flat_map(move |corner| {
        let start = Vec3::from_array(std::array::from_fn(|axis| {
            if corner & (1 << axis) == 0 {
                min[axis]
            } else {
                max[axis]
            }
        }));
        (0..3).map(move |axis| {
            let mut end = start;
            end[axis] += (max[axis] - min[axis])
                * CORNER_FRACTION
                * if corner & (1 << axis) == 0 { 1. } else { -1. };
            (start, end)
        })
    })
}

fn project_segment(matrix: Mat4, rect: Rect, a: Vec3, b: Vec3) -> Option<[Pos2; 2]> {
    let [a, b] = [a, b].map(|point| matrix * point.extend(1.));
    let (mut start, mut end) = (0.0_f32, 1.0_f32);
    let clip = |p: Vec4| [p.z, p.w - p.z, p.w + p.x, p.w - p.x, p.w + p.y, p.w - p.y];
    for (x, y) in clip(a).into_iter().zip(clip(b)) {
        if x < 0. && y < 0. {
            return None;
        }
        if x < 0. {
            start = start.max(x / (x - y));
        }
        if y < 0. {
            end = end.min(x / (x - y));
        }
    }
    (end > start)
        .then(|| {
            [start, end].map(|t| {
                let p = a.lerp(b, t);
                rect.min + vec2(0.5 + 0.5 * p.x / p.w, 0.5 - 0.5 * p.y / p.w) * rect.size()
            })
        })
        .filter(|segment| segment.iter().all(|p| p.x.is_finite() && p.y.is_finite()))
}
