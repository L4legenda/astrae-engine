use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use serde::{Deserialize, Serialize};

pub mod authoring;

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

#[derive(Default)]
pub struct Assets {
    meshes: Vec<Mesh>,
    materials: Vec<Material>,
    mesh_paths: HashMap<PathBuf, MeshId>,
    material_paths: HashMap<PathBuf, MaterialId>,
}

impl Assets {
    pub fn mesh(&self, id: MeshId) -> &Mesh {
        &self.meshes[id.0]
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

    pub fn load_mesh(&mut self, path: &Path) -> Result<MeshId> {
        let path = canonical_path(path)?;
        if let Some(id) = self.mesh_paths.get(&path) {
            return Ok(*id);
        }
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let mesh =
            decode_mesh(&bytes).with_context(|| format!("loading mesh {}", path.display()))?;
        let id = self.add_mesh(mesh);
        self.mesh_paths.insert(path, id);
        Ok(id)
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
        let document: SceneDocument = read_json(path)?;
        self.resolve_scene(document, path)
            .with_context(|| format!("loading scene {}", path.display()))
    }

    fn resolve_scene(&mut self, document: SceneDocument, path: &Path) -> Result<Scene> {
        ensure!(
            document.version == 1,
            "unsupported scene version {}",
            document.version
        );
        let camera = document.camera;
        ensure!(
            camera.position.into_iter().all(f32::is_finite)
                && camera.yaw_degrees.is_finite()
                && camera.pitch_degrees.abs() <= 89.0
                && (1.0..179.0).contains(&camera.fov_degrees)
                && camera.near.is_finite()
                && camera.near > 0.0
                && camera.far.is_finite()
                && camera.far > camera.near,
            "invalid camera parameters"
        );
        let light = document.light;
        let direction = Vec3::from_array(light.direction);
        ensure!(
            direction.try_normalize().is_some() && color_is_valid(light.color),
            "invalid directional light"
        );
        let root = path.parent().unwrap_or_else(|| Path::new("."));
        let mut objects = Vec::with_capacity(document.objects.len());
        for (index, object) in document.objects.into_iter().enumerate() {
            ensure!(
                object.transform.is_valid(),
                "object {index}: invalid transform"
            );
            let mesh = self
                .load_mesh(&root.join(&object.mesh))
                .with_context(|| format!("object {index}, mesh {}", object.mesh.display()))?;
            let material = self
                .load_material(&root.join(&object.material))
                .with_context(|| {
                    format!("object {index}, material {}", object.material.display())
                })?;
            objects.push(Object {
                model_override: None,
                mesh,
                material,
                transform: object.transform,
            });
        }
        Ok(Scene {
            camera,
            light,
            objects,
        })
    }
}

fn canonical_path(path: &Path) -> Result<PathBuf> {
    path.canonicalize()
        .with_context(|| format!("resolving {}", path.display()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}

fn color_is_valid(color: [f32; 3]) -> bool {
    color
        .into_iter()
        .all(|channel| (0.0..=1.0).contains(&channel))
}

fn decode_mesh(bytes: &[u8]) -> Result<Mesh> {
    let document = gltf::Gltf::from_slice(bytes)?;
    let blob = document
        .blob
        .as_deref()
        .context("expected a GLB binary chunk")?;
    ensure!(
        document.buffers().all(|buffer| {
            matches!(buffer.source(), gltf::buffer::Source::Bin) && buffer.length() <= blob.len()
        }),
        "expected embedded GLB buffers"
    );
    let mut meshes = document.meshes();
    let mesh = meshes.next().context("GLB contains no mesh")?;
    ensure!(meshes.next().is_none(), "expected one mesh per GLB");
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut radius = 0.0f32;
    for primitive in mesh.primitives() {
        ensure!(
            primitive.mode() == gltf::mesh::Mode::Triangles,
            "expected triangle primitives"
        );
        let reader = primitive.reader(|_| Some(blob));
        let positions = reader.read_positions().context("missing POSITION")?;
        let normals = reader.read_normals().context("missing NORMAL")?;
        let vertex_count = positions.len();
        ensure!(
            vertex_count == normals.len() && vertex_count > 0,
            "invalid vertex attributes"
        );
        let base = u32::try_from(vertices.len())?;
        let end = base
            .checked_add(u32::try_from(vertex_count)?)
            .context("too many vertices")?;
        for (position, normal) in positions.zip(normals) {
            let distance = Vec3::from_array(position).length();
            ensure!(
                distance.is_finite() && Vec3::from_array(normal).try_normalize().is_some(),
                "invalid position or normal"
            );
            radius = radius.max(distance);
            vertices.push(Vertex { position, normal });
        }
        let primitive_indices = reader.read_indices().context("missing indices")?.into_u32();
        let start = indices.len();
        for index in primitive_indices {
            let index = base.checked_add(index).context("index overflow")?;
            ensure!(index < end, "index exceeds vertex count");
            indices.push(index);
        }
        let count = indices.len() - start;
        ensure!(
            count > 0 && count.is_multiple_of(3),
            "invalid triangle index count"
        );
    }
    ensure!(!indices.is_empty(), "mesh contains no triangles");
    u32::try_from(indices.len()).context("too many indices")?;
    Ok(Mesh {
        vertices,
        indices,
        radius,
    })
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

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DirectionalLight {
    /// World-space direction in which the light travels.
    pub direction: [f32; 3],
    pub color: [f32; 3],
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
    pub objects: Vec<Object>,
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

    fn example() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/scene.json")
    }

    #[test]
    fn scene_loads_with_cached_resources() {
        let mut assets = Assets::default();
        let scene = assets.load_scene(&example()).unwrap();
        let again = assets.load_scene(&example()).unwrap();
        assert!(!scene.objects.is_empty());
        for (object, repeated) in scene.objects.iter().zip(again.objects) {
            assert_eq!(object.mesh, repeated.mesh);
            assert_eq!(object.material, repeated.material);
        }
        assert_eq!(assets.meshes.len(), 3);
        assert_eq!(assets.materials.len(), 4);
    }

    #[test]
    fn missing_reference_reports_object_and_path() {
        let path = example();
        let mut doc: SceneDocument = read_json(&path).unwrap();
        doc.objects[0].mesh = "missing.glb".into();
        let error = Assets::default().resolve_scene(doc, &path).err().unwrap();
        let message = format!("{error:#}");
        assert!(message.contains("object 0"));
        assert!(message.contains("missing.glb"));
    }
}
