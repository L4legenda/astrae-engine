//! Static or animated model props (desk mini-game pieces, clipboard, etc.).
//! Node TRS animations are sampled on the CPU, mirroring `Character` but
//! without the locomotion state machine.

use std::path::Path;

use anyhow::{Context, Result};
use astrae_assets::Assets;
use astrae_assets::model::{
    AnimationValues, ModelId, ModelMesh, ModelMeshId, NodePose, PbrMaterialId,
};
use astrae_render::{PaperMotion, PbrObject};
use glam::{Mat4, Vec3};

struct PropPart {
    motion_id: astrae_render::MotionId,
    mesh: ModelMeshId,
    settled_mesh: Option<ModelMeshId>,
    material: PbrMaterialId,
    original_material: PbrMaterialId,
    mesh_transform: Mat4,
    node: usize,
    skin: Option<usize>,
}

pub struct ModelProp {
    pub model: ModelId,
    pub transform: Mat4,
    pub visible: bool,
    /// Fade the whole prop together, including independently animated parts.
    pub hover_fade: crate::interaction_outline::HoverFade,
    /// Alpha multiplier applied to all parts (used for the clipboard fade).
    pub opacity: f32,
    pub paper_motion: Option<(usize, PaperMotion)>,
    parts: Vec<PropPart>,
    outlines: Vec<(usize, ModelMeshId, PbrMaterialId)>,
    hidden_nodes: std::collections::HashSet<usize>,
    node_offsets: std::collections::HashMap<usize, Vec3>,
    node_scales: std::collections::HashMap<usize, Vec3>,
    poses: Vec<NodePose>,
    adjusted_poses: Vec<NodePose>,
    world: Vec<Mat4>,
    world_overrides: std::collections::HashMap<usize, Mat4>,
    joint_sets: Vec<Vec<Mat4>>,
    animation: Option<usize>,
    overlays: Vec<(usize, f32)>,
    time: f32,
    speed: f32,
    looping: bool,
    weights: Vec<Vec<f32>>,
    morph_base: std::collections::HashMap<ModelMeshId, ModelMesh>,
    morph_signature: Vec<(ModelMeshId, Vec<f32>)>,
}

impl ModelProp {
    pub fn spawn(
        assets: &mut Assets,
        path: &Path,
        transform: Mat4,
        animation: Option<&str>,
    ) -> Result<Self> {
        let model_id = assets
            .load_model(path)
            .with_context(|| format!("loading prop {}", path.display()))?;
        let model = assets.model(model_id);
        let animation =
            animation.and_then(|name| model.animations.iter().position(|clip| clip.name == name));
        let mut parts = Vec::new();
        for (node_index, node) in model.nodes.iter().enumerate() {
            if !node.visible {
                continue;
            }
            for primitive in &node.primitives {
                parts.push(PropPart {
                    motion_id: astrae_render::MotionId::new(),
                    mesh: primitive.mesh,
                    settled_mesh: None,
                    material: primitive.material,
                    original_material: primitive.material,
                    mesh_transform: node.mesh_transform,
                    node: node_index,
                    skin: node.skin,
                });
            }
        }
        let poses = model.rest_pose();
        let world = model.world_matrices(&poses);
        let joint_sets = (0..model.skins.len())
            .map(|skin| model.joint_matrices(skin, &world))
            .collect();
        let weights = model.rest_weights();
        let animated_nodes: std::collections::HashSet<usize> = model
            .animations
            .iter()
            .flat_map(|animation| animation.channels.iter())
            .filter(|channel| matches!(channel.values, AnimationValues::Weights(_)))
            .map(|channel| channel.node)
            .collect();
        let mut morph_base = std::collections::HashMap::new();
        for part in &parts {
            if animated_nodes.contains(&part.node)
                && !assets.model_mesh(part.mesh).morph_targets.is_empty()
            {
                morph_base
                    .entry(part.mesh)
                    .or_insert_with(|| assets.model_mesh(part.mesh).clone());
            }
        }
        Ok(Self {
            model: model_id,
            transform,
            visible: true,
            hover_fade: Default::default(),
            opacity: 1.0,
            paper_motion: None,
            parts,
            outlines: Vec::new(),
            hidden_nodes: std::collections::HashSet::new(),
            node_offsets: std::collections::HashMap::new(),
            node_scales: std::collections::HashMap::new(),
            poses,
            adjusted_poses: Vec::new(),
            world,
            world_overrides: std::collections::HashMap::new(),
            joint_sets,
            animation,
            overlays: Vec::new(),
            time: 0.0,
            speed: 1.0,
            looping: true,
            weights,
            morph_base,
            morph_signature: Vec::new(),
        })
    }

    pub fn set_animation(&mut self, assets: &Assets, name: &str, looping: bool) -> bool {
        let model = assets.model(self.model);
        let Some(index) = model.animations.iter().position(|clip| clip.name == name) else {
            return false;
        };
        self.animation = Some(index);
        self.overlays.clear();
        self.time = 0.0;
        self.looping = looping;
        self.speed = 1.0;
        true
    }

    /// Play several clips at once with per-clip time offsets. The corridor
    /// visitors use this because each clip targets only one visitor's bones.
    pub fn set_overlays(&mut self, assets: &Assets, names: &[&str], offsets: &[f32]) -> bool {
        let model = assets.model(self.model);
        let mut overlays = Vec::new();
        for (index, name) in names.iter().enumerate() {
            if let Some(clip) = model
                .animations
                .iter()
                .position(|animation| animation.name == *name)
            {
                overlays.push((clip, offsets.get(index).copied().unwrap_or(0.0)));
            }
        }
        if overlays.is_empty() {
            return false;
        }
        self.overlays = overlays;
        self.animation = None;
        self.time = 0.0;
        self.speed = 1.0;
        self.looping = true;
        self.apply_overlays(assets);
        true
    }

    fn apply_overlays(&mut self, assets: &Assets) {
        let model = assets.model(self.model);
        let duration = self
            .overlays
            .iter()
            .map(|(clip, _)| model.animation_duration(*clip))
            .fold(0.0f32, f32::max);
        let time = if duration > 0.0 {
            self.time.rem_euclid(duration)
        } else {
            0.0
        };
        model.reset_pose(&mut self.poses);
        model.reset_weights(&mut self.weights);
        for (clip, offset) in &self.overlays {
            let clip_duration = model.animation_duration(*clip);
            let local = if clip_duration > 0.0 {
                (time + offset).rem_euclid(clip_duration)
            } else {
                0.0
            };
            model.sample_animation(*clip, local, &mut self.poses);
            model.sample_weights(*clip, local, &mut self.weights);
        }
        self.rebuild(assets);
    }

    /// Start a named clip from the beginning (or from its end when playing
    /// backwards, used for closing the pill-box drawer).
    pub fn play(&mut self, assets: &Assets, name: &str, looping: bool, from_end: bool) -> bool {
        let model = assets.model(self.model);
        let Some(index) = model.animations.iter().position(|clip| clip.name == name) else {
            return false;
        };
        let duration = model.animation_duration(index);
        self.animation = Some(index);
        self.looping = looping;
        self.time = if from_end { duration } else { 0.0 };
        self.speed = if from_end { -1.0 } else { 1.0 };
        self.rebuild(assets);
        true
    }

    pub fn sample_fraction(&mut self, assets: &Assets, name: &str, fraction: f32) -> bool {
        let model = assets.model(self.model);
        let Some(index) = model.animations.iter().position(|clip| clip.name == name) else {
            return false;
        };
        let duration = model.animation_duration(index);
        self.sample_at(assets, name, fraction.clamp(0.0, 1.0) * duration)
    }

    /// Pin the named clip at a specific time (speed 0). Used to mirror the
    /// injected dose in the syringe and vial `Fill` clips.
    pub fn sample_at(&mut self, assets: &Assets, name: &str, time: f32) -> bool {
        let model = assets.model(self.model);
        let Some(index) = model.animations.iter().position(|clip| clip.name == name) else {
            return false;
        };
        let duration = model.animation_duration(index);
        let time = time.clamp(0.0, duration);
        if self.animation == Some(index) && self.time == time && self.speed == 0.0 {
            return true;
        }
        self.animation = Some(index);
        self.overlays.clear();
        self.looping = false;
        self.time = time;
        self.speed = 0.0;
        model.reset_pose(&mut self.poses);
        model.sample_animation(index, self.time, &mut self.poses);
        self.rebuild(assets);
        true
    }

    #[cfg(test)]
    pub fn animation_time(&self) -> f32 {
        self.time
    }

    /// Hide all primitives whose owning node name starts with `prefix`.
    pub fn set_nodes_hidden_by_prefix(&mut self, assets: &Assets, prefix: &str, hidden: bool) {
        let model = assets.model(self.model);
        for (index, node) in model.nodes.iter().enumerate() {
            if !node.name.starts_with(prefix) {
                continue;
            }
            if hidden {
                self.hidden_nodes.insert(index);
            } else {
                self.hidden_nodes.remove(&index);
            }
        }
    }

    /// The material originally authored for a part whose name contains `needle`.
    pub fn original_material_containing(
        &self,
        assets: &Assets,
        needle: &str,
    ) -> Option<PbrMaterialId> {
        self.parts
            .iter()
            .find(|part| {
                assets
                    .pbr_material(part.original_material)
                    .name
                    .contains(needle)
            })
            .map(|part| part.original_material)
    }

    /// Replace the material of every part whose original material name contains
    /// `needle`. The original binding is retained, so the override can be
    /// repeated with a newer dynamically generated material.
    pub fn override_material_by_name(
        &mut self,
        assets: &Assets,
        needle: &str,
        replacement: PbrMaterialId,
    ) -> bool {
        let mut changed = false;
        for part in &mut self.parts {
            if assets
                .pbr_material(part.original_material)
                .name
                .contains(needle)
            {
                part.material = replacement;
                changed = true;
            }
        }
        changed
    }

    pub fn prepare_outlines(&mut self, assets: &mut Assets) {
        for node in 0..assets.model(self.model).nodes.len() {
            let parts = self
                .parts
                .iter()
                .filter(|part| part.node == node && part.skin.is_none());
            let Some(first) = parts.clone().next() else {
                continue;
            };
            if let Some(mesh) = crate::interaction_outline::weld(
                assets,
                parts.map(|part| (part.mesh, Mat4::IDENTITY)),
            ) {
                self.outlines.push((node, mesh, first.material));
            }
        }
    }

    pub fn prepare_settled_paper(&mut self, assets: &mut Assets, node: usize) {
        for part in self.parts.iter_mut().filter(|part| part.node == node) {
            let material = assets.pbr_material(part.original_material);
            let printed = material.name.contains("printed paper");
            let mesh = crate::paper::settled_mesh(assets.model_mesh(part.mesh), printed);
            part.settled_mesh = mesh.map(|mesh| assets.add_model_mesh(mesh));
        }
    }

    pub fn pair_book_pages(&mut self, assets: &mut Assets) {
        for node in 0..assets.model(self.model).nodes.len() {
            let mut front = None;
            let mut back = None;
            for (index, part) in self
                .parts
                .iter()
                .enumerate()
                .filter(|(_, part)| part.node == node)
            {
                if !assets
                    .pbr_material(part.material)
                    .name
                    .starts_with("Book page ")
                {
                    continue;
                }
                let vertices = &assets.model_mesh(part.mesh).vertices;
                if vertices.is_empty() {
                    continue;
                }
                if vertices.iter().all(|vertex| vertex.uv[0] > 0.0) {
                    front = Some(index);
                } else if vertices.iter().all(|vertex| vertex.uv[0] < 0.0) {
                    back = Some(index);
                }
            }
            let (Some(front), Some(back)) = (front, back) else {
                continue;
            };
            let mut page = assets.pbr_material(self.parts[front].material).clone();
            let reverse = assets.pbr_material(self.parts[back].material);
            if page.base_color_texture.is_none() || reverse.base_color_texture.is_none() {
                continue;
            }
            page.double_sided = true;
            page.roughness = 0.82;
            page.reflectance = 0.22;
            page.back_face_texture = reverse.base_color_texture;
            self.parts[front].material = assets.add_pbr_material(page);
            let duplicate = self.parts.remove(back);
            self.morph_base.remove(&duplicate.mesh);
        }
    }

    /// Move a named node relative to its animated position (for draggable
    /// pills and other manipulable props). Zero removes the offset.
    pub fn set_node_offset(&mut self, assets: &Assets, name: &str, offset: Vec3) -> bool {
        let model = assets.model(self.model);
        let Some(node) = model.nodes.iter().position(|node| node.name == name) else {
            return false;
        };
        let changed = if offset.length_squared() < 1e-10 {
            self.node_offsets.remove(&node).is_some()
        } else {
            self.node_offsets.insert(node, offset) != Some(offset)
        };
        if changed {
            self.rebuild(assets);
        }
        true
    }

    pub fn set_node_scale_multiplier(&mut self, assets: &Assets, name: &str, scale: Vec3) -> bool {
        let Some(node) = assets
            .model(self.model)
            .nodes
            .iter()
            .position(|node| node.name == name)
        else {
            return false;
        };
        let changed = if scale == Vec3::ONE {
            self.node_scales.remove(&node).is_some()
        } else {
            self.node_scales.insert(node, scale) != Some(scale)
        };
        if changed {
            self.rebuild(assets);
        }
        true
    }

    #[cfg(test)]
    pub fn node_world_position(&self, assets: &Assets, name: &str) -> Option<Vec3> {
        let model = assets.model(self.model);
        let node = model.nodes.iter().position(|node| node.name == name)?;
        Some(self.node_world_transform(node).w_axis.truncate())
    }

    pub fn material_mesh_bounds(
        &self,
        assets: &Assets,
        material: PbrMaterialId,
    ) -> Option<(usize, Vec3, Vec3)> {
        let part = self
            .parts
            .iter()
            .find(|part| part.original_material == material)?;
        let mut vertices = assets.model_mesh(part.mesh).vertices.iter();
        let first = Vec3::from_array(vertices.next()?.position);
        let (min, max) = vertices.fold((first, first), |(min, max), vertex| {
            let point = Vec3::from_array(vertex.position);
            (min.min(point), max.max(point))
        });
        Some((part.node, min, max))
    }

    pub fn node_world_transform(&self, node: usize) -> Mat4 {
        self.world_overrides
            .get(&node)
            .copied()
            .unwrap_or_else(|| self.transform * self.world[node])
    }

    pub fn node_model_transform(&self, node: usize) -> Mat4 {
        self.world[node]
    }

    pub fn set_node_world_transform(&mut self, node: usize, transform: Mat4) {
        self.world_overrides.insert(node, transform);
    }

    #[cfg(test)]
    pub fn visible_part_count(&self) -> usize {
        if !self.visible {
            return 0;
        }
        self.parts
            .iter()
            .filter(|part| !self.hidden_nodes.contains(&part.node))
            .count()
    }

    pub fn advance(&mut self, dt: f32, assets: &mut Assets) {
        if !self.overlays.is_empty() {
            let duration = self
                .overlays
                .iter()
                .map(|(clip, _)| assets.model(self.model).animation_duration(*clip))
                .fold(0.0f32, f32::max);
            self.time += dt * self.speed;
            if duration > 0.0 {
                self.time = self.time.rem_euclid(duration);
            }
            self.apply_overlays(assets);
            return;
        }
        let Some(animation) = self.animation else {
            return;
        };
        let model = assets.model(self.model);
        let duration = model.animation_duration(animation);
        self.time += dt * self.speed;
        if duration > 0.0 {
            if self.looping {
                self.time = self.time.rem_euclid(duration);
            } else {
                self.time = self.time.clamp(0.0, duration);
            }
        }
        if self.speed == 0.0 && self.morph_base.is_empty() {
            return;
        }
        model.reset_pose(&mut self.poses);
        model.sample_animation(animation, self.time, &mut self.poses);
        if !self.morph_base.is_empty() {
            model.reset_weights(&mut self.weights);
            model.sample_weights(animation, self.time, &mut self.weights);
        }
        self.rebuild(assets);
        self.update_morphs(assets);
    }

    /// Evaluate CPU morph targets for the current sampled weights and push the
    /// deformed meshes back into `Assets` (the renderer re-uploads changed
    /// revisions). Only meshes listed in `morph_base` are affected.
    fn update_morphs(&mut self, assets: &mut Assets) {
        if self.morph_base.is_empty() {
            return;
        }
        let mut signature: Vec<(ModelMeshId, Vec<f32>)> = Vec::new();
        let mut updates: Vec<(ModelMeshId, ModelMesh)> = Vec::new();
        let mut seen: Vec<ModelMeshId> = Vec::new();
        for part in &self.parts {
            let Some(base) = self.morph_base.get(&part.mesh) else {
                continue;
            };
            if seen.contains(&part.mesh) {
                continue;
            }
            seen.push(part.mesh);
            let weights = self.weights.get(part.node).cloned().unwrap_or_default();
            signature.push((part.mesh, weights.clone()));
            let previous = self
                .morph_signature
                .iter()
                .find(|(mesh, _)| *mesh == part.mesh)
                .map(|(_, previous)| previous);
            if previous == Some(&weights) {
                continue;
            }
            if weights.iter().all(|weight| weight.abs() < 1e-6) {
                updates.push((part.mesh, base.clone()));
                continue;
            }
            let mut mesh = base.clone();
            for (target_index, target) in base.morph_targets.iter().enumerate() {
                let weight = weights.get(target_index).copied().unwrap_or(0.0);
                if weight.abs() < 1e-6 {
                    continue;
                }
                for (vertex, delta) in mesh.vertices.iter_mut().zip(&target.positions) {
                    vertex.position[0] += delta[0] * weight;
                    vertex.position[1] += delta[1] * weight;
                    vertex.position[2] += delta[2] * weight;
                }
                for (vertex, delta) in mesh.vertices.iter_mut().zip(&target.normals) {
                    vertex.normal[0] += delta[0] * weight;
                    vertex.normal[1] += delta[1] * weight;
                    vertex.normal[2] += delta[2] * weight;
                }
            }
            let mut radius = 0.0f32;
            for vertex in &mut mesh.vertices {
                let normal = Vec3::from_array(vertex.normal).normalize_or_zero();
                vertex.normal = if normal.length_squared() > 0.5 {
                    normal.to_array()
                } else {
                    [0.0, 1.0, 0.0]
                };
                radius = radius.max(Vec3::from_array(vertex.position).length());
            }
            mesh.radius = radius;
            updates.push((part.mesh, mesh));
        }
        if signature == self.morph_signature {
            return;
        }
        for (mesh_id, mesh) in updates {
            assets.replace_model_mesh(mesh_id, mesh);
        }
        self.morph_signature = signature;
    }

    /// Drive morph weights from clip fractions without node TRS animation:
    /// each `(clip, 0..1)` samples that clip's weight channels at the matching
    /// time. Used by the interactive handbook to keep finished clips (Open,
    /// Page01, Page02) active at their endpoints while another page turns.
    pub fn set_clip_fractions(&mut self, assets: &mut Assets, clips: &[(&str, f32)]) {
        let model = assets.model(self.model);
        model.reset_weights(&mut self.weights);
        model.reset_pose(&mut self.poses);
        for (name, fraction) in clips {
            let Some(index) = model.animations.iter().position(|clip| clip.name == *name) else {
                continue;
            };
            let duration = model.animation_duration(index);
            let time = fraction.clamp(0.0, 1.0) * duration;
            model.sample_weights(index, time, &mut self.weights);
        }
        self.animation = None;
        self.overlays.clear();
        self.rebuild(assets);
        self.update_morphs(assets);
    }

    /// Sum of the currently sampled morph weights (test/debug).
    #[cfg(test)]
    pub fn morph_weight_sum(&self) -> f32 {
        self.weights.iter().flat_map(|weights| weights.iter()).sum()
    }

    fn rebuild(&mut self, assets: &Assets) {
        let model = assets.model(self.model);
        let poses = if self.node_offsets.is_empty() && self.node_scales.is_empty() {
            &self.poses
        } else {
            self.adjusted_poses.clone_from(&self.poses);
            for (&node, &offset) in &self.node_offsets {
                self.adjusted_poses[node].translation += offset;
            }
            for (&node, &scale) in &self.node_scales {
                self.adjusted_poses[node].scale *= scale;
            }
            &self.adjusted_poses
        };
        assets.write_world_matrices(self.model, poses, &mut self.world);
        for (index, set) in self.joint_sets.iter_mut().enumerate() {
            model.write_joint_matrices(index, &self.world, set);
        }
    }

    /// Animated visitors also occlude the floor behind them.
    pub fn occludes(&self, assets: &Assets, ray: crate::picking::Ray, distance: f32) -> bool {
        self.visible
            && self.parts.iter().any(|part| {
                if self.hidden_nodes.contains(&part.node) {
                    return false;
                }
                let joints = part.skin.map(|slot| self.joint_sets[slot].as_slice());
                let transform = if joints.is_some() {
                    self.transform
                } else {
                    self.node_world_transform(part.node) * part.mesh_transform
                };
                let double_sided = assets.pbr_material(part.material).double_sided;
                ray.mesh(assets, part.mesh, transform, joints, double_sided, distance)
                    .is_some()
            })
    }

    pub fn append_objects<'a>(&'a self, out: &mut Vec<PbrObject<'a>>) {
        if !self.visible {
            return;
        }
        let rim = if self.outlines.is_empty() {
            self.hover_fade.rim()
        } else {
            [0.0; 4]
        };
        for part in &self.parts {
            if self.hidden_nodes.contains(&part.node) {
                continue;
            }
            let motion = self
                .paper_motion
                .filter(|(node, _)| *node == part.node)
                .map(|(_, motion)| motion);
            let mesh = if motion.is_some() {
                part.mesh
            } else {
                part.settled_mesh.unwrap_or(part.mesh)
            };
            let mut object = match part.skin {
                Some(slot) => {
                    let object = PbrObject::new(mesh, part.material, self.transform)
                        .skinned(&self.joint_sets[slot])
                        .with_glow(rim)
                        .with_opacity(self.opacity);
                    if rim[3] > 0.001 {
                        object.with_outline()
                    } else {
                        object
                    }
                }
                None => {
                    let object = PbrObject::new(
                        mesh,
                        part.material,
                        self.node_world_transform(part.node) * part.mesh_transform,
                    )
                    .with_glow(rim)
                    .with_opacity(self.opacity);
                    if rim[3] > 0.001 {
                        object.with_outline()
                    } else {
                        object
                    }
                }
            };
            object.paper_motion = motion;
            object.motion_id = Some(part.motion_id);
            out.push(object);
        }
        if self.hover_fade.alpha() > 0.001 {
            out.extend(
                self.outlines
                    .iter()
                    .filter(|(node, _, _)| !self.hidden_nodes.contains(node))
                    .map(|&(node, mesh, material)| {
                        PbrObject::new(mesh, material, self.node_world_transform(node))
                            .with_glow(self.hover_fade.outline())
                            .with_opacity(self.opacity)
                            .as_outline()
                    }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pill_box_open_animation_moves_the_drawer() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut prop = ModelProp::spawn(
            &mut assets,
            &root.join("models/pill_box/pill_box.glb"),
            Mat4::IDENTITY,
            None,
        )
        .unwrap();
        let rest = prop.world.clone();
        assert!(prop.set_animation(&assets, "Open", false));
        prop.advance(0.5, &mut assets);
        assert_ne!(prop.world, rest, "the Drawer node is animated");
        assert!(prop.animation_time() > 0.0);
    }

    #[test]
    fn handbook_pairs_reverse_surfaces_without_losing_textures_or_morph_targets() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut book = ModelProp::spawn(
            &mut assets,
            &root.join("scenes/desk_handbook.glb"),
            Mat4::IDENTITY,
            None,
        )
        .unwrap();
        let page_count = book
            .parts
            .iter()
            .filter(|part| {
                assets
                    .pbr_material(part.material)
                    .name
                    .starts_with("Book page ")
            })
            .count();
        assert!(page_count > 0);
        let animated_meshes = book.morph_base.keys().copied().collect::<Vec<_>>();
        book.pair_book_pages(&mut assets);
        let pages: Vec<_> = book
            .parts
            .iter()
            .filter(|part| {
                assets
                    .pbr_material(part.material)
                    .name
                    .starts_with("Book page ")
            })
            .collect();
        assert_eq!(pages.len() * 2, page_count);
        let model = assets.model(book.model);
        assert!(
            pages
                .iter()
                .any(|part| book.morph_base.contains_key(&part.mesh))
        );
        for part in pages {
            let material = assets.pbr_material(part.material);
            let reverse = model.nodes[part.node]
                .primitives
                .iter()
                .find(|other| other.mesh != part.mesh)
                .unwrap();
            assert!(material.double_sided);
            assert!(material.back_face_texture.is_some());
            assert_eq!(
                material.back_face_texture,
                assets.pbr_material(reverse.material).base_color_texture
            );
            assert_eq!(
                book.morph_base.contains_key(&part.mesh),
                animated_meshes.contains(&part.mesh)
            );
        }
    }

    #[test]
    fn handbook_morph_targets_deform_the_book() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut book = ModelProp::spawn(
            &mut assets,
            &root.join("scenes/desk_handbook.glb"),
            Mat4::IDENTITY,
            None,
        )
        .unwrap();
        assert!(
            !book.morph_base.is_empty(),
            "the handbook has morph targets"
        );
        assert!(book.play(&assets, "Open", false, false));
        book.advance(0.75, &mut assets);
        assert!(
            book.morph_weight_sum() > 0.0,
            "the Open clip animates morph weights"
        );
        let moved = book.morph_base.iter().any(|(mesh_id, base)| {
            let deformed = assets.model_mesh(*mesh_id);
            deformed
                .vertices
                .iter()
                .zip(&base.vertices)
                .any(|(after, before)| {
                    (Vec3::from_array(after.position) - Vec3::from_array(before.position)).length()
                        > 1e-4
                })
        });
        assert!(moved, "morph targets move the cover/sheet vertices");
    }
}
