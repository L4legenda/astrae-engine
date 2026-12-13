use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::{Assets, Camera, DirectionalLight, Material, Object, Scene, Transform};

pub mod native;
pub const SUFFIX: &str = ".scene";
pub const LEGACY_SUFFIX: &str = ".astrae.scene";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub version: u32,
    pub name: String,
    pub camera: Camera,
    pub light: DirectionalLight,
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
    pub color: [f32; 3],
    pub visible: bool,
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
            parent: None,
            color: Self::DEFAULT_COLOR,
            visible: true,
            axis_scale: None,
            transform: Transform {
                translation: [0.; 3],
                rotation_degrees: [0.; 3],
                scale: 1.,
            },
        }
    }

    pub fn local_matrix(&self) -> Mat4 {
        let matrix = matrix(self.transform);
        self.axis_scale
            .map_or(matrix, |scale| matrix * Mat4::from_scale(scale.into()))
    }
}

impl Document {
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
            native: None,
        }
    }

    pub fn read(path: &Path) -> Result<Self> {
        if native::is_source(path) || native::is_packed(path) {
            return native::open(path, native::asset_root(path)?);
        }
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let document: Self =
            serde_json::from_slice(&data).with_context(|| format!("parsing {}", path.display()))?;
        document.validate()?;
        Ok(document)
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
            let mesh = folder.join(&object.mesh).canonicalize()?;
            let mesh = mesh
                .strip_prefix(&root)
                .context("mesh outside the project")?;
            let material = folder.join(object.material).canonicalize()?;
            ensure!(material.starts_with(&root), "material outside the project");
            let material: Material = crate::read_json(&material)?;
            ensure!(material.version == 1, "unsupported material version");
            let name = mesh
                .file_stem()
                .context("missing mesh name")?
                .to_string_lossy()
                .into_owned();
            let mut node = Node::new(index as u64 + 1, name, Some(mesh.to_owned()));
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

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "unsupported Astrae scene version {}",
            self.version
        );
        let camera = self.camera;
        ensure!(
            camera.position.into_iter().all(f32::is_finite)
                && camera.yaw_degrees.is_finite()
                && camera.pitch_degrees.abs() <= 89.0
                && (1.0..179.0).contains(&camera.fov_degrees)
                && camera.near.is_finite()
                && camera.near > 0.0
                && camera.far.is_finite()
                && camera.far > camera.near,
            "invalid camera"
        );
        ensure!(
            Vec3::from_array(self.light.direction)
                .try_normalize()
                .is_some()
                && crate::color_is_valid(self.light.color),
            "invalid directional light"
        );
        for node in &self.nodes {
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

    pub fn load(&self, root: &Path, assets: &mut Assets) -> Result<Scene> {
        self.validate()?;
        let poses = self.world_poses()?;
        let mut colors = HashMap::new();
        let mut objects = Vec::new();
        for node in &self.nodes {
            let (matrix, visible) = poses[&node.id];
            let Some(path) = node.mesh.as_ref().filter(|_| visible) else {
                continue;
            };
            let mesh = assets.load_mesh(&resolve_asset(root, path)?)?;
            let material = *colors
                .entry(node.color.map(f32::to_bits))
                .or_insert_with(|| {
                    assets.add_material(Material {
                        version: 1,
                        base_color: node.color,
                    })
                });
            objects.push(Object {
                mesh,
                material,
                transform: node.transform,
                model_override: Some(matrix),
            });
        }
        Ok(Scene {
            camera: self.camera,
            light: self.light,
            objects,
        })
    }
}

pub fn relative_asset(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|component| matches!(component, Component::Normal(name) if !name.to_string_lossy().contains(':')))
}

pub fn resolve_asset(root: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(relative_asset(path), "expected an asset-relative path");
    let absolute = root
        .join(path)
        .canonicalize()
        .with_context(|| format!("locating {}", path.display()))?;
    ensure!(
        absolute.starts_with(root.canonicalize()?),
        "{} escapes the asset root",
        path.display()
    );
    Ok(absolute)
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
