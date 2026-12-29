use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::lighting::{Environment, SceneLight};
use crate::{Assets, Camera, DirectionalLight, Material, MeshId, Object, Scene, Transform};

/// A rig and its initial outfit. Runtime changes belong to each actor.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Character {
    pub model_scene: usize,
    pub cloth_physics: bool,
    #[serde(default)]
    pub body_inertia: BodyInertia,
    #[serde(default, skip_serializing_if = "hair::Profile::is_empty")]
    pub hair: hair::Profile,
    pub wardrobe: Vec<Garment>,
}

/// Secondary motion amplitude in percent of the rig's tuned response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BodyInertia {
    pub chest: u16,
    pub hips: u16,
}

impl BodyInertia {
    pub const MAX_CHEST_PERCENT: u16 = 2000;
    pub const MAX_HIPS_PERCENT: u16 = 500;
}

impl Default for BodyInertia {
    fn default() -> Self {
        Self {
            chest: 100,
            hips: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Garment {
    pub node: String,
    pub label: String,
    pub worn: bool,
}

pub mod bevy;
pub mod hair;
pub mod native;

pub const SCENE_LIGHT_PROBE: &str = "lighting/probe.ktx2";
pub const SUFFIX: &str = ".scene";
pub const LEGACY_SUFFIX: &str = ".astrae.scene";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraLens {
    pub fov_degrees: f32,
    pub near: f32,
    pub far: f32,
}

impl From<Camera> for CameraLens {
    fn from(camera: Camera) -> Self {
        Self {
            fov_degrees: camera.fov_degrees,
            near: camera.near,
            far: camera.far,
        }
    }
}

impl CameraLens {
    pub fn at(self, pose: Mat4) -> Camera {
        let mut camera = Camera {
            position: [0.; 3],
            yaw_degrees: 0.,
            pitch_degrees: 0.,
            fov_degrees: self.fov_degrees,
            near: self.near,
            far: self.far,
        };
        aim_camera(&mut camera, pose);
        camera
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneFormat {
    Source,
    Packed,
    Legacy,
    Flat,
}

impl SceneFormat {
    pub fn of_path(path: &Path) -> Self {
        match path.extension() {
            Some(ext) if ext.eq_ignore_ascii_case("scene") => {
                if path
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(LEGACY_SUFFIX)
                {
                    Self::Legacy
                } else {
                    Self::Source
                }
            }
            Some(ext) if ext.eq_ignore_ascii_case("sceneb") => Self::Packed,
            _ => Self::Flat,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub version: u32,
    pub name: String,
    pub camera: Camera,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_camera: Option<u64>,
    pub light: DirectionalLight,
    #[serde(default)]
    pub environment: Environment,
    pub nodes: Vec<Node>,
    #[serde(skip)]
    pub native: Option<native::Source>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: u64,
    pub name: String,
    pub parent: Option<u64>,
    pub mesh: Option<PathBuf>,
    /// Stable identity of the mesh asset, independent of its current path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<Box<crate::materials::MaterialSlots>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character: Option<Box<Character>>,
    pub color: [f32; 3],
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<SceneLight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<CameraLens>,
    pub transform: Transform,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis_scale: Option<[f32; 3]>,
}

impl Node {
    pub const DEFAULT_COLOR: [f32; 3] = [0.72, 0.48, 0.24];

    pub fn new(id: u64, name: String, mesh: Option<PathBuf>) -> Self {
        Self {
            id,
            name,
            mesh,
            mesh_uid: None,
            material: None,
            character: None,
            parent: None,
            color: Self::DEFAULT_COLOR,
            visible: true,
            light: None,
            camera: None,
            axis_scale: None,
            transform: Transform {
                translation: [0.; 3],
                rotation_degrees: [0.; 3],
                scale: 1.,
            },
        }
    }

    /// Load the model using the same UID-first lookup in the player and editor.
    pub fn load_mesh(&self, root: &Path, assets: &mut Assets) -> Result<Option<MeshId>> {
        self.mesh
            .as_ref()
            .map(|path| {
                let path = resolve_asset_ref(root, path, self.mesh_uid.as_deref())?;
                assets.load_node_mesh(&path, self.character.as_deref())
            })
            .transpose()
    }

    pub fn local_matrix(&self) -> Mat4 {
        let matrix = matrix(self.transform);
        self.axis_scale
            .map_or(matrix, |scale| matrix * Mat4::from_scale(scale.into()))
    }
}

impl Document {
    /// A standalone actor has a dedicated interactive preview, even when the
    /// project normally opens the title screen. Instances in levels do not.
    pub fn is_character_scene(&self) -> bool {
        let mut roots = self.nodes.iter().filter(|node| node.parent.is_none());
        roots.next().is_some_and(|node| node.character.is_some()) && roots.next().is_none()
    }

    pub fn new(name: String) -> Self {
        Self {
            version: 1,
            name,
            camera: Camera {
                position: [6., 4., 7.],
                yaw_degrees: -40.,
                pitch_degrees: -25.,
                fov_degrees: 55.,
                near: 0.1,
                far: 500.,
            },
            light: DirectionalLight {
                direction: [0.4, -0.75, -0.55],
                color: [1., 0.94, 0.84],
            },
            nodes: Vec::new(),
            environment: Environment::default(),
            play_camera: None,
            native: None,
        }
    }

    pub fn read(path: &Path) -> Result<Self> {
        if native::is_source(path) || native::is_packed(path) {
            return native::open(path, native::asset_root(path)?);
        }
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_slice(&data).with_context(|| format!("parsing {}", path.display()))
    }

    /// Decode a legacy `.astrae.scene` document from a snapshot of its bytes.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let document: Self = serde_json::from_slice(bytes)?;
        document.validate()?;
        Ok(document)
    }

    /// Open any editable scene form: native source, packed scene, legacy
    /// `.astrae.scene`, a Bevy legacy source or a flat `scene.json`.
    /// Bevy legacy JSON left in a `.scene` file is projected on demand.
    pub fn open(path: &Path, root: &Path) -> Result<Self> {
        if native::is_source(path) || native::is_packed(path) {
            match native::open(path, root) {
                Err(error) if native::is_source(path) => {
                    let legacy = native::legacy_json(path).ok().flatten().ok_or(error)?;
                    Ok(bevy::project_legacy(&legacy, root)?.0)
                }
                result => result,
            }
        } else if crate::files::is_native_scene(path) {
            Self::read(path)
        } else {
            Self::from_legacy(path, root)
        }
    }

    /// Convert an original flat Astrae scene for editing as a separate document.
    pub fn from_legacy(path: &Path, root: &Path) -> Result<Self> {
        let legacy: crate::SceneDocument = crate::read_json(path)?;
        ensure!(legacy.version == 1, "unsupported flat scene version");
        let root = root.canonicalize()?;
        let folder = path.parent().context("missing scene directory")?;
        let name = path
            .file_stem()
            .context("missing scene name")?
            .to_string_lossy();
        let mut document = Self::new(name.into_owned());
        document.camera = legacy.camera;
        document.light = legacy.light;
        for (index, object) in legacy.objects.into_iter().enumerate() {
            let mesh = folder
                .join(&object.mesh)
                .canonicalize()
                .with_context(|| format!("mesh {} in {}", object.mesh.display(), path.display()))?;
            let mesh = mesh
                .strip_prefix(&root)
                .context("mesh outside the project")?;
            let material = folder
                .join(&object.material)
                .canonicalize()
                .with_context(|| {
                    format!(
                        "material {} in {}",
                        object.material.display(),
                        path.display()
                    )
                })?;
            ensure!(material.starts_with(&root), "material outside the project");
            let material: Material = crate::read_json(&material)?;
            ensure!(material.version == 1, "unsupported material version");
            let name = mesh
                .file_stem()
                .context("missing mesh name")?
                .to_string_lossy()
                .into_owned();
            let mut node = Node::new(index as u64 + 1, name, Some(mesh.to_owned()));
            node.mesh_uid = crate::registry::index(&root)
                .ok()
                .and_then(|index| index.uid(&path_string(mesh)).map(str::to_owned));
            node.color = material.base_color;
            node.transform = object.transform;
            document.nodes.push(node);
        }
        document.validate()?;
        Ok(document)
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    fn validate_fields(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "unsupported Astrae scene version {}",
            self.version
        );
        self.camera.validate()?;
        ensure!(
            self.play_camera.is_none_or(|id| self
                .nodes
                .iter()
                .any(|node| node.id == id && node.camera.is_some())),
            "missing launch camera"
        );
        self.light.validate()?;
        self.environment.validate()?;
        for node in &self.nodes {
            if let Some(character) = &node.character {
                character
                    .hair
                    .validate()
                    .with_context(|| format!("hair on {}", node.name))?;
                let strength = character.body_inertia;
                ensure!(
                    strength.chest <= BodyInertia::MAX_CHEST_PERCENT,
                    "chest inertia on {} exceeds {}%",
                    node.name,
                    BodyInertia::MAX_CHEST_PERCENT
                );
                ensure!(
                    strength.hips <= BodyInertia::MAX_HIPS_PERCENT,
                    "hip inertia on {} exceeds {}%",
                    node.name,
                    BodyInertia::MAX_HIPS_PERCENT
                );
                let mut names = HashSet::new();
                ensure!(
                    node.mesh.is_some()
                        && character
                            .wardrobe
                            .iter()
                            .all(|item| !item.node.trim().is_empty()
                                && !item.label.trim().is_empty()
                                && names.insert(&item.node)),
                    "invalid character or duplicate garment on {}",
                    node.name
                );
            }
            if let Some(material) = &node.material {
                material
                    .validate()
                    .with_context(|| format!("material on node {}", node.id))?;
            }
            if let Some(light) = node.light {
                light.validate()?;
            }
            if let Some(lens) = node.camera {
                lens.at(Mat4::IDENTITY).validate()?;
            }
            ensure!(
                node.id != 0 && node.transform.is_valid() && crate::color_is_valid(node.color),
                "invalid node {}",
                node.id
            );
            ensure!(
                node.axis_scale.is_none_or(|scale| scale
                    .into_iter()
                    .all(|axis| axis.is_finite() && axis.abs() >= 1.0e-6)),
                "invalid axis scale on node {}",
                node.id
            );
            if let Some(path) = &node.mesh {
                ensure!(
                    relative_asset(path),
                    "invalid asset path {}",
                    path.display()
                );
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        self.validate_fields()?;
        self.world_poses()?;
        Ok(())
    }

    pub fn world_poses(&self) -> Result<HashMap<u64, (Mat4, bool)>> {
        let index: HashMap<_, _> = self.nodes.iter().map(|node| (node.id, node)).collect();
        ensure!(index.len() == self.nodes.len(), "duplicate node ID");
        let mut poses = HashMap::with_capacity(index.len());
        let mut stack = Vec::new();
        let mut visiting = HashSet::new();
        for start in &self.nodes {
            let mut id = Some(start.id);
            let mut parent = (Mat4::IDENTITY, true);
            while let Some(current) = id {
                if let Some(&known) = poses.get(&current) {
                    parent = known;
                    break;
                }
                ensure!(
                    visiting.insert(current),
                    "scene hierarchy has a cycle at {current}"
                );
                let node = index
                    .get(&current)
                    .with_context(|| format!("missing parent {current}"))?;
                stack.push(*node);
                id = node.parent;
            }
            while let Some(node) = stack.pop() {
                parent = (parent.0 * node.local_matrix(), parent.1 && node.visible);
                ensure!(
                    parent.0.is_finite(),
                    "world transform overflow on node {}",
                    node.id
                );
                poses.insert(node.id, parent);
                visiting.remove(&node.id);
            }
        }
        Ok(poses)
    }

    fn camera_parent_pose(&self, mut parent: Option<u64>) -> Option<Mat4> {
        let mut pose = Mat4::IDENTITY;
        let mut remaining = self.nodes.len();
        while let Some(id) = parent {
            remaining = remaining.checked_sub(1)?;
            let node = self.nodes.iter().find(|node| node.id == id)?;
            pose = node.local_matrix() * pose;
            parent = node.parent;
        }
        Some(pose)
    }

    pub fn camera_for_node(&self, id: u64) -> Option<Camera> {
        let node = self.nodes.iter().find(|node| node.id == id)?;
        let lens = node.camera?;
        Some(lens.at(self.camera_parent_pose(node.parent)? * node.local_matrix()))
    }

    pub fn set_node_camera_pose(&mut self, id: u64, camera: Camera) -> Option<()> {
        let index = self.nodes.iter().position(|node| node.id == id)?;
        self.nodes[index].camera?;
        let inverse = self.camera_parent_pose(self.nodes[index].parent)?.inverse();
        if !inverse.is_finite() {
            return None;
        }
        let node = &mut self.nodes[index];
        node.transform.translation = inverse.transform_point3(camera.position.into()).into();
        let sign = node.axis_scale.map_or(1., |scale| scale[2].signum());
        let forward = (inverse.transform_vector3(camera.forward()) * sign).normalize();
        let yaw = forward.x.atan2(-forward.z);
        let pitch = forward.y.asin();
        let rotation = Quat::from_rotation_y(-yaw) * Quat::from_rotation_x(pitch);
        let (x, y, z) = rotation.to_euler(EulerRot::XYZ);
        node.transform.rotation_degrees = [x, y, z].map(f32::to_degrees);
        Some(())
    }

    /// Resolve node mesh references against the project's asset manifest, updating
    /// both the current path hint and the stable UID.
    pub fn bind_assets(&mut self, root: &Path) -> Result<()> {
        self.resolve_assets(root, false)
    }

    /// Missing resources have a synthetic runtime path. Store their original
    /// hints and UIDs so saving an unrelated edit cannot break recovery.
    pub fn bind_assets_for_save(&mut self, root: &Path) -> Result<()> {
        self.resolve_assets(root, true)
    }

    fn resolve_assets(&mut self, root: &Path, saving: bool) -> Result<()> {
        let index = crate::registry::index(root)?;
        if let Some(source) = &mut self.native {
            source.bind_assets(&index, saving);
        }
        let bind = |path: &mut String, uid: &mut Option<String>| {
            index.read_ref(path, uid);
            if saving {
                index.save_ref(path, uid);
            }
        };
        if let Some(map) = &mut self.environment.map {
            let mut path = path_string(map);
            bind(&mut path, &mut self.environment.map_uid);
            *map = path.into();
        }
        for node in &mut self.nodes {
            if let Some(material) = &mut node.material {
                material.edit_references(bind);
            }
            let Some(mesh) = &mut node.mesh else {
                continue;
            };
            let portability = path_string(mesh);
            let mut uid = node.mesh_uid.take();
            let mut path = portability.clone();
            bind(&mut path, &mut uid);
            if path != portability || mesh.to_string_lossy().contains('\\') {
                *mesh = PathBuf::from(path);
            }
            node.mesh_uid = uid;
        }
        Ok(())
    }

    pub fn load(&self, root: &Path, assets: &mut Assets) -> Result<Scene> {
        self.validate_fields()?;
        let poses = self.world_poses()?;
        let mut objects = Vec::new();
        for node in &self.nodes {
            let (matrix, visible) = poses[&node.id];
            if !visible
                || node
                    .mesh
                    .as_deref()
                    .is_some_and(crate::files::is_image_reference)
            {
                continue;
            }
            let Some(mesh) = node
                .load_mesh(root, assets)
                .with_context(|| format!("object {}", node.name))?
            else {
                continue;
            };
            let material = assets
                .node_material(root, node, mesh, None)
                .with_context(|| format!("material on {}", node.name))?;
            objects.push(Object {
                mesh,
                material,
                transform: node.transform,
                // Keep a simple root transform editable by runtime callers. Only
                // hierarchy and per-axis scale need a separate world matrix.
                model_override: (node.parent.is_some() || node.axis_scale.is_some())
                    .then_some(matrix),
            });
        }
        let mut lighting = self.lighting(&poses);
        lighting.resolve_environment(root)?;
        let camera = self
            .play_camera
            .and_then(|id| self.camera_for_node(id))
            .unwrap_or(self.camera);
        Ok(Scene {
            camera,
            light: self.light,
            lighting,
            objects,
            legacy_lighting: self.scene_lighting_with_poses(root, &poses),
        })
    }

    pub fn scene_lighting(&self, root: &Path) -> Option<crate::SceneLighting> {
        self.native.as_ref()?;
        let poses = self.world_poses().unwrap_or_default();
        self.scene_lighting_with_poses(root, &poses)
    }

    pub fn scene_lighting_with_poses(
        &self,
        root: &Path,
        poses: &HashMap<u64, (Mat4, bool)>,
    ) -> Option<crate::SceneLighting> {
        self.native.as_ref()?;
        let lights = self.native_lights_with_poses(poses);
        let environment = self.native_environment();
        let probe = resolve_asset(root, Path::new(SCENE_LIGHT_PROBE))
            .ok()
            .filter(|p| p.is_file());
        (!lights.is_empty() || environment.is_some() || probe.is_some()).then_some(
            crate::SceneLighting {
                lights,
                environment,
                probe,
            },
        )
    }
}

pub fn relative_asset(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|component| matches!(component, Component::Normal(name) if !name.to_string_lossy().contains(':')))
}

pub fn resolve_asset(root: &Path, path: &Path) -> Result<PathBuf> {
    resolve_asset_ref(root, path, None)
}

/// Like [`resolve_asset`], but prefers the scene's stored asset UID over the
/// path hint when both are present.
pub fn resolve_asset_ref(root: &Path, path: &Path, uid: Option<&str>) -> Result<PathBuf> {
    ensure!(relative_asset(path), "expected an asset-relative path");
    let root = root
        .canonicalize()
        .with_context(|| format!("resolving asset root {}", root.display()))?;
    let portable = path.to_string_lossy().replace('\\', "/");
    let resolved = crate::registry::index(&root)?.resolve(&portable, uid);
    let absolute = root
        .join(&resolved)
        .canonicalize()
        .with_context(|| format!("locating {}", path.display()))?;
    ensure!(
        absolute.starts_with(&root),
        "{} escapes the asset root",
        path.display()
    );
    Ok(absolute)
}

pub(crate) fn path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub fn matrix(transform: Transform) -> Mat4 {
    let [x, y, z] = transform.rotation_degrees.map(f32::to_radians);
    Mat4::from_scale_rotation_translation(
        Vec3::splat(transform.scale),
        Quat::from_euler(EulerRot::XYZ, x, y, z),
        transform.translation.into(),
    )
}

pub fn from_matrix(matrix: Mat4) -> Transform {
    let (scale, rotation, translation) = matrix.to_scale_rotation_translation();
    let (x, y, z) = rotation.to_euler(EulerRot::XYZ);
    Transform {
        translation: translation.into(),
        rotation_degrees: [x, y, z].map(f32::to_degrees),
        scale: scale.x,
    }
}

/// Aim direction of a transform's local -Z axis.
pub(crate) fn aim_direction(matrix: Mat4) -> Vec3 {
    matrix.transform_vector3(-Vec3::Z).normalize()
}

/// Copy translation and -Z look direction from `matrix` into a camera.
pub(crate) fn aim_camera(camera: &mut Camera, matrix: Mat4) {
    let direction = aim_direction(matrix);
    camera.position = matrix.w_axis.truncate().into();
    camera.yaw_degrees = direction.x.atan2(-direction.z).to_degrees();
    camera.pitch_degrees = direction.y.asin().to_degrees().clamp(-89., 89.);
}

/// Split a pose into the editor's uniform-scale transform plus optional
/// per-axis scale. Callers decide whether non-uniform scale is supported.
pub(crate) fn decompose_pose(
    translation: Vec3,
    rotation: Quat,
    scale: Vec3,
    uniform: bool,
) -> (Transform, Option<[f32; 3]>) {
    let (x, y, z) = rotation.normalize().to_euler(EulerRot::XYZ);
    (
        Transform {
            translation: translation.into(),
            rotation_degrees: [x, y, z].map(f32::to_degrees),
            scale: if uniform { scale.x } else { 1. },
        },
        (!uniform).then_some(scale.into()),
    )
}
