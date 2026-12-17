use std::{collections::HashMap, path::Path};

use anyhow::Result;
use astrae_assets::{
    Assets, Camera, DirectionalLight, Material, MaterialId, MeshId,
    authoring::{Document, Node},
    lighting::{Environment, Lighting},
};
use astrae_render::{Frame, RenderObject, SceneMaterials};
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

/// CPU-side geometry and the indices used for viewport selection.
pub struct PreviewScene {
    pub(super) assets: Assets,
    pub(crate) frame: Frame,
    pub(crate) lighting: Lighting,
    pub cameras: Vec<(u64, Camera)>,
    pub(super) materials_main: SceneMaterials,
    pub(super) materials_camera: SceneMaterials,
    pub(super) revision: u64,
    materials: HashMap<[u32; 3], MaterialId>,
    nodes: Vec<RenderNode>,
    node_meshes: HashMap<u64, MeshId>,
    poses: HashMap<u64, (Mat4, bool)>,
    children: HashMap<u64, Vec<u64>>,
    pub error: Option<String>,
    last: Option<Vec<Node>>,
    last_environment: Option<Environment>,
    bounds: HashMap<MeshId, (Vec3, Vec3)>,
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
            lighting: Lighting::default(),
            cameras: Vec::new(),
            materials_main: SceneMaterials::default(),
            materials_camera: SceneMaterials::default(),
            materials: HashMap::new(),
            nodes: Vec::new(),
            node_meshes: HashMap::new(),
            poses: HashMap::new(),
            children: HashMap::new(),
            error: None,
            last: None,
            last_environment: None,
            bounds: HashMap::new(),
            revision: 0,
        }
    }
}

impl PreviewScene {
    pub fn sync(&mut self, doc: &Document, root: &Path, reload: bool) -> Result<()> {
        let DirectionalLight { direction, color } = doc.light;
        self.frame.light_direction = Vec3::from_array(direction).normalize_or_zero();
        self.frame.light_color = color.into();
        if !reload
            && self.last.as_deref() == Some(doc.nodes.as_slice())
            && self.last_environment.as_ref() == Some(&doc.environment)
        {
            return Ok(());
        }
        let poses = doc.world_poses()?;
        self.lighting = doc.lighting(&poses);
        if reload {
            self.assets = Assets::default();
            self.materials_main = SceneMaterials::default();
            self.materials_camera = SceneMaterials::default();
            self.materials.clear();
            self.bounds.clear();
        }
        self.nodes.clear();
        self.cameras.clear();
        self.node_meshes.clear();
        self.frame.objects.clear();
        let mut errors = Vec::new();
        for node in &doc.nodes {
            let (model, visible) = poses[&node.id];
            if !visible {
                continue;
            }
            if let Some(lens) = node.camera {
                self.cameras.push((node.id, lens.at(model)));
            }
            let mesh = match node.load_mesh(root, &mut self.assets) {
                Ok(Some(mesh)) => mesh,
                Ok(None) => continue,
                Err(error) => {
                    errors.push(format!("{}: {error:#}", node.name));
                    continue;
                }
            };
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
        if let Err(error) = self.lighting.resolve_environment(root) {
            self.lighting.environment.map = None;
            errors.push(format!("Окружение: {error:#}"));
        }
        self.materials_main
            .prepare(&mut self.assets, &self.frame, &self.lighting);
        self.materials_camera
            .prepare(&mut self.assets, &self.frame, &self.lighting);
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
        self.poses = poses;
        self.children = selection_outline::children(&doc.nodes);
        self.last = Some(doc.nodes.clone());
        self.last_environment = Some(doc.environment.clone());
        self.revision += 1;
        Ok(())
    }

    pub fn pick(&self, origin: Vec3, ray: Vec3) -> Option<u64> {
        self.hit(origin, ray, f32::INFINITY).map(|(id, _)| id)
    }

    pub fn lights(&self) -> &[astrae_assets::lighting::WorldLight] {
        &self.lighting.lights
    }

    pub fn render_error(&self) -> Option<&str> {
        self.error
            .as_deref()
            .or_else(|| self.materials_main.environment_error())
    }

    pub fn surface_distance(&self, origin: Vec3, ray: Vec3, limit: f32) -> Option<f32> {
        self.hit(origin, ray, limit).map(|(_, distance)| distance)
    }

    fn hit(&self, origin: Vec3, ray: Vec3, mut best: f32) -> Option<(u64, f32)> {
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
        selected.map(|id| (id, best))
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
    }
}
