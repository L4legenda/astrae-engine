//! An instance-local animation sample. Imported meshes and clip data stay shared.
use std::{collections::HashMap, sync::Arc};

use glam::{Mat4, Vec3};

use super::{Assets, MeshBounds, ModelId, ModelMesh, ModelMeshId, ModelVertex, NodePose};

enum Clip<'a> {
    Embedded(usize),
    External(&'a super::ModelAnimation),
}

pub struct ModelPose {
    model: ModelId,
    local: Vec<NodePose>,
    world: Vec<Mat4>,
    palettes: Vec<Arc<[Mat4]>>,
    weights: Vec<Vec<f32>>,
    morphs: HashMap<(usize, ModelMeshId), (ModelMeshId, Vec<f32>)>,
}

impl ModelPose {
    pub fn new(assets: &Assets, model: ModelId) -> Self {
        let rig = assets.model(model);
        let local = rig.rest_pose();
        let mut world = Vec::new();
        assets.write_world_matrices(model, &local, &mut world);
        Self {
            model,
            local,
            palettes: (0..rig.skins.len())
                .map(|skin| rig.joint_matrices(skin, &world).into())
                .collect(),
            world,
            weights: rig.rest_weights(),
            morphs: HashMap::new(),
        }
    }

    pub fn model(&self) -> ModelId {
        self.model
    }

    /// Sample by index, since animation names may be empty or duplicated.
    /// Reset all tracks first so switching clips never leaves a previous key active.
    pub fn sample(&mut self, assets: &mut Assets, clip: usize, time: f32) {
        self.sample_inner(assets, Clip::Embedded(clip), time);
    }

    /// Preview a transform clip already mapped onto this model's node indices.
    pub fn sample_motion(
        &mut self,
        assets: &mut Assets,
        motion: &super::ModelAnimation,
        time: f32,
    ) {
        self.sample_inner(assets, Clip::External(motion), time);
    }

    fn sample_inner(&mut self, assets: &mut Assets, clip: Clip<'_>, time: f32) {
        let source = assets.model(assets.animation_source(self.model));
        source.reset_pose(&mut self.local);
        source.reset_weights(&mut self.weights);
        match clip {
            Clip::External(motion) => motion.apply_transforms(time, &mut self.local),
            Clip::Embedded(index) => {
                source.sample_animation(index, time, &mut self.local);
                source.sample_weights(index, time, &mut self.weights);
            }
        }
        assets.write_world_matrices(self.model, &self.local, &mut self.world);
        for (skin, palette) in self.palettes.iter_mut().enumerate() {
            *palette = source.joint_matrices(skin, &self.world).into();
        }
        for (node, weights) in self.weights.iter().enumerate() {
            if weights.iter().all(|v| v.abs() < 1e-6) {
                continue;
            }
            let part = &assets.model(self.model).nodes[node];
            if !part.visible {
                continue;
            }
            for i in 0..part.primitives.len() {
                let mesh = assets.model(self.model).nodes[node].primitives[i].mesh;
                let key = (node, mesh);
                if self.morphs.get(&key).is_some_and(|(_, old)| old == weights) {
                    continue;
                }
                let base = assets.model_mesh(mesh);
                if base.morph_targets.is_empty() {
                    continue;
                }
                // Keep topology and vertex storage between frames. Only the
                // source mesh needs the (potentially large) target arrays.
                let (id, old) = self.morphs.entry(key).or_insert_with(|| {
                    let id = assets.add_model_mesh(ModelMesh {
                        vertices: vec![
                            ModelVertex::default();
                            assets.model_mesh(mesh).vertices.len()
                        ],
                        indices: assets.model_mesh(mesh).indices.clone(),
                        radius: 0.,
                        morph_targets: Vec::new(),
                        default_weights: Vec::new(),
                    });
                    if let Some(uvs) = assets.secondary_uvs(mesh) {
                        assets.set_secondary_uvs(id, uvs.to_vec());
                    }
                    (id, Vec::new())
                });
                let [source, dynamic] = assets
                    .model_meshes
                    .get_disjoint_mut([mesh.0, id.0])
                    .expect("a pose always owns a separate destination mesh");
                dynamic.edit_vertices(|out| source.mesh.write_morphed_vertices(weights, out));
                assets.pbr_revision = assets.pbr_revision.wrapping_add(1);
                old.clone_from(weights);
            }
        }
    }

    pub fn mesh(&self, node: usize, source: ModelMeshId) -> ModelMeshId {
        self.morphs
            .get(&(node, source))
            .filter(|(_, old)| old == &self.weights[node])
            .map_or(source, |(id, _)| *id)
    }

    pub fn world(&self, node: usize) -> Mat4 {
        self.world[node]
    }

    pub fn palette(&self, skin: usize) -> &Arc<[Mat4]> {
        &self.palettes[skin]
    }

    /// Bounds in model space, including only the currently visible outfit.
    pub fn bounds(&self, assets: &Assets) -> Option<MeshBounds> {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        for (index, node) in assets.model(self.model).nodes.iter().enumerate() {
            if !node.visible {
                continue;
            }
            let joints = node.skin.map(|skin| self.palette(skin).as_ref());
            for part in &node.primitives {
                let mut bounds = assets.model_mesh_bounds(self.mesh(index, part.mesh), joints)?;
                if joints.is_none() {
                    bounds = bounds.transformed(self.world[index] * node.mesh_transform);
                }
                min = min.min(bounds.min);
                max = max.max(bounds.max);
            }
        }
        min.is_finite().then_some(MeshBounds { min, max })
    }
}

impl ModelMesh {
    /// Apply the source deltas to an instance's vertex buffer. Every sample
    /// starts from the imported mesh, including a return to all-zero weights.
    pub fn write_morphed_vertices(&self, weights: &[f32], vertices: &mut [ModelVertex]) {
        vertices.copy_from_slice(&self.vertices);
        if weights.iter().all(|weight| weight.abs() < 1e-6) {
            return;
        }
        for (target, &weight) in self.morph_targets.iter().zip(weights) {
            if weight.abs() < 1e-6 {
                continue;
            }
            for (v, delta) in vertices.iter_mut().zip(&target.positions) {
                v.position = (Vec3::from(v.position) + Vec3::from(*delta) * weight).into();
            }
            for (v, delta) in vertices.iter_mut().zip(&target.normals) {
                v.normal = (Vec3::from(v.normal) + Vec3::from(*delta) * weight).into();
            }
        }
        for v in vertices {
            v.normal = Vec3::from(v.normal)
                .try_normalize()
                .unwrap_or(Vec3::Y)
                .into();
        }
    }
}
