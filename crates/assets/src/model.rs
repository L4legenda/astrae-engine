//! Full model import for games: GLB and FBX with PBR materials, textures,
//! skeletons and skeletal animations. The older flat `Mesh`/`Material` API in
//! `lib.rs` stays available for the editor and simple scenes.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use serde::Deserialize;

use crate::Assets;

mod bounds;
mod hospital;
pub use bounds::MeshBounds;
pub(crate) use bounds::StoredMesh;

type FileInputs = HashSet<PathBuf>;

#[derive(Clone)]
pub(crate) struct PaletteEntry {
    pub(crate) material: PbrMaterialId,
    pub(crate) inputs: FileInputs,
}

pub(crate) type MaterialPalette = HashMap<String, PaletteEntry>;

struct GlbTextures<'a> {
    blob: &'a [u8],
    base: &'a Path,
    ids: HashMap<(usize, bool), TextureId>,
    inputs: &'a mut FileInputs,
}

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
    let canonical = path.canonicalize().ok()?;
    inputs.insert(canonical.clone());
    Some(canonical)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModelId(pub usize);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModelMeshId(pub usize);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PbrMaterialId(pub usize);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub usize);

#[derive(Default)]
pub(super) struct TextureRevision {
    version: u64,
    rows: std::ops::Range<u32>,
    mip_levels: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct ModelVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub joints: [u16; 4],
    pub weights: [f32; 4],
    /// Optional per-vertex RGBA tint (white for ordinary imported models;
    /// hologram marker geometry carries baked colors here).
    pub color: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub struct MorphTarget {
    /// Vertex position displacements (mesh space).
    pub positions: Vec<[f32; 3]>,
    /// Vertex normal displacements (mesh space).
    pub normals: Vec<[f32; 3]>,
}

#[derive(Clone, Debug)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
    Add,
}

#[derive(Clone, Debug, PartialEq)]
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
    pub hover_border_width: f32,
    /// Add the UV weave, checker and trim of the fabric swatch.
    pub woven_pattern: bool,
}

/// Procedural grid in the world XZ plane. Dimensions are in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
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
        }
    }
}

#[derive(Clone, Debug)]
pub struct Texture {
    pub label: String,
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8 pixels.
    pub rgba: Vec<u8>,
    pub srgb: bool,
}

#[derive(Clone, Debug)]
pub struct ModelPrimitive {
    pub mesh: ModelMeshId,
    pub material: PbrMaterialId,
}

#[derive(Clone, Debug)]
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

#[derive(Clone, Debug)]
pub struct ModelSkin {
    /// Node indices of the joints, in skin order.
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<Mat4>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationInterpolation {
    Linear,
    Step,
}

#[derive(Clone, Debug)]
pub enum AnimationValues {
    Translations(Vec<Vec3>),
    Rotations(Vec<Quat>),
    Scales(Vec<Vec3>),
    /// Morph target weights, one vector per keyframe.
    Weights(Vec<Vec<f32>>),
}

#[derive(Clone, Debug)]
pub struct AnimationChannel {
    pub node: usize,
    pub times: Vec<f32>,
    pub values: AnimationValues,
    pub interpolation: AnimationInterpolation,
}

#[derive(Clone, Debug)]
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

#[derive(Clone, Debug, Default)]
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
    order: Vec<usize>,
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
            .map(|animation| {
                animation
                    .channels
                    .iter()
                    .filter_map(|channel| channel.times.last().copied())
                    .fold(0.0f32, f32::max)
            })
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
        for channel in &animation.channels {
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

    /// World-space transforms for every node at the given local poses.
    pub fn world_matrices(&self, poses: &[NodePose]) -> Vec<Mat4> {
        let order = parent_first(self.nodes.iter().map(|n| n.parent))
            .expect("model nodes must form a forest");
        let mut result = Vec::new();
        self.evaluate(poses, &order, &mut result);
        result
    }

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

    pub fn model(&self, id: ModelId) -> &Model {
        &self.models[id.0].model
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
        let canonical = path
            .canonicalize()
            .with_context(|| format!("resolving texture {}", path.display()))?;
        self.load_canonical_texture(canonical, srgb)
    }

    fn load_canonical_texture(&mut self, canonical: PathBuf, srgb: bool) -> Result<TextureId> {
        let key = (canonical.clone(), srgb);
        if let Some(id) = self.texture_paths.get(&key) {
            return Ok(*id);
        }
        let bytes = std::fs::read(&canonical)
            .with_context(|| format!("reading texture {}", canonical.display()))?;
        let image = image::load_from_memory(&bytes)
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
    /// the model file; an optional FBX palette is resolved from the project's
    /// `assets` directory.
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

    /// Load an authored subscene, e.g. Scene1 of a hospital assembly.
    pub fn load_model_scene(&mut self, path: &Path, scene: usize) -> Result<ModelId> {
        self.load_selected_model(
            &super::canonical_path(path)?,
            ModelPayload::Textures,
            Some(scene),
        )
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
        let bytes = std::fs::read(canonical)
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
        self.models.push(StoredModel { model, order });
        self.model_paths.insert(key, id);
        Ok(id)
    }

    fn decode_glb(
        &mut self,
        path: &Path,
        bytes: &[u8],
        payload: ModelPayload,
        scene: Option<usize>,
        inputs: &mut FileInputs,
    ) -> Result<Model> {
        let sanitized = sanitize_glb(bytes);
        let document =
            gltf::Gltf::from_slice(sanitized.as_deref().unwrap_or(bytes)).context("parsing GLB")?;
        let blob = document
            .blob
            .as_deref()
            .context("expected a GLB binary chunk")?;
        ensure!(
            document.buffers().all(
                |buffer| matches!(buffer.source(), gltf::buffer::Source::Bin)
                    && buffer.length() <= blob.len()
            ),
            "expected embedded GLB geometry buffers"
        );
        let mut textures = GlbTextures {
            blob,
            base: path.parent().unwrap_or(Path::new(".")),
            ids: HashMap::new(),
            inputs,
        };
        let mut material_cache: HashMap<usize, PbrMaterialId> = HashMap::new();
        let default_material = self.add_pbr_material(PbrMaterial::default());
        for material in document.materials() {
            let index = material.index().unwrap_or(0);
            let id = self.glb_material(&material, &mut textures, payload);
            material_cache.insert(index, id);
        }

        let mut parents: Vec<Option<usize>> = vec![None; document.nodes().count()];
        for node in document.nodes() {
            for child in node.children() {
                ensure!(
                    parents[child.index()].replace(node.index()).is_none(),
                    "GLB node has multiple parents"
                );
            }
        }
        let reachable = |mut pending: Vec<gltf::Node<'_>>| {
            let mut visited = vec![false; parents.len()];
            while let Some(node) = pending.pop() {
                if !std::mem::replace(&mut visited[node.index()], true) {
                    pending.extend(node.children());
                }
            }
            visited
        };
        let roots = document
            .nodes()
            .filter(|node| parents[node.index()].is_none())
            .collect();
        ensure!(
            reachable(roots).iter().all(|visited| *visited),
            "GLB node hierarchy contains a cycle"
        );
        // Exporters may leave orphaned mesh nodes outside the default scene.
        // Preserve node numbers for animation channels but never display those props.
        let scene = if let Some(index) = scene {
            Some(
                document
                    .scenes()
                    .nth(index)
                    .with_context(|| format!("No Scene{index} in {}", path.display()))?,
            )
        } else {
            document
                .default_scene()
                .or_else(|| document.scenes().next())
        };
        let visible = scene.map(|scene| reachable(scene.nodes().collect()));

        let mut nodes = Vec::with_capacity(document.nodes().len());
        for node in document.nodes() {
            let (translation, rotation, scale) = node.transform().decomposed();
            let mut primitives = Vec::new();
            let mut mesh_weights: Vec<f32> = Vec::new();
            if let Some(mesh) = node.mesh() {
                if let Some(weights) = mesh.weights() {
                    mesh_weights = weights.to_vec();
                }
                for primitive in mesh.primitives() {
                    ensure!(
                        primitive.mode() == gltf::mesh::Mode::Triangles,
                        "GLB {}: unsupported primitive mode",
                        path.display()
                    );
                    let reader = primitive.reader(|_| Some(blob));
                    let Some(positions) = reader.read_positions() else {
                        continue;
                    };
                    let positions: Vec<[f32; 3]> = positions.collect();
                    let normals: Option<Vec<[f32; 3]>> =
                        reader.read_normals().map(|normals| normals.collect());
                    let uvs: Option<Vec<[f32; 2]>> = reader
                        .read_tex_coords(0)
                        .map(|uvs| uvs.into_f32().collect());
                    let joints: Option<Vec<[u16; 4]>> = reader
                        .read_joints(0)
                        .map(|joints| joints.into_u16().collect());
                    let weights: Option<Vec<[f32; 4]>> = reader
                        .read_weights(0)
                        .map(|weights| weights.into_f32().collect());
                    let indices: Vec<u32> = reader
                        .read_indices()
                        .map(|indices| indices.into_u32().collect())
                        .unwrap_or_else(|| (0..positions.len() as u32).collect());
                    ensure!(
                        !positions.is_empty()
                            && positions.iter().all(|p| Vec3::from_array(*p).is_finite())
                            && !indices.is_empty()
                            && indices.len().is_multiple_of(3)
                            && indices
                                .iter()
                                .all(|&index| (index as usize) < positions.len()),
                        "GLB {}: invalid triangle geometry",
                        path.display()
                    );
                    let mut vertices = Vec::with_capacity(positions.len());
                    for (index, position) in positions.iter().enumerate() {
                        let normal = normals
                            .as_ref()
                            .and_then(|normals| normals.get(index))
                            .map(|normal| Vec3::from_array(*normal).normalize_or_zero())
                            .filter(|normal| normal.length_squared() > 0.5)
                            .unwrap_or(Vec3::Y);
                        let uv = uvs
                            .as_ref()
                            .and_then(|uvs| uvs.get(index))
                            .copied()
                            .unwrap_or([0.0, 0.0]);
                        let mut joint = joints
                            .as_ref()
                            .and_then(|joints| joints.get(index))
                            .copied()
                            .unwrap_or([0; 4]);
                        let mut weight = weights
                            .as_ref()
                            .and_then(|weights| weights.get(index))
                            .copied()
                            .unwrap_or([1.0, 0.0, 0.0, 0.0]);
                        let sum: f32 = weight.iter().sum();
                        if sum > 1e-6 {
                            for value in &mut weight {
                                *value /= sum;
                            }
                        } else {
                            weight = [1.0, 0.0, 0.0, 0.0];
                            joint = [0; 4];
                        }
                        vertices.push(ModelVertex {
                            position: *position,
                            normal: normal.to_array(),
                            uv,
                            joints: joint,
                            weights: weight,
                            color: [1.0, 1.0, 1.0, 1.0],
                        });
                    }
                    if normals.is_none() {
                        compute_normals(&mut vertices, &indices);
                    }
                    let morph_targets: Vec<MorphTarget> = primitive
                        .reader(|_| Some(blob))
                        .read_morph_targets()
                        .map(|(positions, normals, _tangents)| {
                            let positions: Vec<[f32; 3]> =
                                positions.map(|values| values.collect()).unwrap_or_default();
                            let normals: Vec<[f32; 3]> =
                                normals.map(|values| values.collect()).unwrap_or_default();
                            let normals = if normals.len() == positions.len() {
                                normals
                            } else {
                                vec![[0.0; 3]; positions.len()]
                            };
                            MorphTarget { positions, normals }
                        })
                        .collect();
                    let radius = vertices
                        .iter()
                        .map(|vertex| Vec3::from_array(vertex.position).length())
                        .fold(0.0f32, f32::max);
                    let default_weights = if mesh_weights.len() == morph_targets.len() {
                        mesh_weights.clone()
                    } else {
                        vec![0.0; morph_targets.len()]
                    };
                    let mesh = self.add_model_mesh(ModelMesh {
                        vertices,
                        indices,
                        radius,
                        morph_targets,
                        default_weights,
                    });
                    let material = primitive
                        .material()
                        .index()
                        .and_then(|index| material_cache.get(&index).copied())
                        .unwrap_or(default_material);
                    primitives.push(ModelPrimitive { mesh, material });
                }
            }
            let target_count = primitives
                .iter()
                .map(|primitive| self.model_mesh(primitive.mesh).morph_targets.len())
                .max()
                .unwrap_or(0);
            let mut weights = if node
                .weights()
                .is_some_and(|node_weights| node_weights.len() == target_count && target_count > 0)
            {
                node.weights()
                    .map(|values| values.to_vec())
                    .unwrap_or_default()
            } else if mesh_weights.len() == target_count {
                mesh_weights.clone()
            } else {
                vec![0.0; target_count]
            };
            if weights.len() != target_count {
                weights.resize(target_count, 0.0);
            }
            nodes.push(ModelNode {
                name: node.name().unwrap_or_default().to_owned(),
                parent: parents.get(node.index()).copied().flatten(),
                translation: Vec3::from_array(translation),
                rotation: Quat::from_array(rotation).normalize(),
                scale: Vec3::from_array(scale),
                mesh_transform: Mat4::IDENTITY,
                primitives,
                skin: node.skin().map(|skin| skin.index()),
                visible: visible.as_ref().is_none_or(|nodes| nodes[node.index()]),
                weights,
            });
        }

        let mut skins = Vec::new();
        for skin in document.skins() {
            let joints: Vec<usize> = skin.joints().map(|node| node.index()).collect();
            let reader = skin.reader(|_| Some(blob));
            let inverse_bind: Vec<Mat4> = reader
                .read_inverse_bind_matrices()
                .map(|matrices| {
                    matrices
                        .map(|matrix| Mat4::from_cols_array_2d(&matrix))
                        .collect()
                })
                .unwrap_or_else(|| vec![Mat4::IDENTITY; joints.len()]);
            skins.push(ModelSkin {
                joints,
                inverse_bind,
            });
        }

        let mut animations = Vec::new();
        for animation in document.animations() {
            let mut channels = Vec::new();
            for channel in animation.channels() {
                let node = channel.target().node().index();
                let reader = channel.reader(|_| Some(blob));
                let Some(times) = reader.read_inputs() else {
                    continue;
                };
                let times: Vec<f32> = times.collect();
                let interpolation = match channel.sampler().interpolation() {
                    gltf::animation::Interpolation::Linear => AnimationInterpolation::Linear,
                    gltf::animation::Interpolation::Step => AnimationInterpolation::Step,
                    gltf::animation::Interpolation::CubicSpline => AnimationInterpolation::Linear,
                };
                let cubic = channel.sampler().interpolation()
                    == gltf::animation::Interpolation::CubicSpline;

                let Some(outputs) = reader.read_outputs() else {
                    continue;
                };
                let values = match outputs {
                    gltf::animation::util::ReadOutputs::Translations(values) => {
                        AnimationValues::Translations(pick(
                            values.map(Vec3::from_array).collect(),
                            cubic,
                        ))
                    }
                    gltf::animation::util::ReadOutputs::Rotations(rotations) => {
                        AnimationValues::Rotations(pick(
                            rotations
                                .into_f32()
                                .map(|rotation| Quat::from_array(rotation).normalize())
                                .collect(),
                            cubic,
                        ))
                    }
                    gltf::animation::util::ReadOutputs::Scales(values) => {
                        AnimationValues::Scales(pick(values.map(Vec3::from_array).collect(), cubic))
                    }
                    gltf::animation::util::ReadOutputs::MorphTargetWeights(weights) => {
                        let target_count =
                            nodes.get(node).map(|node| node.weights.len()).unwrap_or(0);
                        if target_count == 0 {
                            continue;
                        }
                        let flat: Vec<f32> = weights.into_f32().collect();
                        let values: Vec<Vec<f32>> = flat
                            .chunks(target_count)
                            .map(|chunk| chunk.to_vec())
                            .collect();
                        AnimationValues::Weights(values)
                    }
                };
                channels.push(AnimationChannel {
                    node,
                    times,
                    values,
                    interpolation,
                });
            }
            animations.push(ModelAnimation {
                name: animation.name().unwrap_or_default().to_owned(),
                channels,
            });
        }

        Ok(Model {
            name: String::new(),
            nodes,
            skins,
            animations,
        })
    }

    fn glb_material(
        &mut self,
        material: &gltf::Material<'_>,
        textures: &mut GlbTextures<'_>,
        payload: ModelPayload,
    ) -> PbrMaterialId {
        let pbr = material.pbr_metallic_roughness();
        let base_factor = pbr.base_color_factor();
        let mut base_color_texture = None;
        let mut metallic_roughness_texture = None;
        let mut emissive_texture = None;
        let mut normal_texture = None;
        if payload != ModelPayload::Geometry {
            if let Some(info) = pbr.base_color_texture() {
                base_color_texture = self.glb_texture(&info.texture(), true, textures);
            }
            if let Some(info) = pbr.metallic_roughness_texture() {
                metallic_roughness_texture = self.glb_texture(&info.texture(), false, textures);
            }
            if let Some(info) = material.emissive_texture() {
                emissive_texture = self.glb_texture(&info.texture(), true, textures);
            }
            if let Some(info) = material.normal_texture() {
                normal_texture = self.glb_texture(&info.texture(), false, textures);
            }
        }
        let alpha_mode = match material.alpha_mode() {
            gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
            gltf::material::AlphaMode::Mask => AlphaMode::Mask,
            gltf::material::AlphaMode::Blend => AlphaMode::Blend,
        };
        let emissive_factor = material.emissive_factor();
        let emissive_strength = material.emissive_strength().unwrap_or(1.0);
        self.add_pbr_material(PbrMaterial {
            name: material.name().unwrap_or_default().to_owned(),
            base_color: base_factor,
            metallic: pbr.metallic_factor(),
            roughness: pbr.roughness_factor().clamp(0.04, 1.0),
            reflectance: 0.5,
            emissive: Vec3::from_array(emissive_factor)
                .to_array()
                .map(|v| v * emissive_strength),
            base_color_texture,
            back_face_texture: None,
            metallic_roughness_texture,
            emissive_texture,
            normal_texture,
            alpha_mode,
            double_sided: material.double_sided(),
            unlit: material.unlit(),
            tile_grid: None,
            print_filter: false,
            hover_border_width: 0.0,
            woven_pattern: false,
        })
    }

    fn glb_texture(
        &mut self,
        texture: &gltf::Texture<'_>,
        srgb: bool,
        textures: &mut GlbTextures<'_>,
    ) -> Option<TextureId> {
        let index = texture.index();
        if let Some(id) = textures.ids.get(&(index, srgb)) {
            return Some(*id);
        }
        let image = texture.source();
        let label = image
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("texture {index}"));
        let id = match image.source() {
            gltf::image::Source::View { view, .. } => {
                let buffer = view.buffer();
                if !matches!(buffer.source(), gltf::buffer::Source::Bin) {
                    return None;
                }
                let start = view.offset();
                let end = start + view.length();
                let bytes = textures.blob.get(start..end)?;
                let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
                let (width, height) = rgba.dimensions();
                self.add_texture(Texture {
                    label,
                    width,
                    height,
                    rgba: rgba.into_raw(),
                    srgb,
                })
            }
            gltf::image::Source::Uri { uri, .. } => {
                let relative = uri.replace("%20", " ");
                let path = track_file(textures.inputs, &textures.base.join(relative))?;
                self.load_canonical_texture(path, srgb).ok()?
            }
        };
        textures.ids.insert((index, srgb), id);
        Some(id)
    }

    fn decode_fbx(
        &mut self,
        path: &Path,
        bytes: &[u8],
        payload: ModelPayload,
        scene_index: usize,
        inputs: &mut FileInputs,
    ) -> Result<Model> {
        let scene = ufbx::load_memory(
            bytes,
            ufbx::LoadOpts {
                file_format: ufbx::FileFormat::Fbx,
                geometry_transform_handling: ufbx::GeometryTransformHandling::HelperNodes,
                inherit_mode_handling: ufbx::InheritModeHandling::HelperNodes,
                space_conversion: ufbx::SpaceConversion::AdjustTransforms,
                target_axes: ufbx::axes_right_handed_y_up(),
                target_unit_meters: 1.0,
                generate_missing_normals: true,
                normalize_normals: true,
                ignore_animation: true,
                load_external_files: false,
                use_blender_pbr_material: true,
                node_depth_limit: 256,
                ..Default::default()
            },
        )
        .map_err(|error| {
            anyhow::anyhow!("reading FBX {}: {}", path.display(), error.description)
        })?;
        let scene: &ufbx::Scene = &scene;
        ensure!(
            !scene.meshes.is_empty(),
            "FBX {} has no polygon meshes",
            path.display()
        );

        let root = asset_root(path);
        let profile = hospital::Profile::load(&root, path, scene_index, inputs)?;
        // A palette applies to FBX files in its directory and subdirectories.
        let palette_path = path
            .ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(&root))
            .map(|dir| dir.join("materials.json"))
            .find(|file| file.is_file());
        let palette = match palette_path {
            Some(file) => self.load_palette(&root, &file, payload, inputs)?,
            None => None,
        };
        let mut material_cache: HashMap<u32, PbrMaterialId> = HashMap::new();
        let mut fallback: Option<PbrMaterialId> = None;
        let mut texture_cache = HashMap::new();
        for material in &scene.materials {
            // A local palette can override just a subset of an FBX's materials.
            // Unlisted materials retain the values and textures embedded in the FBX.
            let name: &str = &material.element.name;
            let id = if let Some(entry) = palette.as_ref().and_then(|p| p.get(name)) {
                inputs.extend(entry.inputs.iter().cloned());
                entry.material
            } else {
                let pbr = &material.pbr;
                let mut texture = |map: &ufbx::MaterialMap, srgb| {
                    if payload == ModelPayload::Geometry || map.feature_disabled {
                        return None;
                    }
                    let file = map.texture.as_deref()?;
                    let file = if file.has_file {
                        file
                    } else {
                        file.file_textures.first()?
                    };
                    let key = (file.element.typed_id, srgb);
                    if let Some(id) = texture_cache.get(&key) {
                        return Some(*id);
                    }
                    let id = self.fbx_texture(path, &root, file, srgb, inputs)?;
                    texture_cache.insert(key, id);
                    Some(id)
                };
                let base_color_texture = texture(&pbr.base_color, true)
                    .or_else(|| texture(&material.fbx.diffuse_color, true));
                let emissive_texture = texture(&pbr.emission_color, true);
                let normal_texture = texture(&pbr.normal_map, false)
                    .or_else(|| texture(&material.fbx.normal_map, false));
                // FBX stores opacity separately from the RGB vector. An
                // emissive colour often has a zero multiplier on ordinary
                // surfaces, even when all three colour channels are white.
                let scalar = |map: &ufbx::MaterialMap, default: f32| {
                    if map.has_value && map.value_vec4.x.is_finite() {
                        map.value_vec4.x as f32
                    } else {
                        default
                    }
                };
                let rgb = |map: &ufbx::MaterialMap, default: f32| {
                    let v = map.value_vec4;
                    if map.has_value && v.x.is_finite() && v.y.is_finite() && v.z.is_finite() {
                        [v.x as f32, v.y as f32, v.z as f32]
                    } else {
                        [default; 3]
                    }
                };
                let factor = scalar(&pbr.base_factor, 1.0);
                let [r, g, b] = rgb(
                    &pbr.base_color,
                    if base_color_texture.is_some() {
                        1.0
                    } else {
                        0.65
                    },
                );
                let opacity = scalar(&pbr.opacity, 1.0).clamp(0.0, 1.0);
                let energy = scalar(&pbr.emission_factor, 1.0).max(0.0);
                let emission = rgb(
                    &pbr.emission_color,
                    if emissive_texture.is_some() { 1.0 } else { 0.0 },
                );
                let translucent = opacity < 0.999
                    || base_color_texture.is_some_and(|id| {
                        self.texture(id)
                            .rgba
                            .chunks_exact(4)
                            .any(|pixel| pixel[3] < 255)
                    });
                let mut surface = PbrMaterial {
                    name: material.element.name.to_string(),
                    base_color: [r * factor, g * factor, b * factor, opacity],
                    alpha_mode: if translucent {
                        AlphaMode::Blend
                    } else {
                        AlphaMode::Opaque
                    },
                    metallic: scalar(&pbr.metalness, 0.0).clamp(0.0, 1.0),
                    roughness: scalar(&pbr.roughness, 0.65).clamp(0.0, 1.0),
                    emissive: emission.map(|v| v * energy),
                    base_color_texture,
                    emissive_texture,
                    normal_texture,
                    double_sided: material.features.double_sided.enabled,
                    unlit: material.features.unlit.enabled,
                    ..Default::default()
                };
                if profile.is_some() {
                    self.hospital_material(&root, path, &mut surface, payload, inputs)?;
                }
                self.add_pbr_material(surface)
            };
            material_cache.insert(material.element.typed_id, id);
        }

        let mut nodes = Vec::with_capacity(scene.nodes.len());
        for node in &scene.nodes {
            let placement = if let Some(profile) = &profile {
                let Some(transform) = profile.placement(node)? else {
                    continue;
                };
                Some(transform)
            } else {
                None
            };
            let mut primitives = Vec::new();
            if let Some(mesh) = &node.mesh {
                let material_for = |slot: usize| -> Option<u32> {
                    node.materials
                        .get(slot)
                        .or_else(|| mesh.materials.get(slot))
                        .map(|material| material.element.typed_id)
                };
                for part in &mesh.material_parts {
                    let Some(mut part_mesh) = fbx_mesh_part(mesh, part)? else {
                        continue;
                    };
                    if placement.is_some_and(|matrix| matrix.determinant() < 0.0) {
                        for triangle in part_mesh.indices.chunks_exact_mut(3) {
                            triangle.swap(1, 2);
                        }
                    }
                    let mesh_id = self.add_model_mesh(part_mesh);
                    let material = material_for(part.index as usize)
                        .and_then(|typed| material_cache.get(&typed).copied())
                        .unwrap_or_else(|| {
                            *fallback.get_or_insert_with(|| {
                                self.add_pbr_material(PbrMaterial::default())
                            })
                        });
                    primitives.push(ModelPrimitive {
                        mesh: mesh_id,
                        material,
                    });
                }
            }
            if let Some(mesh_transform) = placement {
                nodes.push(ModelNode {
                    name: node.element.name.to_string(),
                    parent: None,
                    translation: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                    mesh_transform,
                    primitives,
                    skin: None,
                    visible: true,
                    weights: Vec::new(),
                });
                continue;
            }
            let t = node.local_transform;
            nodes.push(ModelNode {
                name: node.element.name.to_string(),
                parent: node.parent.as_ref().and_then(|parent| {
                    scene
                        .nodes
                        .iter()
                        .position(|candidate| candidate.element.typed_id == parent.element.typed_id)
                }),
                translation: Vec3::new(
                    t.translation.x as f32,
                    t.translation.y as f32,
                    t.translation.z as f32,
                ),
                rotation: Quat::from_xyzw(
                    t.rotation.x as f32,
                    t.rotation.y as f32,
                    t.rotation.z as f32,
                    t.rotation.w as f32,
                )
                .normalize(),
                scale: Vec3::new(t.scale.x as f32, t.scale.y as f32, t.scale.z as f32),
                mesh_transform: Mat4::IDENTITY,
                primitives,
                skin: None,
                visible: node.visible || node.is_root,
                weights: Vec::new(),
            });
        }
        ensure!(
            profile.is_none() || nodes.iter().any(|node| !node.primitives.is_empty()),
            "No mesh selected by the import profile of {}",
            path.display()
        );
        Ok(Model {
            name: String::new(),
            nodes,
            skins: Vec::new(),
            animations: Vec::new(),
        })
    }

    fn fbx_texture(
        &mut self,
        model: &Path,
        root: &Path,
        file: &ufbx::Texture,
        srgb: bool,
        inputs: &mut FileInputs,
    ) -> Option<TextureId> {
        let bytes = if file.content.is_empty() {
            file.video
                .as_deref()
                .map_or(&[][..], |video| &video.content)
        } else {
            &file.content
        };
        if !bytes.is_empty() {
            let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
            let (width, height) = rgba.dimensions();
            return Some(self.add_texture(Texture {
                label: file.element.name.to_string(),
                width,
                height,
                rgba: rgba.into_raw(),
                srgb,
            }));
        }
        let parent = model.parent()?;
        let relative = file.relative_filename.replace('\\', "/");
        let candidate = track_file(inputs, &parent.join(relative))?;
        if !candidate.starts_with(root) || !candidate.is_file() {
            return None;
        }
        self.load_canonical_texture(candidate, srgb).ok()
    }

    fn load_palette(
        &mut self,
        root: &Path,
        path: &Path,
        payload: ModelPayload,
        inputs: &mut FileInputs,
    ) -> Result<Option<MaterialPalette>> {
        let Some(path) = track_file(inputs, path) else {
            return Ok(None);
        };
        ensure!(
            path.starts_with(root),
            "Material palette is outside the asset directory"
        );
        let key = (path.clone(), payload);
        if let Some(palette) = self.palettes.get(&key) {
            return Ok(Some(palette.clone()));
        }
        let bytes = std::fs::read(&path)
            .with_context(|| format!("reading material palette {}", path.display()))?;
        let entries: HashMap<String, PaletteMaterial> = serde_json::from_slice(&bytes)
            .with_context(|| format!("parsing material palette {}", path.display()))?;
        let mut palette = HashMap::with_capacity(entries.len());
        for (name, entry) in entries {
            let mut inputs = FileInputs::new();
            let mut texture = |name: Option<&str>, srgb: bool| -> Option<TextureId> {
                let name = name.filter(|_| payload != ModelPayload::Geometry)?;
                if !crate::authoring::relative_asset(Path::new(name)) {
                    return None;
                }
                let path = track_file(&mut inputs, &root.join(name))?;
                if !path.starts_with(root) {
                    return None;
                }
                self.load_canonical_texture(path, srgb).ok()
            };
            let base_color_texture = texture(entry.base_color_texture.as_deref(), true);
            let metallic_roughness_texture =
                texture(entry.metallic_roughness_texture.as_deref(), false);
            let emissive_texture = texture(entry.emissive_texture.as_deref(), true);
            let normal_texture = texture(entry.normal_texture.as_deref(), false);
            let material = self.add_pbr_material(PbrMaterial {
                name: name.clone(),
                base_color: entry.base_color,
                metallic: entry.metallic,
                roughness: entry.roughness.clamp(0.04, 1.0),
                reflectance: 0.5,
                emissive: entry.emissive,
                base_color_texture,
                back_face_texture: None,
                metallic_roughness_texture,
                emissive_texture,
                normal_texture,
                alpha_mode: if entry.blend {
                    AlphaMode::Blend
                } else {
                    AlphaMode::Opaque
                },
                double_sided: entry.double_sided,
                unlit: entry.unlit,
                tile_grid: None,
                print_filter: false,
                hover_border_width: 0.0,
                woven_pattern: false,
            });
            palette.insert(name, PaletteEntry { material, inputs });
        }
        self.palettes.insert(key, palette.clone());
        Ok(Some(palette))
    }
}

#[derive(Deserialize)]
struct PaletteMaterial {
    base_color: [f32; 4],
    #[serde(default)]
    metallic: f32,
    #[serde(default = "one")]
    roughness: f32,
    #[serde(default)]
    emissive: [f32; 3],
    #[serde(default)]
    unlit: bool,
    #[serde(default)]
    blend: bool,
    #[serde(default)]
    double_sided: bool,
    #[serde(default)]
    base_color_texture: Option<String>,
    #[serde(default)]
    metallic_roughness_texture: Option<String>,
    #[serde(default)]
    emissive_texture: Option<String>,
    #[serde(default)]
    normal_texture: Option<String>,
}

fn one() -> f32 {
    1.0
}

fn asset_root(path: &Path) -> PathBuf {
    path.ancestors()
        .skip(1)
        .find(|folder| {
            folder
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("assets"))
        })
        .or_else(|| path.parent())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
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
    let bytes = std::fs::read(path)?;
    let parent = path.parent().unwrap_or(Path::new("."));
    let canonical = |relative: &str| {
        parent
            .join(relative)
            .canonicalize()
            .ok()
            .filter(|path| path.is_file())
    };
    match format {
        ModelFormat::Glb => {
            let sanitized = sanitize_glb(&bytes);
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

/// Remove vendor-specific vertex attributes (for example Godot's
/// `_CLOTH_CLEARANCE`) that strict glTF readers reject. Standard attributes are
/// kept untouched; `None` means the file did not need rewriting.
fn sanitize_glb(bytes: &[u8]) -> Option<Vec<u8>> {
    fn scrub(attributes: &mut serde_json::Map<String, serde_json::Value>, changed: &mut bool) {
        attributes.retain(|key, _| {
            let keep = matches!(key.as_str(), "POSITION" | "NORMAL" | "TANGENT")
                || key.starts_with("TEXCOORD_")
                || key.starts_with("COLOR_")
                || key.starts_with("JOINTS_")
                || key.starts_with("WEIGHTS_");
            if !keep {
                *changed = true;
            }
            keep
        });
    }
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return None;
    }
    let json_length = u32::from_le_bytes(bytes[12..16].try_into().ok()?) as usize;
    let json_type = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
    if json_type != 0x4E4F_534A || 20 + json_length > bytes.len() {
        return None;
    }
    let mut value: serde_json::Value = serde_json::from_slice(&bytes[20..20 + json_length]).ok()?;
    let mut changed = false;
    for mesh in value.get_mut("meshes")?.as_array_mut()? {
        let Some(primitives) = mesh.get_mut("primitives").and_then(|p| p.as_array_mut()) else {
            continue;
        };
        for primitive in primitives {
            if let Some(attributes) = primitive
                .get_mut("attributes")
                .and_then(|a| a.as_object_mut())
            {
                scrub(attributes, &mut changed);
            }
            if let Some(targets) = primitive.get_mut("targets").and_then(|t| t.as_array_mut()) {
                for target in targets {
                    if let Some(attributes) = target.as_object_mut() {
                        scrub(attributes, &mut changed);
                    }
                }
            }
        }
    }
    if !changed {
        return None;
    }
    let mut json = serde_json::to_vec(&value).ok()?;
    let padding = (4 - json.len() % 4) % 4;
    json.extend(std::iter::repeat_n(b' ', padding));
    let rest = &bytes[20 + json_length..];
    let total = 12 + 8 + json.len() + rest.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&bytes[0..4]);
    out.extend_from_slice(&bytes[4..8]);
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(rest);
    Some(out)
}

fn compute_normals(vertices: &mut [ModelVertex], indices: &[u32]) {
    let mut normals = vec![Vec3::ZERO; vertices.len()];
    for triangle in indices.chunks_exact(3) {
        let [a, b, c] = [
            triangle[0] as usize,
            triangle[1] as usize,
            triangle[2] as usize,
        ];
        if a >= vertices.len() || b >= vertices.len() || c >= vertices.len() {
            continue;
        }
        let pa = Vec3::from_array(vertices[a].position);
        let pb = Vec3::from_array(vertices[b].position);
        let pc = Vec3::from_array(vertices[c].position);
        let normal = (pb - pa).cross(pc - pa);
        normals[a] += normal;
        normals[b] += normal;
        normals[c] += normal;
    }
    for (vertex, normal) in vertices.iter_mut().zip(normals) {
        let normal = normal.try_normalize().unwrap_or(Vec3::Y);
        vertex.normal = normal.to_array();
    }
}

fn fbx_vector(value: ufbx::Vec3) -> Vec3 {
    Vec3::new(value.x as f32, value.y as f32, value.z as f32)
}

fn fbx_mesh_part(mesh: &ufbx::Mesh, part: &ufbx::MeshPart) -> Result<Option<ModelMesh>> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut triangles = Vec::new();
    let mut lookup: HashMap<[u32; 4], u32> = HashMap::new();
    for &face_index in &part.face_indices {
        let face_index = face_index as usize;
        let Some(&face) = mesh.faces.get(face_index) else {
            bail!("FBX: invalid face index");
        };
        if face.num_indices < 3 || mesh.face_hole.get(face_index) == Some(&true) {
            continue;
        }
        let count = ufbx::triangulate_face_vec(&mut triangles, mesh, face) as usize * 3;
        for &corner in &triangles[..count] {
            let corner = corner as usize;
            let key = [
                mesh.vertex_position
                    .indices
                    .get(corner)
                    .copied()
                    .unwrap_or(u32::MAX),
                mesh.vertex_normal
                    .indices
                    .get(corner)
                    .copied()
                    .unwrap_or(u32::MAX),
                mesh.vertex_uv
                    .indices
                    .get(corner)
                    .copied()
                    .unwrap_or(u32::MAX),
                u32::MAX,
            ];
            let index = if let Some(index) = lookup.get(&key) {
                *index
            } else {
                let position = mesh
                    .vertex_position
                    .values
                    .get(key[0] as usize)
                    .map(|&value| fbx_vector(value))
                    .context("FBX: invalid vertex index")?;
                let normal = mesh
                    .vertex_normal
                    .values
                    .get(key[1] as usize)
                    .map(|&value| fbx_vector(value))
                    .and_then(Vec3::try_normalize)
                    .unwrap_or(Vec3::Y);
                if !position.is_finite() || !normal.is_finite() {
                    bail!("FBX: non-finite vertex data");
                }
                let uv = if mesh.vertex_uv.exists {
                    mesh.vertex_uv
                        .values
                        .get(key[2] as usize)
                        .map(|uv| [uv.x as f32, 1.0 - uv.y as f32])
                        .unwrap_or([0.0, 0.0])
                } else {
                    [0.0, 0.0]
                };
                let index = vertices.len() as u32;
                vertices.push(ModelVertex {
                    position: position.to_array(),
                    normal: normal.to_array(),
                    uv,
                    joints: [0; 4],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    color: [1.0, 1.0, 1.0, 1.0],
                });
                lookup.insert(key, index);
                index
            };
            indices.push(index);
        }
    }
    if indices.is_empty() {
        return Ok(None);
    }
    let radius = vertices
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position).length())
        .fold(0.0f32, f32::max);
    Ok(Some(ModelMesh {
        vertices,
        indices,
        radius,
        morph_targets: Vec::new(),
        default_weights: Vec::new(),
    }))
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
