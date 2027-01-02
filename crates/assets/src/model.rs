//! Full model import for games: GLB and FBX with PBR materials, textures,
//! skeletons and skeletal animations. The older flat `Mesh`/`Material` API in
//! `lib.rs` stays available for the editor and simple scenes.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use serde::Deserialize;

use crate::Assets;

mod bounds;
#[cfg(not(target_arch = "wasm32"))]
mod fbx;
mod glb;
mod gradient;
mod packed;
pub use gradient::{ColorGradient, GradientView};
mod pose;
pub use bounds::MeshBounds;
pub(crate) use bounds::StoredMesh;
#[cfg(not(target_arch = "wasm32"))]
pub use fbx::motion::MotionTarget;
pub use pose::ModelPose;

type FileInputs = HashSet<PathBuf>;

#[derive(Clone)]
pub(crate) struct PaletteEntry {
    pub(crate) material: PbrMaterialId,
    pub(crate) inputs: FileInputs,
}

pub(crate) type MaterialPalette = HashMap<String, PaletteEntry>;

fn track_file(inputs: &mut FileInputs, path: &Path) -> Option<PathBuf> {
    // Also keep the requested path so restoring a missing input invalidates its users.
    let mut requested = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                requested.pop();
            }
            _ => requested.push(part.as_os_str()),
        }
    }
    inputs.insert(requested);
    let canonical = astrae_io::canonicalize(path).ok()?;
    inputs.insert(canonical.clone());
    Some(canonical)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModelId(pub usize);
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, Deserialize,
)]
pub struct ModelMeshId(pub usize);
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, Deserialize,
)]
pub struct PbrMaterialId(pub usize);
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, Deserialize,
)]
pub struct TextureId(pub usize);

#[derive(Default)]
pub(super) struct TextureRevision {
    version: u64,
    rows: std::ops::Range<u32>,
    mip_levels: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable, serde::Serialize, Deserialize)]
pub struct ModelVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub joints: [u16; 4],
    pub weights: [f32; 4],
    /// Optional per-vertex RGBA tint (white for ordinary imported models;
    /// procedural meshes can supply baked colors here).
    pub color: [f32; 4],
}

#[derive(Clone, Debug, Default, serde::Serialize, Deserialize)]
pub struct MorphTarget {
    /// Vertex position displacements (mesh space).
    pub positions: Vec<[f32; 3]>,
    /// Vertex normal displacements (mesh space).
    pub normals: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub struct ModelMesh {
    pub vertices: Vec<ModelVertex>,
    pub indices: Vec<u32>,
    /// Bounding sphere radius in mesh space.
    pub radius: f32,
    /// Morph targets (position/normal deltas) in mesh space.
    pub morph_targets: Vec<MorphTarget>,
    /// Default morph weights authored on the glTF mesh.
    pub default_weights: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
    Add,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, Deserialize)]
pub struct PbrMaterial {
    pub name: String,
    /// Linear RGB(A), multiplied with the base colour texture.
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// Dielectric reflectance control. A value of 0.5 gives F0 = 0.04.
    pub reflectance: f32,
    pub emissive: [f32; 3],
    pub base_color_texture: Option<TextureId>,
    /// Reverse-side albedo, sampled with mirrored U on a two-sided surface.
    pub back_face_texture: Option<TextureId>,
    pub metallic_roughness_texture: Option<TextureId>,
    pub emissive_texture: Option<TextureId>,
    pub normal_texture: Option<TextureId>,
    pub alpha_mode: AlphaMode,
    pub double_sided: bool,
    pub unlit: bool,
    pub tile_grid: Option<TileGrid>,
    /// Area-filter the base texture to preserve fine printed strokes.
    pub print_filter: bool,
    /// Width in pixels of an unlit gradient border drawn inside UV bounds.
    /// Vertex red interpolates between base RGB and emissive RGB in linear HDR.
    pub hover_border_width: f32,
    /// Procedural UV weave with a trim tinted by vertex RGB.
    pub woven_pattern: bool,
    /// Matte cloth with this many threads per UV unit. Zero disables the effect.
    pub cloth_threads: f32,
    /// Blend directional detail towards diffuse room light for painted surfaces.
    pub diffuse_fill: Option<DiffuseFill>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, Deserialize)]
pub struct DiffuseFill {
    /// Amount of the diffuse lighting blend, from 0 to 1.
    pub strength: f32,
    /// Fade in from zero to full strength between these mesh-local Y
    /// coordinates, before skinning. None applies the same fill everywhere.
    pub height_range: Option<[f32; 2]>,
}

/// Procedural grid in the world XZ plane. Dimensions are in metres.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, Deserialize)]
pub struct TileGrid {
    pub size: f32,
    pub joint_width: f32,
    pub grout_color: [f32; 3],
    pub grout_roughness: f32,
}

impl Default for PbrMaterial {
    fn default() -> Self {
        Self {
            name: "default".to_owned(),
            base_color: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.8,
            reflectance: 0.5,
            emissive: [0.0; 3],
            base_color_texture: None,
            back_face_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            alpha_mode: AlphaMode::Opaque,
            double_sided: false,
            unlit: false,
            tile_grid: None,
            print_filter: false,
            hover_border_width: 0.0,
            woven_pattern: false,
            cloth_threads: 0.0,
            diffuse_fill: None,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub struct Texture {
    pub label: String,
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8 pixels.
    pub rgba: Vec<u8>,
    pub srgb: bool,
}

#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub struct ModelPrimitive {
    pub mesh: ModelMeshId,
    pub material: PbrMaterialId,
}

#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub struct ModelNode {
    pub name: String,
    pub parent: Option<usize>,
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    /// Extra mesh-space transform (FBX geometry nodes, skinning offsets).
    pub mesh_transform: Mat4,
    pub primitives: Vec<ModelPrimitive>,
    pub skin: Option<usize>,
    pub visible: bool,
    /// Morph weights for this node (length = max morph targets of its meshes).
    pub weights: Vec<f32>,
}

#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub struct ModelSkin {
    /// Node indices of the joints, in skin order.
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<Mat4>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
pub enum AnimationInterpolation {
    Linear,
    Step,
}

#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub enum AnimationValues {
    Translations(Vec<Vec3>),
    Rotations(Vec<Quat>),
    Scales(Vec<Vec3>),
    /// Morph target weights, one vector per keyframe.
    Weights(Vec<Vec<f32>>),
}

#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub struct AnimationChannel {
    pub node: usize,
    pub times: Vec<f32>,
    pub values: AnimationValues,
    pub interpolation: AnimationInterpolation,
}

#[derive(Clone, Debug, serde::Serialize, Deserialize)]
pub struct ModelAnimation {
    pub name: String,
    pub channels: Vec<AnimationChannel>,
}

#[derive(Clone, Copy, Debug)]
pub struct NodePose {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

#[derive(Clone, Debug, Default, serde::Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    pub nodes: Vec<ModelNode>,
    pub skins: Vec<ModelSkin>,
    pub animations: Vec<ModelAnimation>,
}

/// Imported node graphs do not change during animation. Prepare their
/// evaluation order once, including GLB files that store children first.
pub(super) struct StoredModel {
    pub(super) model: Model,
    // Outfit variants share the imported animation tracks and node numbering.
    pub(super) clip_source: Option<ModelId>,
    // The exact bytes that supplied the clip indices (including duplicate names).
    animation_file: Option<(PathBuf, bevy_scene_format::Revision)>,
    order: Vec<usize>,
    // Unlike nodes outside the imported scene, hidden outfit parts keep
    // their material slots so toggling a layer never retargets an edit.
    hidden_garments: Vec<usize>,
}

fn parent_first(parents: impl ExactSizeIterator<Item = Option<usize>>) -> Result<Vec<usize>> {
    let parents: Vec<_> = parents.collect();
    let count = parents.len();
    let mut state = vec![0u8; count];
    let mut chain = Vec::new();
    let mut order = Vec::with_capacity(count);
    for start in 0..count {
        let mut current = Some(start);
        while let Some(node) = current {
            ensure!(node < count, "missing model node {node}");
            if state[node] == 2 {
                break;
            }
            ensure!(state[node] == 0, "cycle in model hierarchy at node {node}");
            state[node] = 1;
            chain.push(node);
            current = parents[node];
        }
        while let Some(node) = chain.pop() {
            state[node] = 2;
            order.push(node);
        }
    }
    Ok(order)
}

impl ModelNode {
    fn rest_pose(&self) -> NodePose {
        NodePose {
            translation: self.translation,
            rotation: self.rotation,
            scale: self.scale,
        }
    }

    pub fn local_matrix(&self, pose: &NodePose) -> Mat4 {
        Mat4::from_scale_rotation_translation(pose.scale, pose.rotation, pose.translation)
    }
}

impl Model {
    pub fn rest_pose(&self) -> Vec<NodePose> {
        self.nodes.iter().map(ModelNode::rest_pose).collect()
    }

    pub fn reset_pose(&self, poses: &mut [NodePose]) {
        debug_assert_eq!(poses.len(), self.nodes.len());
        for (pose, node) in poses.iter_mut().zip(&self.nodes) {
            *pose = node.rest_pose();
        }
    }

    pub fn animation_duration(&self, animation: usize) -> f32 {
        self.animations
            .get(animation)
            .map(ModelAnimation::duration)
            .unwrap_or(0.0)
    }

    /// Default morph weights for every node (from node/mesh defaults).
    pub fn rest_weights(&self) -> Vec<Vec<f32>> {
        self.nodes.iter().map(|node| node.weights.clone()).collect()
    }

    pub fn reset_weights(&self, weights: &mut [Vec<f32>]) {
        debug_assert_eq!(weights.len(), self.nodes.len());
        for (values, node) in weights.iter_mut().zip(&self.nodes) {
            values.clone_from(&node.weights);
        }
    }

    /// Sample morph-target weight animations at `time` seconds. Channels that
    /// are not weight animations are ignored; nodes without weights are left
    /// untouched.
    pub fn sample_weights(&self, animation: usize, time: f32, weights: &mut [Vec<f32>]) {
        let Some(animation) = self.animations.get(animation) else {
            return;
        };
        for channel in &animation.channels {
            let AnimationValues::Weights(values) = &channel.values else {
                continue;
            };
            let Some(target) = weights.get_mut(channel.node) else {
                continue;
            };
            if values.is_empty() {
                continue;
            }
            let (a, b, alpha) = sample_index(&channel.times, time);
            let left = &values[a.min(values.len() - 1)];
            let right = &values[b.min(values.len() - 1)];
            target.resize(left.len(), 0.0);
            for (index, weight) in target.iter_mut().enumerate() {
                let l = left.get(index).copied().unwrap_or(0.0);
                let r = right.get(index).copied().unwrap_or(l);
                *weight = match channel.interpolation {
                    AnimationInterpolation::Step => l,
                    AnimationInterpolation::Linear => l + (r - l) * alpha,
                };
            }
        }
    }

    /// Apply `animation` at `time` seconds onto `poses` (start from
    /// [`Model::rest_pose`]). Out-of-range times clamp to the ends of the clip.
    pub fn sample_animation(&self, animation: usize, time: f32, poses: &mut [NodePose]) {
        let Some(animation) = self.animations.get(animation) else {
            return;
        };
        animation.apply_transforms(time, poses);
    }

    /// World-space transforms for every node at the given local poses.
    pub fn world_matrices(&self, poses: &[NodePose]) -> Vec<Mat4> {
        let order = parent_first(self.nodes.iter().map(|n| n.parent))
            .expect("model nodes must form a forest");
        let mut result = Vec::new();
        self.evaluate(poses, &order, &mut result);
        result
    }
}

impl ModelAnimation {
    pub fn duration(&self) -> f32 {
        self.channels
            .iter()
            .filter_map(|channel| channel.times.last().copied())
            .fold(0., f32::max)
    }

    fn apply_transforms(&self, time: f32, poses: &mut [NodePose]) {
        for channel in &self.channels {
            let Some(pose) = poses.get_mut(channel.node) else {
                continue;
            };
            match &channel.values {
                AnimationValues::Translations(values) => {
                    pose.translation =
                        sample_vec3(&channel.times, values, channel.interpolation, time);
                }
                AnimationValues::Rotations(values) => {
                    pose.rotation =
                        sample_quat(&channel.times, values, channel.interpolation, time);
                }
                AnimationValues::Weights(_) => {}
                AnimationValues::Scales(values) => {
                    pose.scale = sample_vec3(&channel.times, values, channel.interpolation, time);
                }
            }
        }
    }
}

impl Model {
    fn evaluate(&self, poses: &[NodePose], order: &[usize], world: &mut Vec<Mat4>) {
        world.resize(self.nodes.len(), Mat4::IDENTITY);
        for &i in order {
            let node = &self.nodes[i];
            let local = node.local_matrix(&poses[i]);
            world[i] = match node.parent {
                Some(parent) => world[parent] * local,
                None => local,
            };
        }
    }

    /// Skinning matrices for one skin: joint_world * inverse_bind.
    pub fn joint_matrices(&self, skin: usize, world: &[Mat4]) -> Vec<Mat4> {
        let mut result = Vec::new();
        self.write_joint_matrices(skin, world, &mut result);
        result
    }

    pub fn write_joint_matrices(&self, skin: usize, world: &[Mat4], out: &mut Vec<Mat4>) {
        out.clear();
        let Some(skin) = self.skins.get(skin) else {
            return;
        };
        out.extend(skin.joints.iter().enumerate().map(|(index, &joint)| {
            let world = world.get(joint).copied().unwrap_or(Mat4::IDENTITY);
            let bind = skin
                .inverse_bind
                .get(index)
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            world * bind
        }));
    }
}

fn pick<T>(values: Vec<T>, cubic: bool) -> Vec<T> {
    if cubic {
        values.into_iter().skip(1).step_by(3).collect()
    } else {
        values
    }
}

fn sample_index(times: &[f32], time: f32) -> (usize, usize, f32) {
    if times.len() < 2 || time <= times[0] {
        return (0, 0, 0.0);
    }
    let last = times.len() - 1;
    if time >= times[last] {
        return (last, last, 0.0);
    }
    let mut low = 0usize;
    let mut high = last;
    while high - low > 1 {
        let middle = (low + high) / 2;
        if times[middle] <= time {
            low = middle;
        } else {
            high = middle;
        }
    }
    let span = times[high] - times[low];
    let alpha = if span > 0.0 {
        ((time - times[low]) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (low, high, alpha)
}

fn sample_vec3(
    times: &[f32],
    values: &[Vec3],
    interpolation: AnimationInterpolation,
    time: f32,
) -> Vec3 {
    if values.is_empty() {
        return Vec3::ZERO;
    }
    let (a, b, alpha) = sample_index(times, time);
    let left = values.get(a).copied().unwrap_or(Vec3::ZERO);
    match interpolation {
        AnimationInterpolation::Step => left,
        AnimationInterpolation::Linear => {
            let right = values.get(b).copied().unwrap_or(left);
            left.lerp(right, alpha)
        }
    }
}

fn sample_quat(
    times: &[f32],
    values: &[Quat],
    interpolation: AnimationInterpolation,
    time: f32,
) -> Quat {
    if values.is_empty() {
        return Quat::IDENTITY;
    }
    let (a, b, alpha) = sample_index(times, time);
    let left = values.get(a).copied().unwrap_or(Quat::IDENTITY);
    match interpolation {
        AnimationInterpolation::Step => left,
        AnimationInterpolation::Linear => {
            let right = values.get(b).copied().unwrap_or(left);
            left.normalize().slerp(right.normalize(), alpha)
        }
    }
}

/// Static scenes need geometry and material factors. The full player also
/// loads texture pixels for PBR rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ModelPayload {
    Geometry,
    SceneTextures,
    Textures,
}

impl Assets {
    pub fn add_model_mesh(&mut self, mesh: ModelMesh) -> ModelMeshId {
        let id = ModelMeshId(self.model_meshes.len());
        self.model_meshes.push(StoredMesh::new(mesh, 0));
        self.pbr_revision = self.pbr_revision.wrapping_add(1);
        id
    }

    /// Replace a mesh in place (used for CPU-skinned, morphed or deformed
    /// geometry) and bump its revision so the renderer re-uploads it.
    pub fn replace_model_mesh(&mut self, id: ModelMeshId, mesh: ModelMesh) -> bool {
        let Some(slot) = self.model_meshes.get_mut(id.0) else {
            return false;
        };
        *slot = StoredMesh::new(mesh, slot.version.wrapping_add(1));
        self.pbr_revision = self.pbr_revision.wrapping_add(1);
        true
    }

    pub fn secondary_uvs(&self, mesh: ModelMeshId) -> Option<&[[f32; 2]]> {
        self.secondary_uvs.get(&mesh).map(Vec::as_slice)
    }

    pub fn set_secondary_uvs(&mut self, mesh: ModelMeshId, coords: Vec<[f32; 2]>) {
        if coords.len() == self.model_mesh(mesh).vertices.len()
            && coords.iter().flatten().all(|x| x.is_finite())
        {
            self.secondary_uvs.insert(mesh, coords);
            self.pbr_revision = self.pbr_revision.wrapping_add(1);
            self.model_meshes[mesh.0].version = self.pbr_revision;
        }
    }

    pub fn model_mesh_version(&self, id: ModelMeshId) -> u64 {
        self.model_meshes.get(id.0).map_or(0, |mesh| mesh.version)
    }

    pub fn add_pbr_material(&mut self, material: PbrMaterial) -> PbrMaterialId {
        let id = PbrMaterialId(self.pbr_materials.len());
        self.pbr_materials.push(material);
        self.pbr_revision = self.pbr_revision.wrapping_add(1);
        id
    }

    pub fn add_texture(&mut self, texture: Texture) -> TextureId {
        let id = TextureId(self.textures.len());
        self.textures.push(texture);
        self.texture_versions.push(TextureRevision::default());
        self.pbr_revision = self.pbr_revision.wrapping_add(1);
        id
    }

    pub fn hidden_garment(&self, id: ModelId, node: usize) -> bool {
        self.models[id.0].hidden_garments.contains(&node)
    }

    pub fn model(&self, id: ModelId) -> &Model {
        &self.models[id.0].model
    }

    /// Model containing the animation tracks for this scene instance. A wardrobe
    /// changes visibility only, so its clips can be sampled on the original rig.
    pub fn animation_source(&self, id: ModelId) -> ModelId {
        self.models[id.0].clip_source.unwrap_or(id)
    }

    pub fn animation_file(&self, id: ModelId) -> Option<(&Path, bevy_scene_format::Revision)> {
        self.models[self.animation_source(id).0]
            .animation_file
            .as_ref()
            .map(|(path, revision)| (path.as_path(), *revision))
    }

    /// Apply an already committed clip-only edit to each cached scene and payload
    /// of this file. The meshes, skeleton, material handles and GPU data stay valid.
    pub fn forget_animation(
        &mut self,
        path: &Path,
        before: bevy_scene_format::Revision,
        after: bevy_scene_format::Revision,
        clip: usize,
    ) -> Vec<ModelId> {
        let mut changed = Vec::new();
        for (i, stored) in self.models.iter_mut().enumerate() {
            if let Some((source, version)) = &mut stored.animation_file
                && *source == path
                && *version == before
                && clip < stored.model.animations.len()
            {
                stored.model.animations.remove(clip);
                *version = after;
                changed.push(ModelId(i));
            }
        }
        changed
    }

    /// Evaluate a frame using the immutable import order and caller's buffer.
    pub fn write_world_matrices(&self, id: ModelId, poses: &[NodePose], world: &mut Vec<Mat4>) {
        let stored = &self.models[id.0];
        stored.model.evaluate(poses, &stored.order, world);
    }

    pub fn model_mesh(&self, id: ModelMeshId) -> &ModelMesh {
        &self.model_meshes[id.0].mesh
    }

    pub fn pbr_material(&self, id: PbrMaterialId) -> &PbrMaterial {
        &self.pbr_materials[id.0]
    }

    pub fn texture(&self, id: TextureId) -> &Texture {
        &self.textures[id.0]
    }

    /// Replace RGBA8 pixels while keeping the texture's size, format and ID.
    pub fn update_texture_pixels(&mut self, id: TextureId, rgba: Vec<u8>) -> bool {
        let Some(texture) = self.textures.get_mut(id.0) else {
            return false;
        };
        if rgba.len() != texture.rgba.len() {
            return false;
        }
        texture.rgba = rgba;
        let revision = &mut self.texture_versions[id.0];
        revision.version = revision.version.wrapping_add(1);
        revision.rows = 0..texture.height;
        self.pbr_revision = self.pbr_revision.wrapping_add(1);
        true
    }

    /// Borrow the RGBA8 pixels of full scanlines. The next upload can then
    /// skip the rest of the image, e.g. when only a line of text changed.
    pub fn edit_texture_rows(
        &mut self,
        id: TextureId,
        rows: std::ops::Range<u32>,
    ) -> Option<&mut [u8]> {
        let texture = self.textures.get_mut(id.0)?;
        if rows.is_empty() || rows.end > texture.height {
            return None;
        }
        let stride = (texture.width as usize).checked_mul(4)?;
        let start = stride.checked_mul(rows.start as usize)?;
        let end = stride.checked_mul(rows.end as usize)?;
        let pixels = texture.rgba.get_mut(start..end)?;
        let revision = &mut self.texture_versions[id.0];
        revision.version = revision.version.wrapping_add(1);
        revision.rows = rows;
        self.pbr_revision = self.pbr_revision.wrapping_add(1);
        Some(pixels)
    }

    pub fn texture_version(&self, id: TextureId) -> u64 {
        self.texture_versions[id.0].version
    }

    /// Request a full mip chain for this colour map. Editable surfaces such
    /// as printed pages stay at a single level unless explicitly opted in.
    pub fn enable_texture_mipmaps(&mut self, id: TextureId) {
        self.set_texture_mip_levels(id, u32::MAX);
    }

    /// Cap the chain for atlases where coarser levels would mix UV islands.
    /// One level restores ordinary unfiltered storage.
    pub fn set_texture_mip_levels(&mut self, id: TextureId, levels: u32) {
        let texture = self.texture(id);
        let maximum = 1 + texture.width.max(texture.height).max(1).ilog2();
        let levels = levels.clamp(1, maximum);
        if self.texture_mip_levels(id) != levels {
            self.texture_versions[id.0].mip_levels = levels;
            self.pbr_revision = self.pbr_revision.wrapping_add(1);
        }
    }

    pub fn texture_mip_levels(&self, id: TextureId) -> u32 {
        self.texture_versions[id.0].mip_levels.max(1)
    }

    /// A renderer can skip revisions while another room or window is active.
    /// Only the immediately preceding revision can use the latest dirty rows.
    pub fn texture_changed_rows(&self, id: TextureId, previous: u64) -> std::ops::Range<u32> {
        let revision = &self.texture_versions[id.0];
        if revision.version == previous {
            0..0
        } else if revision.version == previous.wrapping_add(1) {
            revision.rows.clone()
        } else {
            0..self.textures[id.0].height
        }
    }

    pub fn model_ids(&self) -> std::ops::Range<usize> {
        0..self.models.len()
    }

    pub fn model_mesh_ids(&self) -> std::ops::Range<usize> {
        0..self.model_meshes.len()
    }

    pub fn pbr_material_ids(&self) -> std::ops::Range<usize> {
        0..self.pbr_materials.len()
    }

    pub fn texture_ids(&self) -> std::ops::Range<usize> {
        0..self.textures.len()
    }

    /// Load an image file as a texture. Repeated loads of the same path and
    /// colour space share one texture.
    pub fn load_texture_file(&mut self, path: &Path, srgb: bool) -> Result<TextureId> {
        let canonical = astrae_io::canonicalize(path)
            .with_context(|| format!("resolving texture {}", path.display()))?;
        self.load_canonical_texture(canonical, srgb)
    }

    fn load_canonical_texture(&mut self, canonical: PathBuf, srgb: bool) -> Result<TextureId> {
        let key = (canonical.clone(), srgb);
        if let Some(id) = self.texture_paths.get(&key) {
            return Ok(*id);
        }
        let image = crate::images::load(&canonical)
            .with_context(|| format!("decoding texture {}", canonical.display()))?;
        let rgba = image.to_rgba8();
        let (width, height) = rgba.dimensions();
        let id = self.add_texture(Texture {
            label: canonical.display().to_string(),
            width,
            height,
            rgba: rgba.into_raw(),
            srgb,
        });
        self.texture_paths.insert(key, id);
        Ok(id)
    }

    /// Load a model from a GLB or FBX file. Textures are resolved relative to
    /// the model file. FBX rules, profiles and palette textures use paths
    /// relative to the asset root.
    pub fn load_model(&mut self, path: &Path) -> Result<ModelId> {
        let canonical = super::canonical_path(path)?;
        self.load_canonical_model(&canonical, ModelPayload::Textures)
    }

    pub(crate) fn load_canonical_model(
        &mut self,
        canonical: &Path,
        payload: ModelPayload,
    ) -> Result<ModelId> {
        self.load_selected_model(canonical, payload, None)
    }

    /// Load an authored subscene, such as an alternate FBX assembly.
    pub fn load_model_scene(&mut self, path: &Path, scene: usize) -> Result<ModelId> {
        self.load_selected_model(
            &super::canonical_path(path)?,
            ModelPayload::Textures,
            Some(scene),
        )
    }

    /// Keep the cached import intact. Only draw visibility differs between
    /// outfits, and all variants share vertex buffers and texture handles.
    pub fn load_node_mesh(
        &mut self,
        path: &Path,
        character: Option<&crate::authoring::Character>,
    ) -> Result<crate::MeshId> {
        let Some(character) = character else {
            return self.load_scene_mesh(path);
        };
        let id = self.load_character_view(path, character)?;
        let mesh = self.static_mesh(id)?;
        let mesh = self.add_mesh(mesh);
        self.scene_geometry.insert(mesh, id);
        self.scene_models.insert(mesh, Some(id));
        Ok(mesh)
    }

    /// A static instance uses the same outfit as the editable source.
    pub fn load_character_view(
        &mut self,
        path: &Path,
        character: &crate::authoring::Character,
    ) -> Result<ModelId> {
        let source = self.load_selected_model(
            &super::canonical_path(path)?,
            ModelPayload::SceneTextures,
            Some(character.model_scene),
        )?;
        let original = &self.models[source.0];
        let mut model = Model {
            name: original.model.name.clone(),
            nodes: original.model.nodes.clone(),
            skins: original.model.skins.clone(),
            animations: Vec::new(),
        };
        let mut hidden_garments = Vec::new();
        for garment in &character.wardrobe {
            let index = model
                .nodes
                .iter()
                .position(|node| node.visible && node.name == garment.node)
                .with_context(|| format!("Missing wardrobe node {}", garment.node))?;
            if !garment.worn {
                model.nodes[index].visible = false;
                hidden_garments.push(index);
            }
        }
        let id = ModelId(self.models.len());
        self.models.push(StoredModel {
            model,
            clip_source: Some(source),
            animation_file: None,
            order: original.order.clone(),
            hidden_garments,
        });
        Ok(id)
    }

    fn load_selected_model(
        &mut self,
        canonical: &Path,
        payload: ModelPayload,
        scene: Option<usize>,
    ) -> Result<ModelId> {
        let key = (canonical.to_owned(), payload, scene);
        if let Some(id) = self.model_paths.get(&key) {
            return Ok(*id);
        }
        use crate::files::ModelFormat;
        let format = ModelFormat::of_path(canonical)
            .with_context(|| format!("unsupported model format: {}", canonical.display()))?;
        let bytes = astrae_io::read(canonical)
            .with_context(|| format!("reading model {}", canonical.display()))?;
        let name = canonical
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut inputs = FileInputs::new();
        let decoded = match format {
            ModelFormat::Glb => self.decode_glb(canonical, &bytes, payload, scene, &mut inputs),
            ModelFormat::Fbx => {
                self.decode_fbx(canonical, &bytes, payload, scene.unwrap_or(0), &mut inputs)
            }
        };
        self.model_inputs
            .entry(canonical.to_owned())
            .or_default()
            .extend(inputs);
        let mut model = decoded?;
        model.name = name;
        let id = ModelId(self.models.len());
        let order = parent_first(model.nodes.iter().map(|n| n.parent))
            .with_context(|| format!("loading node hierarchy of {}", canonical.display()))?;
        self.models.push(StoredModel {
            animation_file: (!model.animations.is_empty()).then(|| {
                (
                    canonical.to_owned(),
                    bevy_scene_format::Revision::of(&bytes),
                )
            }),
            model,
            clip_source: None,
            order,
            hidden_garments: Vec::new(),
        });
        self.model_paths.insert(key, id);
        Ok(id)
    }
}

pub fn references_external_texture(path: &Path, target: &Path) -> Result<bool> {
    Ok(external_texture_paths(path)?
        .iter()
        .any(|texture| texture == target))
}

/// Existing external images referenced by the model, resolved to canonical paths.
/// Embedded textures have no separate file dependency.
pub fn external_texture_paths(path: &Path) -> Result<Vec<PathBuf>> {
    use crate::files::ModelFormat;
    let Some(format) = ModelFormat::of_path(path) else {
        return Ok(Vec::new());
    };
    let bytes = astrae_io::read(path)?;
    let parent = path.parent().unwrap_or(Path::new("."));
    let canonical = |relative: &str| {
        astrae_io::canonicalize(parent.join(relative))
            .ok()
            .filter(|path| astrae_io::is_file(path))
    };
    match format {
        ModelFormat::Glb => {
            let sanitized = glb::sanitize_glb(&bytes);
            let model = gltf::Gltf::from_slice(sanitized.as_deref().unwrap_or(&bytes))?;
            Ok(model
                .images()
                .filter_map(|image| {
                    if let gltf::image::Source::Uri { uri, .. } = image.source() {
                        canonical(&uri.replace("%20", " "))
                    } else {
                        None
                    }
                })
                .collect())
        }
        ModelFormat::Fbx => {
            #[cfg(target_arch = "wasm32")]
            return Ok(Vec::new());
            #[cfg(not(target_arch = "wasm32"))]
            {
                let model = ufbx::load_memory(
                    &bytes,
                    ufbx::LoadOpts {
                        file_format: ufbx::FileFormat::Fbx,
                        ignore_geometry: true,
                        ignore_animation: true,
                        load_external_files: false,
                        node_depth_limit: 256,
                        ..Default::default()
                    },
                )
                .map_err(|error| {
                    anyhow::anyhow!("reading FBX {}: {}", path.display(), error.description)
                })?;
                let model: &ufbx::Scene = &model;
                Ok(model
                    .textures
                    .iter()
                    .filter(|texture| {
                        texture.content.is_empty()
                            && texture
                                .video
                                .as_deref()
                                .is_none_or(|video| video.content.is_empty())
                    })
                    .filter_map(|texture| canonical(&texture.relative_filename.replace('\\', "/")))
                    .collect())
            }
        }
    }
}

#[cfg(test)]
mod hierarchy_tests {
    use super::*;

    #[test]
    fn model_nodes_are_evaluated_once_after_their_parents() {
        assert_eq!(
            parent_first([Some(3), Some(0), None, None, Some(3)].into_iter()).unwrap(),
            [3, 0, 1, 2, 4]
        );
        assert!(parent_first([Some(1), Some(0)].into_iter()).is_err());
        assert!(parent_first([Some(9), None].into_iter()).is_err());
    }
}
