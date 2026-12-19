//! Weld coincident positions to generate continuous outline normals across seams.
use crate::{
    Assets,
    model::{ModelMesh, ModelMeshId, ModelVertex},
};
use glam::{Mat4, Vec3};
use std::collections::HashMap;
pub fn weld(
    assets: &mut Assets,
    sources: impl IntoIterator<Item = (ModelMeshId, Mat4)>,
) -> Option<ModelMeshId> {
    let mut welded = HashMap::new();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut indices = Vec::new();
    for (mesh, transform) in sources {
        let source = assets.model_mesh(mesh);
        let remap: Vec<u32> = source
            .vertices
            .iter()
            .map(|vertex| {
                let position = transform.transform_point3(Vec3::from_array(vertex.position));
                let key = position
                    .to_array()
                    .map(|value| (value * 100_000.0).round() as i64);
                *welded.entry(key).or_insert_with(|| {
                    let index = positions.len() as u32;
                    positions.push(position);
                    normals.push(Vec3::ZERO);
                    index
                })
            })
            .collect();
        let reverse = transform.determinant() < 0.0;
        for triangle in source.indices.chunks_exact(3) {
            let a = remap[triangle[0] as usize];
            let mut b = remap[triangle[1] as usize];
            let mut c = remap[triangle[2] as usize];
            if reverse {
                std::mem::swap(&mut b, &mut c);
            }
            let triangle = [a, b, c];
            let [pa, pb, pc] = triangle.map(|index| positions[index as usize]);
            let Some(normal) = (pb - pa).cross(pc - pa).try_normalize() else {
                continue;
            };
            for (corner, index) in triangle.into_iter().enumerate() {
                let pivot = positions[index as usize];
                let left = positions[triangle[(corner + 1) % 3] as usize] - pivot;
                let right = positions[triangle[(corner + 2) % 3] as usize] - pivot;
                let angle = left.cross(right).length().atan2(left.dot(right));
                normals[index as usize] += normal * angle;
            }
            indices.extend([a, b, c]);
        }
    }
    if indices.is_empty() {
        return None;
    }
    let (bottom, top, radius) = positions.iter().fold(
        (f32::INFINITY, f32::NEG_INFINITY, 0.0f32),
        |(bottom, top, radius), p| (bottom.min(p.y), top.max(p.y), radius.max(p.length())),
    );
    let height = (top - bottom).max(0.0001);
    let vertices = positions
        .into_iter()
        .zip(normals)
        .map(|(p, n)| {
            let normal = n.try_normalize().unwrap_or(Vec3::Y);
            ModelVertex {
                position: p.to_array(),
                normal: normal.to_array(),
                color: [((p.y - bottom) / height).clamp(0.0, 1.0), 0.0, 0.0, 1.0],
                ..Default::default()
            }
        })
        .collect();
    Some(assets.add_model_mesh(ModelMesh {
        vertices,
        indices,
        radius,
        morph_targets: Vec::new(),
        default_weights: Vec::new(),
    }))
}
