//! Draw the hero's permanent outfit without skin poking through the denim.
//! The imported GLB, the animation palettes and all exposed vertices stay intact.
use std::path::Path;

use anyhow::Result;
use astrae_assets::{
    Assets,
    model::{ModelId, ModelMesh, ModelMeshId, ModelPrimitive, ModelVertex},
};
use glam::Mat4;

pub(crate) struct Outfit(Option<(ModelMeshId, ModelPrimitive)>);

impl Outfit {
    pub(crate) fn primitive<'a>(&'a self, original: &'a ModelPrimitive) -> &'a ModelPrimitive {
        match &self.0 {
            Some((body, covered)) if original.mesh == *body => covered,
            _ => original,
        }
    }
}

pub(crate) fn load_robe(assets: &mut Assets, path: &Path) -> Result<ModelId> {
    let id = assets.load_model(path)?;
    enable_filtering(assets, id);
    Ok(id)
}

fn enable_filtering(assets: &mut Assets, id: ModelId) {
    let colours: Vec<_> = assets
        .model(id)
        .nodes
        .iter()
        .filter(|n| n.visible)
        .flat_map(|node| &node.primitives)
        .filter_map(|p| assets.pbr_material(p.material).base_color_texture)
        .collect();
    for colour in colours {
        assets.enable_texture_mipmaps(colour);
    }
}

pub(crate) fn prepare(assets: &mut Assets, id: ModelId) -> Outfit {
    let Some((body, mesh)) = covered_body(assets, id) else {
        return Outfit(None);
    };
    enable_filtering(assets, id);
    // The assembled GLB exports skin with the glTF default of 100% metal.
    // Dielectric skin avoids isolated reflections on fingers, nose and feet.
    let mut skin = assets.pbr_material(body.material).clone();
    skin.metallic = 0.0;
    skin.reflectance = 0.25;
    // The eye details share the skin atlas. Just one downsample keeps the
    // eyelash strokes separate on the wide gameplay camera.
    if let Some(texture) = skin.base_color_texture {
        assets.set_texture_mip_levels(texture, 2);
    }
    let covered = ModelPrimitive {
        mesh: assets.add_model_mesh(mesh),
        material: assets.add_pbr_material(skin),
    };
    Outfit(Some((body.mesh, covered)))
}

// The two meshes use different local axes and units. Compare them after
// applying their own inverse bind matrices in the common rest pose.
fn height(vertex: &ModelVertex, palette: &[Mat4]) -> Option<f32> {
    let mut y = 0.0;
    for (joint, weight) in vertex.joints.into_iter().zip(vertex.weights) {
        if weight > 0.0 {
            y += weight
                * palette
                    .get(joint as usize)?
                    .transform_point3(vertex.position.into())
                    .y;
        }
    }
    Some(y)
}

fn covered_body(assets: &Assets, id: ModelId) -> Option<(ModelPrimitive, ModelMesh)> {
    let model = assets.model(id);
    let part = |name| {
        let node = model.nodes.iter().find(|n| n.visible && n.name == name)?;
        let [primitive] = node.primitives.as_slice() else {
            return None;
        };
        Some((primitive.clone(), node.skin?))
    };
    let (body, skin) = part("Body_asset")?;
    let (jeans, denim_skin) = part("Jeans")?;
    let world = model.world_matrices(&model.rest_pose());
    let denim = model.joint_matrices(denim_skin, &world);
    let mut bottom = f32::INFINITY;
    let mut top = f32::NEG_INFINITY;
    for vertex in &assets.model_mesh(jeans.mesh).vertices {
        let y = height(vertex, &denim)?;
        bottom = bottom.min(y);
        top = top.max(y);
    }
    // Leave a generous overlap at the waist and both cuffs, including in
    // the seated pose. Hands can also be at hip height during a stride.
    let margin = (top - bottom) * 0.15;
    let covered = bottom + margin..top - margin;
    let palette = model.joint_matrices(skin, &world);
    let leg_joints: Vec<_> = model
        .skins
        .get(skin)?
        .joints
        .iter()
        .map(|&node| {
            let name = model.nodes[node].name.as_str();
            name == "pelvis" || name.contains("thigh") || name.contains("calf")
        })
        .collect();
    let source = assets.model_mesh(body.mesh);
    let mut hidden = Vec::with_capacity(source.vertices.len());
    for vertex in &source.vertices {
        // Preserve the whole ankle transition, including vertices with just
        // a small foot weight which may move outside a cuff during a step.
        let leg = vertex
            .joints
            .into_iter()
            .zip(vertex.weights)
            .all(|(joint, weight)| weight <= 0.0 || leg_joints.get(joint as usize) == Some(&true));
        hidden.push(leg && covered.contains(&height(vertex, &palette)?));
    }
    let indices: Vec<_> = source
        .indices
        .chunks_exact(3)
        .filter(|tri| !tri.iter().all(|&i| hidden[i as usize]))
        .flatten()
        .copied()
        .collect();
    if indices.is_empty() || indices.len() == source.indices.len() {
        return None;
    }
    // Only the draw mesh is needed here. Keep the large facial morph data
    // on the source model, where the animation loader can still access it.
    Some((
        body,
        ModelMesh {
            vertices: source.vertices.clone(),
            indices,
            radius: source.radius,
            morph_targets: Vec::new(),
            default_weights: Vec::new(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outfit_keeps_exposed_triangles_and_the_imported_model() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let id = assets
            .load_model(&root.join("scenes/character/assembled.glb"))
            .unwrap();
        let body = assets
            .model(id)
            .nodes
            .iter()
            .find(|n| n.name == "Body_asset")
            .unwrap();
        let original = body.primitives[0].clone();
        let skin = body.skin.unwrap();
        let original_indices = assets.model_mesh(original.mesh).indices.clone();
        let outfit = prepare(&mut assets, id);
        let source = assets.model_mesh(original.mesh);
        let draw = outfit.primitive(&original);
        let covered = assets.model_mesh(draw.mesh);
        assert_ne!(draw.mesh, original.mesh);
        assert_eq!(source.indices, original_indices);
        assert_eq!(source.vertices.len(), covered.vertices.len());
        assert!(covered.indices.len() < source.indices.len());
        assert!(covered.indices.len() > source.indices.len() / 2);
        let model = assets.model(id);
        let mut retained = covered.indices.chunks_exact(3).peekable();
        for tri in source.indices.chunks_exact(3) {
            if retained.next_if_eq(&tri).is_some() {
                continue;
            }
            // No removed vertex may be driven by the feet, hands or head.
            for &index in tri {
                let v = source.vertices[index as usize];
                for (joint, weight) in v.joints.into_iter().zip(v.weights) {
                    if weight > 0.0 {
                        let node = model.skins[skin].joints[joint as usize];
                        let name = &model.nodes[node].name;
                        assert!(
                            !["foot", "ball", "hand", "head"]
                                .iter()
                                .any(|s| name.contains(s)),
                            "{name}"
                        );
                    }
                }
            }
        }
        assert!(retained.next().is_none());
        let npc = assets
            .load_model(&root.join("scenes/npc/npc_1.glb"))
            .unwrap();
        let revision = assets.pbr_revision();
        assert!(prepare(&mut assets, npc).0.is_none());
        assert_eq!(revision, assets.pbr_revision());
    }
}
