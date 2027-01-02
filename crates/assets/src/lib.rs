use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use serde::{Deserialize, Serialize};

pub mod asset_paths;
pub use astrae_io as io;
pub mod authoring;
pub mod dataset;
pub mod files;
pub mod images;
pub mod lighting;
pub mod localization;
pub mod materials;
pub mod model;
pub mod outline;
pub mod project;
pub mod registry;
mod static_mesh;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MeshId(usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MaterialId(usize);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[derive(Clone)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Origin-centered bounding sphere in mesh space.
    pub radius: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub version: u32,
    pub base_color: [f32; 3],
}

/// ID shifts produced when appending one [`Assets`] store into another.
/// Add these to the IDs of the appended store's models/meshes/materials/textures.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssetOffsets {
    pub mesh: usize,
    pub material: usize,
    pub model_mesh: usize,
    pub pbr_material: usize,
    pub texture: usize,
    pub model: usize,
}

#[derive(Default)]
pub struct Assets {
    meshes: Vec<Mesh>,
    materials: Vec<Material>,
    mesh_paths: HashMap<PathBuf, (MeshId, Option<Vec3>)>,
    material_paths: HashMap<PathBuf, MaterialId>,
    scene_colors: HashMap<[u32; 3], MaterialId>,
    scene_geometry: HashMap<MeshId, model::ModelId>,
    secondary_uvs: HashMap<model::ModelMeshId, Vec<[f32; 2]>>,
    prepared_materials: HashMap<MaterialId, materials::PreparedMaterials>,
    material_library: materials::MaterialLibrary,
    surface_data: HashMap<model::PbrMaterialId, materials::SurfaceData>,
    scene_models: HashMap<MeshId, Option<model::ModelId>>,
    model_meshes: Vec<model::StoredMesh>,
    pbr_id: std::sync::OnceLock<u64>,
    pbr_revision: u64,
    pbr_materials: Vec<model::PbrMaterial>,
    textures: Vec<model::Texture>,
    texture_versions: Vec<model::TextureRevision>,
    models: Vec<model::StoredModel>,
    model_paths: HashMap<(PathBuf, model::ModelPayload, Option<usize>), model::ModelId>,
    model_inputs: HashMap<PathBuf, HashSet<PathBuf>>,
    texture_paths: HashMap<(PathBuf, bool), model::TextureId>,
    palettes: HashMap<(PathBuf, model::ModelPayload), model::MaterialPalette>,
}

impl Assets {
    /// Append all assets from `other` into this store, remapping every
    /// internal ID reference (model primitives, PBR material textures and
    /// cached path tables). Existing assets keep their IDs; callers add the
    /// returned offsets to any IDs that came from `other` (for example scene
    /// mesh/material handles). Path entries that already exist in `self` keep
    /// the existing ID to avoid duplicate loads.
    pub fn append(&mut self, mut other: Assets) -> AssetOffsets {
        use model::{ModelId, TextureId};

        let offsets = AssetOffsets {
            mesh: self.meshes.len(),
            material: self.materials.len(),
            model_mesh: self.model_meshes.len(),
            pbr_material: self.pbr_materials.len(),
            texture: self.textures.len(),
            model: self.models.len(),
        };
        if !other.model_meshes.is_empty()
            || !other.pbr_materials.is_empty()
            || !other.textures.is_empty()
        {
            self.pbr_revision = self.pbr_revision.wrapping_add(1);
        }

        for material in &mut other.pbr_materials {
            for texture in [
                &mut material.base_color_texture,
                &mut material.back_face_texture,
                &mut material.metallic_roughness_texture,
                &mut material.emissive_texture,
                &mut material.normal_texture,
            ]
            .into_iter()
            .flatten()
            {
                texture.0 += offsets.texture;
            }
        }
        for model in &mut other.models {
            if let Some(source) = &mut model.clip_source {
                source.0 += offsets.model;
            }
            for node in &mut model.model.nodes {
                for primitive in &mut node.primitives {
                    primitive.mesh.0 += offsets.model_mesh;
                    primitive.material.0 += offsets.pbr_material;
                }
            }
        }

        self.meshes.append(&mut other.meshes);
        self.materials.append(&mut other.materials);
        self.model_meshes.append(&mut other.model_meshes);
        self.pbr_materials.append(&mut other.pbr_materials);
        self.textures.append(&mut other.textures);
        self.texture_versions.append(&mut other.texture_versions);
        self.models.append(&mut other.models);

        for (path, (id, color)) in other.mesh_paths {
            self.mesh_paths
                .entry(path)
                .or_insert((MeshId(id.0 + offsets.mesh), color));
        }
        for (mesh, model) in other.scene_geometry {
            self.scene_geometry.insert(
                MeshId(mesh.0 + offsets.mesh),
                ModelId(model.0 + offsets.model),
            );
        }
        for (mesh, uv) in other.secondary_uvs {
            self.secondary_uvs
                .insert(model::ModelMeshId(mesh.0 + offsets.model_mesh), uv);
        }
        for (id, mut value) in other.prepared_materials {
            value.offset(offsets.pbr_material);
            self.prepared_materials
                .insert(MaterialId(id.0 + offsets.material), value);
        }
        for (id, mut data) in other.surface_data {
            for texture in data.textures.values_mut() {
                texture.0 += offsets.texture;
            }
            self.surface_data
                .insert(model::PbrMaterialId(id.0 + offsets.pbr_material), data);
        }
        for (mesh, model) in other.scene_models {
            self.scene_models.insert(
                MeshId(mesh.0 + offsets.mesh),
                model.map(|id| ModelId(id.0 + offsets.model)),
            );
        }
        for (path, id) in other.material_paths {
            self.material_paths
                .entry(path)
                .or_insert(MaterialId(id.0 + offsets.material));
        }
        for (color, id) in other.scene_colors {
            self.scene_colors
                .entry(color)
                .or_insert(MaterialId(id.0 + offsets.material));
        }
        for (path, id) in other.model_paths {
            self.model_paths
                .entry(path)
                .or_insert(ModelId(id.0 + offsets.model));
        }
        for (path, inputs) in other.model_inputs {
            self.model_inputs.entry(path).or_default().extend(inputs);
        }
        for (key, id) in other.texture_paths {
            self.texture_paths
                .entry(key)
                .or_insert(TextureId(id.0 + offsets.texture));
        }
        for (path, mut palette) in other.palettes {
            for entry in palette.values_mut() {
                entry.material.0 += offsets.pbr_material;
            }
            self.palettes.entry(path).or_insert(palette);
        }
        offsets
    }

    /// Drop lookup entries for the changed inputs and the models that read them.
    /// Existing handles stay valid so unchanged geometry can stay on the GPU.
    pub fn invalidate_files(&mut self, files: &BTreeSet<PathBuf>) -> HashSet<PathBuf> {
        let mut models = HashSet::new();
        self.model_inputs.retain(|model, inputs| {
            let affected = files.contains(model) || inputs.iter().any(|path| files.contains(path));
            if affected {
                models.insert(model.clone());
            }
            !affected
        });
        self.model_paths
            .retain(|(path, _, _), _| !models.contains(path));
        self.mesh_paths.retain(|path, _| !models.contains(path));
        self.material_paths.retain(|path, _| !files.contains(path));
        if files.iter().any(|path| crate::files::is_material(path)) {
            self.material_library.clear();
        }
        self.texture_paths
            .retain(|(path, _), _| !files.contains(path));
        self.palettes.retain(|(path, _), palette| {
            !files.contains(path)
                && palette
                    .values()
                    .all(|entry| entry.inputs.iter().all(|path| !files.contains(path)))
        });
        models
    }

    pub fn mesh(&self, id: MeshId) -> &Mesh {
        &self.meshes[id.0]
    }

    /// Stable across moves and imports. Independent stores may reuse the same
    /// mesh IDs and revision numbers for completely different content.
    pub fn pbr_id(&self) -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        *self
            .pbr_id
            .get_or_init(|| NEXT.fetch_add(1, Ordering::Relaxed))
    }

    pub fn pbr_revision(&self) -> u64 {
        self.pbr_revision
    }

    pub fn material(&self, id: MaterialId) -> &Material {
        &self.materials[id.0]
    }

    pub fn add_mesh(&mut self, mesh: Mesh) -> MeshId {
        let id = MeshId(self.meshes.len());
        self.meshes.push(mesh);
        id
    }

    pub fn add_material(&mut self, material: Material) -> MaterialId {
        let id = MaterialId(self.materials.len());
        self.materials.push(material);
        id
    }

    /// Native scenes store display colors inline, so they have no file path to cache by.
    fn scene_material(&mut self, base_color: [f32; 3]) -> MaterialId {
        let key = base_color.map(f32::to_bits);
        if let Some(&id) = self.scene_colors.get(&key) {
            return id;
        }
        let id = self.add_material(Material {
            version: 1,
            base_color,
        });
        self.scene_colors.insert(key, id);
        id
    }

    pub fn load_mesh(&mut self, path: &Path) -> Result<MeshId> {
        self.load_mesh_preview(path).map(|(mesh, _)| mesh)
    }

    /// Load a static model mesh and the first visible primitive's base color.
    pub fn load_mesh_preview(&mut self, path: &Path) -> Result<(MeshId, Option<Vec3>)> {
        let path = canonical_path(path)?;
        if let Some(preview) = self.mesh_paths.get(&path) {
            return Ok(*preview);
        }
        let model = self.load_canonical_model(&path, model::ModelPayload::Geometry)?;
        let mesh = self
            .static_mesh(model)
            .with_context(|| format!("loading mesh {}", path.display()))?;
        let preview = (self.add_mesh(mesh), self.preview_color(model));
        self.mesh_paths.insert(path, preview);
        Ok(preview)
    }

    /// Keep the static mesh for picking and simple rendering, with imported materials
    /// available independently for scenes that use them.
    pub fn load_scene_mesh(&mut self, path: &Path) -> Result<MeshId> {
        use model::{ModelPayload, PbrMaterial};
        let path = canonical_path(path)?;
        let mesh = self.load_mesh(&path)?;
        if !self.scene_models.contains_key(&mesh) {
            let geometry = self.load_canonical_model(&path, ModelPayload::Geometry)?;
            let fallback = PbrMaterial::default();
            let authored = self
                .model(geometry)
                .nodes
                .iter()
                .filter(|node| node.visible)
                .flat_map(|node| &node.primitives)
                .any(|part| self.pbr_material(part.material) != &fallback);
            let model = if authored {
                Some(self.load_canonical_model(&path, ModelPayload::SceneTextures)?)
            } else {
                None
            };
            self.scene_geometry.insert(mesh, geometry);
            self.scene_models.insert(mesh, model);
        }
        Ok(mesh)
    }

    pub fn scene_model(&self, mesh: MeshId) -> Option<model::ModelId> {
        self.scene_models.get(&mesh).copied().flatten()
    }

    pub fn load_material(&mut self, path: &Path) -> Result<MaterialId> {
        let path = canonical_path(path)?;
        if let Some(id) = self.material_paths.get(&path) {
            return Ok(*id);
        }
        let material: Material = read_json(&path)?;
        ensure!(
            material.version == 1,
            "{}: unsupported material version {}",
            path.display(),
            material.version
        );
        ensure!(
            color_is_valid(material.base_color),
            "{}: base_color must be in [0, 1]",
            path.display()
        );
        let id = self.add_material(material);
        self.material_paths.insert(path, id);
        Ok(id)
    }

    pub fn load_scene(&mut self, path: &Path) -> Result<Scene> {
        self.load_scene_from_root(path, authoring::native::asset_root(path)?)
    }

    /// Runtime loading never interprets a JSON import as a playable scene.
    pub fn load_scene_from_root(&mut self, path: &Path, root: &Path) -> Result<Scene> {
        ensure!(
            files::is_native_scene(path),
            "Import {} in the editor and save as .scene before playing",
            path.display()
        );
        authoring::Document::open(path, root)?
            .load(root, self)
            .with_context(|| format!("loading scene {}", path.display()))
    }
}

fn canonical_path(path: &Path) -> Result<PathBuf> {
    astrae_io::canonicalize(path).with_context(|| format!("resolving {}", path.display()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = astrae_io::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}

pub fn color_is_valid(color: [f32; 3]) -> bool {
    color
        .into_iter()
        .all(|channel| (0.0..=1.0).contains(&channel))
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Transform {
    pub translation: [f32; 3],
    #[serde(default)]
    pub rotation_degrees: [f32; 3],
    #[serde(default = "unit_scale")]
    pub scale: f32,
}

fn unit_scale() -> f32 {
    1.0
}

impl Transform {
    fn is_valid(self) -> bool {
        self.translation
            .into_iter()
            .chain(self.rotation_degrees)
            .all(f32::is_finite)
            && self.scale.is_finite()
            && self.scale > 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    pub position: [f32; 3],
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
    pub fov_degrees: f32,
    pub near: f32,
    pub far: f32,
}

impl Camera {
    pub fn forward(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw_degrees.to_radians().sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch_degrees.to_radians().sin_cos();
        Vec3::new(sin_yaw * cos_pitch, sin_pitch, -cos_yaw * cos_pitch)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.position.into_iter().all(f32::is_finite)
                && self.yaw_degrees.is_finite()
                && self.pitch_degrees.abs() <= 89.0
                && (1.0..179.0).contains(&self.fov_degrees)
                && self.near.is_finite()
                && self.near > 0.0
                && self.far.is_finite()
                && self.far > self.near,
            "invalid camera parameters"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DirectionalLight {
    /// World-space direction in which the light travels.
    pub direction: [f32; 3],
    pub color: [f32; 3],
}

impl DirectionalLight {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            Vec3::from_array(self.direction).try_normalize().is_some()
                && color_is_valid(self.color),
            "invalid directional light"
        );
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct Object {
    pub model_override: Option<glam::Mat4>,
    pub mesh: MeshId,
    pub material: MaterialId,
    pub transform: Transform,
}

pub struct Scene {
    pub camera: Camera,
    pub light: DirectionalLight,
    pub lighting: lighting::Lighting,
    pub objects: Vec<Object>,
    pub legacy_lighting: Option<SceneLighting>,
}

/// Authored lights, exposure and image-based lighting for the scene renderer.
#[derive(Clone)]
pub struct SceneLighting {
    pub lights: Vec<authoring::native::NativeLight>,
    pub environment: Option<authoring::native::NativeEnvironment>,
    pub probe: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneDocument {
    version: u32,
    camera: Camera,
    light: DirectionalLight,
    objects: Vec<ObjectDocument>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectDocument {
    mesh: PathBuf,
    material: PathBuf,
    transform: Transform,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_levels_are_per_texture_idempotent_and_survive_append_and_pixel_edits() {
        let mut assets = Assets::default();
        let mut incoming = Assets::default();
        let texture = model::Texture {
            label: "colour".into(),
            width: 3,
            height: 17,
            srgb: true,
            rgba: vec![0; 3 * 17 * 4],
        };
        let page = assets.add_texture(texture.clone());
        let map = incoming.add_texture(texture);
        let revision = incoming.pbr_revision();
        incoming.enable_texture_mipmaps(map);
        assert_eq!(incoming.texture_mip_levels(map), 5);
        assert_ne!(incoming.pbr_revision(), revision);
        let revision = incoming.pbr_revision();
        incoming.enable_texture_mipmaps(map);
        assert_eq!(incoming.pbr_revision(), revision);
        incoming.set_texture_mip_levels(map, 2);
        let offsets = assets.append(incoming);
        let map = model::TextureId(map.0 + offsets.texture);
        assets.edit_texture_rows(map, 1..2).unwrap().fill(5);
        assert_eq!(assets.texture_mip_levels(page), 1);
        assert_eq!(assets.texture_mip_levels(map), 2);
        assets.set_texture_mip_levels(map, 0);
        assert_eq!(assets.texture_mip_levels(map), 1);
    }

    #[test]
    fn texture_patch_revisions_recover_when_frames_are_skipped() {
        let mut assets = Assets::default();
        let id = assets.add_texture(model::Texture {
            label: "rows".into(),
            width: 3,
            height: 4,
            srgb: true,
            rgba: vec![0; 48],
        });
        let revision = assets.pbr_revision();
        assert!(assets.edit_texture_rows(id, 1..1).is_none());
        assert!(assets.edit_texture_rows(id, 3..5).is_none());
        assert_eq!(assets.pbr_revision(), revision);
        assets.edit_texture_rows(id, 1..3).unwrap().fill(9);
        assert_eq!(assets.texture_changed_rows(id, 0), 1..3);
        assert!(assets.texture_changed_rows(id, 1).is_empty());
        assert_eq!(assets.texture(id).rgba[12..36], [9; 24]);
        assets.edit_texture_rows(id, 3..4).unwrap().fill(5);
        assert_eq!(assets.texture_changed_rows(id, 0), 0..4);
        assert_eq!(assets.texture_changed_rows(id, 1), 3..4);
        assert_eq!(assets.texture(id).rgba[..12], [0; 12]);
        assert!(assets.update_texture_pixels(id, vec![1; 48]));
        assert_eq!(assets.texture_changed_rows(id, 2), 0..4);
    }

    #[test]
    fn updating_texture_pixels_keeps_existing_handles_after_append() {
        let mut original = Assets::default();
        let mut incoming = Assets::default();
        let texture = model::Texture {
            label: "dynamic texture".into(),
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
            srgb: true,
        };
        let existing = original.add_texture(texture.clone());
        let updated = incoming.add_texture(texture);
        assert!(incoming.update_texture_pixels(updated, vec![255, 0, 0, 255]));
        let offsets = original.append(incoming);
        let updated = model::TextureId(updated.0 + offsets.texture);
        let revision = original.pbr_revision();
        assert!(!original.update_texture_pixels(updated, vec![0]));
        assert_eq!(original.pbr_revision(), revision);
        assert_eq!(original.texture_version(updated), 1);
        assert!(original.update_texture_pixels(updated, vec![0, 0, 255, 255]));
        assert_eq!(original.texture_ids().len(), 2);
        assert_eq!(original.texture_version(updated), 2);
        assert_eq!(original.texture(updated).rgba, [0, 0, 255, 255]);
        assert_eq!(original.texture(existing).rgba, [0, 0, 0, 255]);
    }

    #[test]
    fn appending_scene_colors_preserves_existing_ids_and_offsets_new_ones() {
        let red = [1., 0., 0.];
        let blue = [0., 0., 1.];
        let mut assets = Assets::default();
        let original = assets.scene_material(red);
        let mut other = Assets::default();
        other.scene_material(red);
        let incoming = other.scene_material(blue);

        let offsets = assets.append(other);
        assert_eq!(assets.scene_material(red), original);
        let added = assets.scene_material(blue);
        assert_eq!(added.0, incoming.0 + offsets.material);
        assert_eq!(assets.material(added).base_color, blue);
        assert_eq!(assets.materials.len(), 3);
    }

    #[test]
    fn starter_scene_loads_with_shared_meshes_and_materials() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/main.scene");
        let mut assets = Assets::default();
        let scene = assets.load_scene(&path).unwrap();
        assert_eq!(scene.objects.len(), 81);
        assert_eq!(assets.meshes.len(), 3);
        assert_eq!(assets.materials.len(), 4);
        let again = assets.load_scene(&path).unwrap();
        assert_eq!(again.objects.len(), scene.objects.len());
        assert_eq!(assets.materials.len(), 4);
        for (object, repeated) in scene.objects.iter().zip(again.objects) {
            assert!(object.model_override.is_none());
            assert_eq!(object.mesh, repeated.mesh);
            assert_eq!(object.material, repeated.material);
        }
        assert_eq!(assets.meshes.len(), 3);
    }

    #[test]
    fn native_scene_keeps_parent_and_axis_scale_in_world_matrices() {
        use authoring::{Document, Node};

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut doc = Document::new("Transforms".into());
        let mut parent = Node::new(1, "Parent".into(), None);
        parent.transform.translation = [2., 0., 0.];
        let mut child = Node::new(2, "Child".into(), Some("crate.glb".into()));
        child.parent = Some(1);
        child.transform.translation = [0., 3., 0.];
        let mut scaled = Node::new(3, "Scaled".into(), Some("crate.glb".into()));
        scaled.axis_scale = Some([1., 2., 3.]);
        doc.nodes.extend([parent, child, scaled]);

        let scene = doc.load(&root, &mut Assets::default()).unwrap();
        assert_eq!(scene.objects.len(), 2);
        assert_eq!(
            scene.objects[0].model_override,
            Some(glam::Mat4::from_translation(Vec3::new(2., 3., 0.)))
        );
        assert_eq!(
            scene.objects[1].model_override,
            Some(glam::Mat4::from_scale(Vec3::new(1., 2., 3.)))
        );
    }

    #[test]
    fn missing_reference_reports_object_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = authoring::Document::new("Broken".into());
        doc.nodes.push(authoring::Node::new(
            1,
            "Missing".into(),
            Some("missing.glb".into()),
        ));
        let error = doc.load(dir.path(), &mut Assets::default()).err().unwrap();
        let message = format!("{error:#}");
        assert!(message.contains("Missing"), "{message}");
        assert!(message.contains("missing.glb"), "{message}");
    }
}
