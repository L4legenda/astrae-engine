pub(super) mod animation;
mod thumbnail;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

use anyhow::Result;
#[cfg(test)]
use astrae_assets::authoring::Node;
use astrae_assets::{
    Assets, Camera, DirectionalLight, Material, MaterialId, MeshId, SceneLighting,
    authoring::{Document, SCENE_LIGHT_PROBE, native::Source},
    lighting::Lighting,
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

type ModelReference = (
    PathBuf,
    Option<String>,
    Option<(usize, Vec<astrae_assets::authoring::Garment>)>,
);

struct RenderNode {
    id: u64,
    reference: bool,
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
    pub(super) highlight: astrae_render::SkinHighlight,
    pub(super) highlighted_instance: usize,
    pub(super) highlight_revision: u64,
    pub(crate) revision: u64,
    pub(super) static_revision: u64,
    animations: animation::Animations,
    materials: HashMap<[u32; 3], MaterialId>,
    authored: HashMap<u64, MaterialId>,
    gradients: HashMap<(u64, MeshId), astrae_assets::model::GradientView>,
    material_paths: HashSet<PathBuf>,
    nodes: Vec<RenderNode>,
    node_meshes: HashMap<u64, MeshId>,
    model_paths: HashSet<PathBuf>,
    model_refs: HashSet<ModelReference>,
    resolved_models: HashMap<ModelReference, (PathBuf, MeshId)>,
    poses: HashMap<u64, (Mat4, bool)>,
    children: HashMap<u64, Vec<u64>>,
    pub error: Option<String>,
    last_tab: Option<(u64, u64)>,
    #[cfg(test)]
    last: Option<Vec<Node>>,
    last_source: Option<Source>,
    #[cfg(test)]
    last_environment: Option<astrae_assets::lighting::Environment>,
    bounds: HashMap<MeshId, (Vec3, Vec3)>,
    pub(crate) legacy_lighting: Option<SceneLighting>,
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
            highlight: Default::default(),
            highlighted_instance: 0,
            highlight_revision: 0,
            materials: HashMap::new(),
            authored: HashMap::new(),
            gradients: HashMap::new(),
            material_paths: HashSet::new(),
            nodes: Vec::new(),
            node_meshes: HashMap::new(),
            model_paths: HashSet::new(),
            model_refs: HashSet::new(),
            resolved_models: HashMap::new(),
            poses: HashMap::new(),
            children: HashMap::new(),
            error: None,
            last_tab: None,
            #[cfg(test)]
            last: None,
            last_source: None,
            #[cfg(test)]
            last_environment: None,
            bounds: HashMap::new(),
            legacy_lighting: None,
            revision: 0,
            static_revision: 0,
            animations: animation::Animations::default(),
        }
    }
}

impl PreviewScene {
    pub fn invalidate_files(&mut self, root: &Path, files: &BTreeSet<PathBuf>) {
        let models = self.assets.invalidate_files(files);
        let cached_model_changed = !self.model_paths.is_disjoint(&models);
        // A restored model can be absent from the cache. Check the current UID
        // binding as well as the path hint kept in the document.
        let restored_model = files
            .iter()
            .any(|path| astrae_assets::files::is_model(path))
            && astrae_assets::registry::index(root).is_ok_and(|index| {
                self.model_refs.iter().any(|(hint, uid, _)| {
                    let portable = hint.to_string_lossy().replace('\\', "/");
                    let resolved = index.resolve(&portable, uid.as_deref());
                    files.contains(&root.join(resolved)) || files.contains(&root.join(hint))
                })
            });
        let probe_changed = self
            .lighting
            .environment
            .map
            .as_ref()
            .is_some_and(|path| files.contains(path))
            || (self.last_source.is_some()
                && (files.contains(&root.join(SCENE_LIGHT_PROBE))
                    || self
                        .legacy_lighting
                        .as_ref()
                        .and_then(|light| light.probe.as_ref())
                        .is_some_and(|probe| files.contains(probe))));
        if probe_changed {
            self.materials_main.invalidate_probe();
            self.materials_camera.invalidate_probe();
        }
        self.resolved_models
            .retain(|_, (path, _)| !models.contains(path));
        if restored_model {
            self.resolved_models.clear();
        }
        let surface_changed = files.iter().any(|path| self.material_paths.contains(path));
        if cached_model_changed || restored_model || probe_changed || surface_changed {
            self.last_tab = None;
            #[cfg(test)]
            {
                self.last = None;
            }
        }
    }

    pub fn sync_tab(&mut self, tab: &Tab, root: &Path, reload: bool) -> Result<()> {
        let key = (tab.id, tab.scene_revision);
        self.update_light(&tab.document);
        if !reload && self.last_tab == Some(key) {
            return Ok(());
        }
        self.rebuild(&tab.document, root, reload)?;
        self.animations.restore_imports(tab.id);
        self.last_tab = Some(key);
        Ok(())
    }

    fn update_light(&mut self, doc: &Document) {
        let DirectionalLight { direction, color } = doc.light;
        self.frame.light_direction = Vec3::from_array(direction).normalize_or_zero();
        self.frame.light_color = color.into();
    }

    pub fn poses_for(&self, tab: &Tab) -> Option<&HashMap<u64, (Mat4, bool)>> {
        (self.last_tab == Some((tab.id, tab.scene_revision))).then_some(&self.poses)
    }

    #[cfg(test)]
    pub fn sync(&mut self, doc: &Document, root: &Path, reload: bool) -> Result<()> {
        self.update_light(doc);
        let same_source = match (&self.last_source, &doc.native) {
            (Some(last), Some(source)) => last.same_revision(source),
            (None, None) => true,
            _ => false,
        };
        if !reload
            && same_source
            && self.last.as_deref() == Some(doc.nodes.as_slice())
            && self.last_environment.as_ref() == Some(&doc.environment)
        {
            return Ok(());
        }
        self.rebuild(doc, root, reload)?;
        self.last = Some(doc.nodes.clone());
        Ok(())
    }

    fn rebuild(&mut self, doc: &Document, root: &Path, reload: bool) -> Result<()> {
        let poses = doc.world_poses()?;
        self.highlight.clear();
        self.lighting = doc.lighting(&poses);
        if reload {
            self.assets = Assets::default();
            self.materials_main = SceneMaterials::default();
            self.materials_camera = SceneMaterials::default();
            self.materials.clear();
            self.authored.clear();
            self.gradients.clear();
            self.bounds.clear();
            self.resolved_models.clear();
        }
        self.animations.reset(reload);
        self.nodes.clear();
        self.cameras.clear();
        self.node_meshes.clear();
        self.model_paths.clear();
        self.material_paths.clear();
        self.model_refs.clear();
        self.frame.objects.clear();
        self.legacy_lighting = doc.scene_lighting_with_poses(root, &poses);
        let mut errors = Vec::new();
        let mut models = HashMap::new();
        let mut failed_models = HashSet::new();
        for node in &doc.nodes {
            let (model, visible) = poses[&node.id];
            if !visible {
                continue;
            }
            if let Some(lens) = node.camera {
                self.cameras.push((node.id, lens.at(model)));
            }
            let Some(path) = &node.mesh else {
                continue;
            };
            let mesh = models
                .entry((
                    path.as_path(),
                    node.mesh_uid.as_deref(),
                    node.character.as_deref(),
                ))
                .or_insert_with(|| -> Result<MeshId, String> {
                    // A curve drag changes motion, never the static model or its clothes.
                    let view = node
                        .character
                        .as_ref()
                        .map(|c| (c.model_scene, c.wardrobe.clone()));
                    let reference = (path.clone(), node.mesh_uid.clone(), view);
                    self.model_refs.insert(reference.clone());
                    if let Some((resolved, mesh)) = self.resolved_models.get(&reference) {
                        self.model_paths.insert(resolved.clone());
                        return Ok(*mesh);
                    }
                    let resolved = resolve_mesh(root, path, node.mesh_uid.as_deref())?;
                    self.model_paths.insert(resolved.clone());
                    let mesh = self
                        .assets
                        .load_node_mesh(&resolved, node.character.as_deref())
                        .map_err(|error| format!("{} · {error:#}", path.display()))?;
                    self.resolved_models.insert(reference, (resolved, mesh));
                    Ok(mesh)
                });
            let mesh = match mesh {
                Ok(mesh) => *mesh,
                Err(error) => {
                    if failed_models.insert(path) {
                        errors.push(error.clone());
                    }
                    continue;
                }
            };
            let mut mesh = mesh;
            if let Some(color) = doc.native.as_ref().and_then(|s| s.gradient(node.id)) {
                let key = (node.id, mesh);
                if let std::collections::hash_map::Entry::Vacant(slot) = self.gradients.entry(key)
                    && let Some(view) =
                        astrae_assets::model::GradientView::new(&mut self.assets, mesh, color)
                {
                    slot.insert(view);
                }
                if let Some(view) = self.gradients.get_mut(&key) {
                    mesh = view.update(&mut self.assets, color);
                }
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
            let custom = node.material.as_ref().and_then(|slots| {
                let mut track = |path: &str, uid: Option<&str>| {
                    self.material_paths.insert(root.join(path));
                    if uid.is_some()
                        && let Ok(resolved) =
                            astrae_assets::authoring::resolve_asset_ref(root, Path::new(path), uid)
                    {
                        self.material_paths.insert(resolved);
                    }
                };
                for (path, uid) in slots.references() {
                    track(path, uid);
                }
                match self.assets.node_material(
                    root,
                    node,
                    mesh,
                    self.authored.get(&node.id).copied(),
                ) {
                    Ok(id) => {
                        if let Some(prepared) = self.assets.prepared_materials(id) {
                            for (path, uid) in prepared.linked_maps() {
                                track(path, uid);
                            }
                        }
                        self.authored.insert(node.id, id);
                        Some(id)
                    }
                    Err(err) => {
                        errors.push(format!("Материал «{}» · {err:#}", node.name));
                        None
                    }
                }
            });
            let material = custom.unwrap_or_else(|| {
                *self
                    .materials
                    .entry(node.color.map(f32::to_bits))
                    .or_insert_with(|| {
                        self.assets.add_material(Material {
                            version: 1,
                            base_color: node.color,
                        })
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
            let render_node = RenderNode {
                id: node.id,
                reference: astrae_assets::files::is_image_reference(path),
                model,
                mesh,
            };
            self.animations
                .register(&self.assets, &render_node, self.nodes.len(), &node.name);
            self.nodes.push(render_node);
            let mut object = RenderObject::new(mesh, material, model, radius);
            object.casts_shadows = !astrae_assets::files::is_image_reference(path);
            self.frame.objects.push(object);
        }
        if let Err(error) = self.lighting.resolve_environment(root) {
            self.lighting.environment.map = None;
            errors.push(format!("Окружение: {error:#}"));
        }
        self.materials_main.prepare_with_legacy(
            &mut self.assets,
            &self.frame,
            &self.lighting,
            self.legacy_lighting.is_some(),
        );
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
        self.poses = poses;
        self.children = selection_outline::children(&doc.nodes);
        self.last_source.clone_from(&doc.native);
        #[cfg(test)]
        {
            self.last_environment = Some(doc.environment.clone());
        }
        self.revision += 1;
        self.static_revision = self.revision;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn imported_models(
        &self,
    ) -> impl Iterator<Item = astrae_assets::model::ModelId> + '_ {
        self.nodes
            .iter()
            .filter_map(|node| self.assets.scene_model(node.mesh))
    }

    pub(super) fn sample_sources(
        &self,
        node: u64,
        surface: usize,
    ) -> (
        Option<astrae_assets::model::PbrMaterialId>,
        &[astrae_assets::model::PbrMaterialId],
    ) {
        let source = self
            .node_meshes
            .get(&node)
            .and_then(|&mesh| self.assets.surface_model(mesh))
            .and_then(|id| self.assets.surface_sources(id).nth(surface));
        let active = self
            .authored
            .get(&node)
            .and_then(|&id| self.assets.prepared_materials(id))
            .map_or(&[][..], |slots| slots.surface(surface));
        (source, active)
    }

    pub(crate) fn animated_materials(&self) -> bool {
        self.materials_main.material_time().is_some()
    }

    /// Only the viewport is invalidated. A selection never rebuilds the
    /// scene or changes the saved document, camera view or animation clock.
    pub(crate) fn set_hair_highlight(
        &mut self,
        request: Option<(u64, &astrae_hair_ui::Highlight)>,
    ) {
        let selected = request.and_then(|(id, selection)| {
            let instance = self.nodes.iter().position(|n| n.id == id)?;
            let model = self.assets.scene_model(self.nodes[instance].mesh)?;
            Some((instance, model, selection))
        });
        let changed = if let Some((instance, model, h)) = selected {
            let switched = self.highlighted_instance != instance;
            self.highlighted_instance = instance;
            self.highlight
                .select(&self.assets, model, &h.joints, h.selection.through)
                || switched
        } else {
            self.highlight.clear()
        };
        if changed {
            self.highlight_revision = self.highlight_revision.wrapping_add(1);
        }
    }

    pub(crate) fn hair_layout(
        &self,
        node: &astrae_assets::authoring::Node,
    ) -> Option<astrae_assets::authoring::hair::Layout> {
        let profile = &node.character.as_ref()?.hair;
        if profile.is_empty() {
            return None;
        }
        let id = self.assets.scene_model(*self.node_meshes.get(&node.id)?)?;
        let roots = profile
            .groups
            .iter()
            .flat_map(|g| g.roots.iter().map(String::as_str));
        Some(astrae_assets::authoring::hair::Layout::measure(
            self.assets.model(id),
            roots,
        ))
    }

    pub fn material_sources(
        &self,
        node: u64,
        color: [f32; 3],
    ) -> Vec<astrae_assets::materials::Material3d> {
        let Some(&mesh) = self.node_meshes.get(&node) else {
            return vec![];
        };
        let Some(model) = self.assets.surface_model(mesh) else {
            return vec![];
        };
        let colored = self.assets.scene_model(mesh).is_none();
        self.assets
            .surface_sources(model)
            .map(|id| {
                let mut source =
                    astrae_assets::materials::Material3d::from_pbr(self.assets.pbr_material(id));
                if colored {
                    source.albedo = color;
                }
                source
            })
            .collect()
    }

    pub fn pick(&self, origin: Vec3, ray: Vec3) -> Option<u64> {
        self.hit(origin, ray, f32::INFINITY, true).map(|(id, _)| id)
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
        self.hit(origin, ray, limit, false)
            .map(|(_, distance)| distance)
    }

    fn hit(
        &self,
        origin: Vec3,
        ray: Vec3,
        mut best: f32,
        include_references: bool,
    ) -> Option<(u64, f32)> {
        let mut selected = None;
        for node in &self.nodes {
            if node.reference && !include_references {
                continue;
            }
            let inverse = node.model.inverse();
            let start = inverse.transform_point3(origin);
            let dir = inverse.transform_vector3(ray);
            if !ray_bounds(start, dir, self.node_bounds(node.id, node.mesh), best) {
                continue;
            }
            let mesh = self.assets.mesh(node.mesh);
            let vertices = self.node_vertices(node);
            for triangle in mesh.indices.chunks_exact(3) {
                let position = |index: u32| Vec3::from_array(vertices[index as usize].position);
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
                .map(|&mesh| self.node_bounds(id, mesh))
        };
        if let Some(poses) = self.poses_for(tab) {
            selection_outline::paint(
                painter,
                rect,
                camera,
                &tab.selection,
                poses,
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
                projected_bounds(
                    matrix * node.model,
                    viewport,
                    self.node_bounds(node.id, node.mesh),
                )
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

pub(crate) fn resolve_mesh(root: &Path, path: &Path, uid: Option<&str>) -> Result<PathBuf, String> {
    astrae_assets::authoring::resolve_asset_ref(root, path, uid).map_err(|error| {
        let mut name = path.to_string_lossy().replace('\\', "/");
        // A missing asset's runtime placeholder is not a useful path to the user.
        if name.starts_with(".astrae-engine/missing/")
            && let Ok(index) = astrae_assets::registry::index(root)
        {
            index.save_ref(&mut name, &mut uid.map(str::to_owned));
        }
        if error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            format!("Файл не найден · {name}")
        } else {
            format!("{name} · {error:#}")
        }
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
    fn live_transform_cancel_tab_switch_and_undo_invalidate_the_preview() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join("assets");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(
            root.join("crate.glb"),
            include_bytes!("../../../../assets/crate.glb"),
        )
        .unwrap();
        let mut editor = crate::editor::Editor::new(project.path(), "astrae".into()).unwrap();
        let tab = editor.tab();
        tab.insert("Group".into(), None, Vec3::ZERO);
        tab.insert("Crate".into(), Some("crate.glb".into()), Vec3::ZERO);
        let checkpoint = tab.document.clone();
        tab.document.nodes[1].parent = Some(tab.document.nodes[0].id);
        tab.checkpoint(checkpoint);
        let child = tab.document.nodes[1].id;
        let mut scene = PreviewScene::default();
        scene.sync_tab(tab, &root, false).unwrap();
        let initial = scene.revision;
        let tree = tab.tree_revision;

        let before_drag = tab.document.clone();
        tab.document.nodes[0].transform.translation = Vec3::X.to_array();
        tab.mark_scene_changed();
        scene.sync_tab(tab, &root, false).unwrap();
        assert!(scene.revision > initial);
        assert_eq!(scene.poses[&child].0.w_axis.x, 1.);
        assert_eq!(tab.tree_revision, tree);

        tab.cancel_edit(before_drag);
        scene.sync_tab(tab, &root, false).unwrap();
        assert_eq!(scene.poses[&child].0.w_axis.x, 0.);

        let visible = tab.document.clone();
        tab.document.nodes[0].visible = false;
        tab.checkpoint(visible);
        scene.sync_tab(tab, &root, false).unwrap();
        assert!(scene.frame.objects.is_empty());
        assert_ne!(tab.tree_revision, tree);
        tab.undo();
        scene.sync_tab(tab, &root, false).unwrap();
        assert_eq!(scene.frame.objects.len(), 1);
        tab.redo();
        scene.sync_tab(tab, &root, false).unwrap();
        assert!(scene.frame.objects.is_empty());
        tab.undo();

        editor.create();
        scene.sync_tab(editor.tab(), &root, false).unwrap();
        assert!(scene.frame.objects.is_empty());
        editor.activate(0);
        scene.sync_tab(editor.tab(), &root, false).unwrap();
        assert_eq!(scene.frame.objects.len(), 1);
    }

    #[test]
    fn browser_missing_model_is_reported_once_and_clears_after_restoring() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let model = root.join("crate.glb");
        let mut doc = Document::new("Room".into());
        for id in 1..=27 {
            doc.nodes.push(Node::new(
                id,
                format!("Crate {id}"),
                Some("crate.glb".into()),
            ));
        }
        let mut scene = PreviewScene::default();
        scene.sync(&doc, &root, false).unwrap();
        assert_eq!(scene.render_error(), Some("Файл не найден · crate.glb"));
        assert!(scene.frame.objects.is_empty());

        std::fs::write(&model, include_bytes!("../../../../assets/crate.glb")).unwrap();
        scene.invalidate_files(&root, &BTreeSet::from([model]));
        scene.sync(&doc, &root, false).unwrap();
        assert_eq!(scene.render_error(), None);
        assert_eq!(scene.frame.objects.len(), doc.nodes.len());
    }

    #[test]
    fn browser_reopened_scene_shows_the_missing_filename_instead_of_a_uid() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let model = root.join("crate.glb");
        std::fs::write(&model, include_bytes!("../../../../assets/crate.glb")).unwrap();
        let mut scanner = astrae_assets::registry::Scanner::new(&root).unwrap();
        scanner.run(None).unwrap();
        let mut doc = Document::new("Room".into());
        doc.nodes
            .push(Node::new(1, "Crate".into(), Some("crate.glb".into())));
        doc.bind_assets(&root).unwrap();
        std::fs::remove_file(&model).unwrap();
        scanner.run(None).unwrap();
        doc.bind_assets(&root).unwrap();
        assert!(
            doc.nodes[0]
                .mesh
                .as_ref()
                .unwrap()
                .starts_with(".astrae-engine/missing")
        );
        let mut scene = PreviewScene::default();
        scene.sync(&doc, &root, false).unwrap();
        assert_eq!(scene.render_error(), Some("Файл не найден · crate.glb"));
    }

    #[test]
    fn unrelated_file_changes_keep_the_viewport_revision_and_cached_meshes() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let model = root.join("crate.glb");
        std::fs::write(&model, include_bytes!("../../../../assets/crate.glb")).unwrap();
        let mut document = Document::new("Room".into());
        document
            .nodes
            .push(Node::new(1, "Crate".into(), Some("crate.glb".into())));
        let mut scene = PreviewScene::default();
        scene.sync(&document, &root, false).unwrap();
        let revision = scene.revision;
        let old_mesh = scene.node_meshes[&1];

        scene.invalidate_files(&root, &BTreeSet::from([root.join("unused.png")]));
        scene.sync(&document, &root, false).unwrap();
        assert_eq!(scene.revision, revision);
        assert_eq!(scene.node_meshes[&1], old_mesh);

        std::fs::remove_file(&model).unwrap();
        scene.invalidate_files(&root, &BTreeSet::from([model.clone()]));
        scene.sync(&document, &root, false).unwrap();
        assert!(scene.frame.objects.is_empty());
        assert_ne!(scene.revision, revision);

        std::fs::write(&model, include_bytes!("../../../../assets/crate.glb")).unwrap();
        scene.invalidate_files(&root, &BTreeSet::from([model]));
        scene.sync(&document, &root, false).unwrap();
        assert_eq!(scene.frame.objects.len(), 1);
    }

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
        let preview_model = preview.assets.scene_model(preview.nodes[0].mesh);
        let runtime_model = runtime_assets.scene_model(runtime.objects[0].mesh);
        assert_eq!(preview_model.is_some(), runtime_model.is_some());
    }
}
