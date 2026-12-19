//! Compact silhouette meshes shared by the level and game renderers.
use crate::{
    Assets,
    model::{ModelMesh, ModelMeshId, ModelVertex},
};
use glam::{Mat4, Vec3};
use std::collections::HashMap;

/// Batch static parts into one mask draw. The silhouette pass is two-sided
/// and uses positions and height only, so hard normal seams can share a vertex.
pub fn weld(
    assets: &mut Assets,
    sources: impl IntoIterator<Item = (ModelMeshId, Mat4)>,
) -> Option<ModelMeshId> {
    let mut welded = HashMap::new();
    let mut positions = Vec::new();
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
                    index
                })
            })
            .collect();
        for triangle in source.indices.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|i| remap[triangle[i] as usize]);
            if a != b && a != c && b != c {
                indices.extend([a, b, c]);
            }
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
        .map(|p| ModelVertex {
            position: p.to_array(),
            normal: Vec3::Y.to_array(),
            color: [((p.y - bottom) / height).clamp(0.0, 1.0), 0.0, 0.0, 1.0],
            ..Default::default()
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
