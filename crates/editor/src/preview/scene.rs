use std::{collections::HashMap, path::Path};

use anyhow::Result;
use astrae_assets::{
    Assets, DirectionalLight, Material, MaterialId, MeshId,
    authoring::{
        Document, Node,
        native::{NativeEnvironment, NativeLight},
    },
    model::{ModelMeshId, PbrMaterialId},
};
use astrae_render::{Frame, RenderObject};
use egui::Rect;
use glam::{Mat4, Vec3, Vec4};

use crate::{
    editor::Tab,
    navigation::{CameraView, from_clip},
    selection::Target,
    selection_outline,
};

struct RenderNode {
    id: u64,
    model: Mat4,
    mesh: MeshId,
}

/// One PBR primitive ready for the textured preview renderer.
pub(super) struct PbrRenderNode {
    pub(super) mesh: ModelMeshId,
    pub(super) material: PbrMaterialId,
    pub(super) model: Mat4,
    pub(super) joints: Option<Vec<Mat4>>,
}

/// CPU-side geometry and the indices used for viewport selection.
pub struct PreviewScene {
    pub(super) assets: Assets,
    pub(super) frame: Frame,
    pub(super) revision: u64,
    materials: HashMap<[u32; 3], MaterialId>,
    nodes: Vec<RenderNode>,
    node_meshes: HashMap<u64, MeshId>,
    poses: HashMap<u64, (Mat4, bool)>,
    children: HashMap<u64, Vec<u64>>,
    pub error: Option<String>,
    last: Option<Vec<Node>>,
    bounds: HashMap<MeshId, (Vec3, Vec3)>,
    pub(super) pbr_nodes: Vec<PbrRenderNode>,
    pub(super) pbr_lights: Vec<NativeLight>,
    pub(super) pbr_environment: Option<NativeEnvironment>,
    pub(super) probe_path: Option<std::path::PathBuf>,
    pub(super) pbr_doc_light: DirectionalLight,
}

impl Default for PreviewScene {
    fn default() -> Self {
        Self {
            frame: Frame {
                view_projection: Mat4::IDENTITY,
                light_direction: -Vec3::Y,
                light_color: Vec3::ONE,
                objects: Vec::new(),
            },
            assets: Assets::default(),
            materials: HashMap::new(),
            nodes: Vec::new(),
            node_meshes: HashMap::new(),
            poses: HashMap::new(),
            children: HashMap::new(),
            error: None,
            last: None,
            bounds: HashMap::new(),
            pbr_nodes: Vec::new(),
            pbr_lights: Vec::new(),
            pbr_environment: None,
            probe_path: None,
            pbr_doc_light: DirectionalLight {
                direction: [0.4, -0.75, -0.55],
                color: [1.0, 0.94, 0.84],
            },
            revision: 0,
        }
    }
}

impl PreviewScene {
    pub fn sync(&mut self, doc: &Document, root: &Path, reload: bool) -> Result<()> {
        let DirectionalLight { direction, color } = doc.light;
        self.frame.light_direction = Vec3::from_array(direction).normalize_or_zero();
        self.frame.light_color = color.into();
        if !reload && self.last.as_deref() == Some(doc.nodes.as_slice()) {
            return Ok(());
        }
        let poses = doc.world_poses()?;
        if reload {
            self.assets = Assets::default();
            self.materials.clear();
            self.bounds.clear();
        }
        self.nodes.clear();
        self.node_meshes.clear();
        self.frame.objects.clear();
        self.pbr_nodes.clear();
        self.pbr_lights = doc.native_lights();
        self.pbr_environment = doc.native_environment();
        self.pbr_doc_light = doc.light;
        self.probe_path =
            Some(root.join("lighting/office_probe.ktx2")).filter(|path| path.is_file());
        let mut errors = Vec::new();
        for node in &doc.nodes {
            let (model, visible) = poses[&node.id];
            if !visible {
                continue;
            }
            let resolved = match &node.mesh {
                Some(path) => {
                    match crate::preview::scene::resolve_mesh(root, path, node.mesh_uid.as_deref())
                    {
                        Ok(path) => Some(path),
                        Err(error) => {
                            errors.push(format!("{}: {error:#}", node.name));
                            continue;
                        }
                    }
                }
                None => None,
            };
            let Some(resolved) = resolved else {
                continue;
            };
            let mesh = match self.assets.load_mesh(&resolved) {
                Ok(mesh) => mesh,
                Err(error) => {
                    errors.push(format!("{}: {error:#}", node.name));
                    continue;
                }
            };
            // Textured PBR model for the material/lit preview path.
            if let Ok(model_id) = self.assets.load_model(&resolved) {
                let pbr_model = self.assets.model(model_id);
                let rest = pbr_model.rest_pose();
                let node_matrices = pbr_model.world_matrices(&rest);
                let joint_sets: Vec<Vec<Mat4>> = (0..pbr_model.skins.len())
                    .map(|skin| pbr_model.joint_matrices(skin, &node_matrices))
                    .collect();
                let mut added = Vec::new();
                for (model_node, node_matrix) in pbr_model.nodes.iter().zip(&node_matrices) {
                    if !model_node.visible || model_node.primitives.is_empty() {
                        continue;
                    }
                    if let Some(skin) = model_node.skin {
                        let joints = joint_sets.get(skin).cloned();
                        for primitive in &model_node.primitives {
                            added.push(PbrRenderNode {
                                mesh: primitive.mesh,
                                material: primitive.material,
                                model,
                                joints: joints.clone(),
                            });
                        }
                    } else {
                        let transform = model * node_matrix * model_node.mesh_transform;
                        for primitive in &model_node.primitives {
                            added.push(PbrRenderNode {
                                mesh: primitive.mesh,
                                material: primitive.material,
                                model: transform,
                                joints: None,
                            });
                        }
                    }
                }
                self.pbr_nodes.extend(added);
            }
            self.bounds.entry(mesh).or_insert_with(|| {
                self.assets.mesh(mesh).vertices.iter().fold(
                    (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                    |(min, max), vertex| {
                        let position = Vec3::from_array(vertex.position);
                        (min.min(position), max.max(position))
                    },
                )
            });
            let material = *self
                .materials
                .entry(node.color.map(f32::to_bits))
                .or_insert_with(|| {
                    self.assets.add_material(Material {
                        version: 1,
                        base_color: node.color,
                    })
                });
            let radius = self.assets.mesh(mesh).radius
                * model
                    .x_axis
                    .truncate()
                    .length()
                    .max(model.y_axis.truncate().length())
                    .max(model.z_axis.truncate().length());
            self.node_meshes.insert(node.id, mesh);
            self.nodes.push(RenderNode {
                id: node.id,
                model,
                mesh,
            });
            self.frame
                .objects
                .push(RenderObject::new(mesh, material, model, radius));
        }
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
        self.poses = poses;
        self.children = selection_outline::children(&doc.nodes);
        self.last = Some(doc.nodes.clone());
        self.revision += 1;
        Ok(())
    }

    pub fn pick(&self, origin: Vec3, ray: Vec3) -> Option<u64> {
        let mut best = f32::INFINITY;
        let mut selected = None;
        for node in &self.nodes {
            let inverse = node.model.inverse();
            let start = inverse.transform_point3(origin);
            let dir = inverse.transform_vector3(ray);
            if !ray_bounds(start, dir, self.bounds[&node.mesh], best) {
                continue;
            }
            let mesh = self.assets.mesh(node.mesh);
            for triangle in mesh.indices.chunks_exact(3) {
                let position =
                    |index: u32| Vec3::from_array(mesh.vertices[index as usize].position);
                let a = position(triangle[0]);
                let ab = position(triangle[1]) - a;
                let ac = position(triangle[2]) - a;
                let p = dir.cross(ac);
                let det = ab.dot(p);
                if det.abs() < 1e-8 {
                    continue;
                }
                let s = start - a;
                let u = s.dot(p) / det;
                let q = s.cross(ab);
                let v = dir.dot(q) / det;
                let t = ac.dot(q) / det;
                if u >= 0. && v >= 0. && u + v <= 1. && t >= 0. && t < best {
                    selected = Some(node.id);
                    best = t;
                }
            }
        }
        selected
    }

    pub fn paint_selection(
        &self,
        painter: &egui::Painter,
        tab: &Tab,
        camera: CameraView,
        rect: Rect,
    ) {
        if tab.selection.ids().next().is_none() {
            return;
        }
        let mesh_bounds = |id| {
            self.node_meshes
                .get(&id)
                .and_then(|mesh| self.bounds.get(mesh).copied())
        };
        if self.last.as_deref() == Some(tab.document.nodes.as_slice()) {
            selection_outline::paint(
                painter,
                rect,
                camera,
                &tab.selection,
                &self.poses,
                &self.children,
                mesh_bounds,
            );
        } else if let Ok(poses) = tab.document.world_poses() {
            let children = selection_outline::children(&tab.document.nodes);
            selection_outline::paint(
                painter,
                rect,
                camera,
                &tab.selection,
                &poses,
                &children,
                mesh_bounds,
            );
        }
    }

    pub fn pick_box(&self, matrix: Mat4, viewport: Rect, selection: Rect) -> Vec<Target> {
        self.nodes
            .iter()
            .filter(|node| {
                projected_bounds(matrix * node.model, viewport, self.bounds[&node.mesh])
                    .is_some_and(|bounds| bounds.intersects(selection))
            })
            .map(|node| Target::Node(node.id))
            .collect()
    }
}

fn ray_bounds(origin: Vec3, ray: Vec3, (min, max): (Vec3, Vec3), mut end: f32) -> bool {
    let mut start = 0.0_f32;
    for axis in 0..3 {
        if ray[axis].abs() < 1e-8 {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return false;
            }
        } else {
            let a = (min[axis] - origin[axis]) / ray[axis];
            let b = (max[axis] - origin[axis]) / ray[axis];
            start = start.max(a.min(b));
            end = end.min(a.max(b));
        }
    }
    end >= start
}

fn corners((min, max): (Vec3, Vec3)) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        )
    })
}

fn edges() -> impl Iterator<Item = (usize, usize)> {
    (0..8).flat_map(|i| {
        [1, 2, 4]
            .into_iter()
            .filter(move |bit| i & bit == 0)
            .map(move |bit| (i, i ^ bit))
    })
}

fn resolve_mesh(root: &Path, path: &Path, uid: Option<&str>) -> Result<std::path::PathBuf> {
    astrae_assets::authoring::resolve_asset_ref(root, path, uid)
}

fn projected_bounds(matrix: Mat4, rect: Rect, bounds: (Vec3, Vec3)) -> Option<Rect> {
    let clip = corners(bounds).map(|point| matrix * point.extend(1.));
    let mut result = Rect::NOTHING;
    let mut add = |point: Vec4| {
        if let Some(pos) = from_clip(point, rect, 0.0..1.00001) {
            result.extend_with(pos);
        }
    };
    for point in clip {
        add(point);
    }
    for (a, b) in edges() {
        let [a, b] = [clip[a], clip[b]];
        for (da, db) in [(a.z, b.z), (a.w - a.z, b.w - b.z)] {
            if (da < 0.) != (db < 0.) {
                let mut point = a.lerp(b, da / (da - db));
                point.z = point.z.clamp(0., point.w.max(0.));
                add(point);
            }
        }
    }
    let result = result.intersect(rect);
    (result.width() >= 0. && result.height() >= 0.).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_and_player_resolve_the_same_mesh_when_the_path_hint_is_stale() {
        let root = tempfile::tempdir().unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        for name in ["crate.glb", "orb.glb"] {
            std::fs::copy(fixtures.join(name), root.path().join(name)).unwrap();
        }
        astrae_assets::registry::Scanner::new(root.path())
            .unwrap()
            .run(None)
            .unwrap();
        let registry = astrae_assets::registry::index(root.path()).unwrap();
        let mut node = Node::new(1, "Cube".into(), Some("orb.glb".into()));
        node.mesh_uid = Some(registry.uid("crate.glb").unwrap().to_owned());
        let mut document = Document::new("Test".into());
        document.nodes.push(node);

        let mut runtime_assets = Assets::default();
        let runtime = document.load(root.path(), &mut runtime_assets).unwrap();
        let runtime_mesh = runtime_assets.mesh(runtime.objects[0].mesh);
        let mut preview = PreviewScene::default();
        preview.sync(&document, root.path(), false).unwrap();
        let preview_mesh = preview.assets.mesh(preview.nodes[0].mesh);
        assert_eq!(preview_mesh.indices, runtime_mesh.indices);
        assert_eq!(preview_mesh.vertices.len(), runtime_mesh.vertices.len());
        assert!(
            !preview.pbr_nodes.is_empty(),
            "the textured preview path also loads PBR primitives"
        );
        assert!(!preview.pbr_nodes.iter().all(|node| node.joints.is_some()));
    }
}
