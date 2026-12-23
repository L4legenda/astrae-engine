//! Decode and project native scenes. The public API is shared by the editor and player.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use bevy_scene_format::{
    self as format, Entity, EntityPatch, Instance, ResolvedScene, Resource, Scene,
};
use glam::Quat;

use super::{
    CameraLens, Document, Node, aim_camera, aim_direction, decompose_pose, path_string,
    resolve_asset_ref,
};
use crate::{
    Camera, DirectionalLight, Transform,
    lighting::{Environment, LightKind, SceneLight},
    registry,
};

mod components;
mod editing;
mod instances;
mod writeback;

pub use components::{
    BEVY_NEUTRAL_EV100, NativeEnvironment, NativeLight, entity_light, entity_visible,
    import_environment,
};
pub(super) use components::{import_camera, import_light};
pub use editing::{duplicate_branches, unpack_instance};
pub use instances::{instantiate, refresh_instances, remap_source, reset_override};
pub use writeback::save;

pub const CHARACTER: &str = "astrae.character.v1";
const CAMERA: &str = "astrae.camera.v1";
const CAMERA_LENS: &str = "astrae.camera_lens.v1";
const PLAY_CAMERA: &str = "astrae.play_camera.v1";
const LIGHT: &str = "astrae.directional_light.v1";
const MATERIAL: &str = "astrae.material.v1";
const DISPLAY: &str = "astrae.display.v1";
const SCENE_LIGHT: &str = "astrae.light.v1";
pub const ENVIRONMENT: &str = "astrae.environment.v1";

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    scene: Arc<Scene>,
    ids: Arc<HashMap<u64, String>>,
    inherited: Arc<HashMap<u64, Node>>,
    links: Arc<HashMap<u64, PathBuf>>,
    sibling_order: Arc<HashMap<Option<u64>, Vec<u64>>>,
    camera: Camera,
    light: DirectionalLight,
}

const INSPECTOR: &str = "astrae.inspector.v1";

impl Source {
    /// Optional per-entity inspector descriptions keyed by authored scene ID.
    pub fn inspector(&self, node: u64) -> Option<&serde_json::Value> {
        self.scene
            .settings
            .get(INSPECTOR)?
            .get(self.ids.get(&node)?.as_str())
    }

    pub fn setting(&self, name: &str) -> Option<&serde_json::Value> {
        self.scene.settings.get(name)
    }

    pub fn gradient(&self, node: u64) -> Option<crate::model::ColorGradient> {
        let panel = self.inspector(node)?;
        panel.get("gradient")?;
        let settings = self.setting(panel["setting"].as_str()?)?;
        serde::Deserialize::deserialize(&settings["gradient"]).ok()
    }

    pub fn set_gradient(&mut self, group: &str, value: crate::model::ColorGradient) {
        if let Some(settings) = Arc::make_mut(&mut self.scene).settings.get_mut(group)
            && settings["gradient"].is_object()
        {
            settings["gradient"] = serde_json::json!(value);
        }
    }

    pub fn set_number(&mut self, group: &str, field: &str, value: f32) {
        if value.is_finite() && self.setting(group).is_some_and(|v| v[field].is_number()) {
            Arc::make_mut(&mut self.scene)
                .settings
                .get_mut(group)
                .unwrap()[field] = serde_json::json!(value);
        }
    }

    /// Ignore metadata rewritten by saving, but track settings exposed for editing.
    pub fn same_inspector_settings(&self, other: &Self) -> bool {
        self.same_revision(other)
            || self
                .setting(INSPECTOR)
                .and_then(|v| v.as_object())
                .is_none_or(|panels| {
                    panels
                        .values()
                        .filter_map(|p| p["setting"].as_str())
                        .all(|name| self.setting(name) == other.setting(name))
                })
    }
}

pub fn is_source(path: &Path) -> bool {
    super::SceneFormat::of_path(path) == super::SceneFormat::Source
}

pub fn is_packed(path: &Path) -> bool {
    super::SceneFormat::of_path(path) == super::SceneFormat::Packed
}

pub fn asset_root(path: &Path) -> Result<&Path> {
    path.ancestors()
        .skip(1)
        .find(|folder| {
            folder
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("assets"))
        })
        .or_else(|| {
            path.parent().map(|parent| {
                if parent.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    parent
                }
            })
        })
        .context("scene has no asset directory")
}

pub fn read_source(path: &Path) -> Result<Scene> {
    let bytes = format::read_limited(path, format::MAX_SOURCE_BYTES)?;
    Scene::from_slice(&bytes).with_context(|| format!("reading {}", path.display()))
}

/// Keep authored IDs and game-specific components while resolving model
/// moves and nested scene instances exactly as in an editor preview.
/// Takes a validated document, including unsaved editor state.
pub fn resolve_runtime_scene(mut scene: Scene, root: &Path) -> Result<Scene> {
    let index = registry::index(root)?;
    bind_scene_refs(&mut scene, &index);
    if scene
        .entities
        .iter()
        .any(|entity| entity.instance.is_some())
    {
        let resolved = resolve(&scene, root)?;
        scene.entities = resolved.entities;
        scene.resources = resolved.resources;
        scene.settings = resolved.settings;
    }
    strip_editor_planes(&mut scene.entities, &mut scene.resources);
    Ok(scene)
}

// Preserve transform parents and authored IDs (including children placed under
// a reference). The runtime has no dependency on the hidden reference folder.
fn strip_editor_planes(entities: &mut [Entity], resources: &mut BTreeMap<String, Resource>) {
    let mut skipped = HashSet::new();
    resources.retain(|id, resource| {
        let skip = resource.kind == "model"
            && resource
                .path
                .as_deref()
                .is_some_and(|path| crate::files::is_image_reference(Path::new(path)));
        if skip {
            skipped.insert(id.clone());
        }
        !skip
    });
    if !skipped.is_empty() {
        for entity in entities {
            if entity.model.as_ref().is_some_and(|id| skipped.contains(id)) {
                entity.model = None;
            }
        }
    }
}

pub fn external_references(path: &Path) -> Result<Vec<(String, Option<String>)>> {
    let (resources, settings, mut entities) = if is_packed(path) {
        let bytes = format::read_limited(path, 512 << 20)?;
        let bytes = format::decompress(&bytes)?;
        let resolved = format::PackedScene::open(&bytes, None)?.unpack()?;
        (resolved.resources, resolved.settings, resolved.entities)
    } else {
        let bytes = format::read_limited(path, format::MAX_SOURCE_BYTES)?;
        match Scene::from_slice(&bytes) {
            Ok(scene) => (scene.resources, scene.settings, scene.entities),
            Err(error) => {
                let Some(legacy) = legacy_json_from_slice(&bytes).ok().flatten() else {
                    return Err(error.into());
                };
                return Ok(legacy["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|model| model["asset"].as_str().map(|path| (path.to_owned(), None)))
                    .collect());
            }
        }
    };
    let mut result: Vec<_> = resources
        .into_values()
        .filter_map(|resource| Some((resource.path?, resource.uid)))
        .collect();
    visit_material_refs(&mut entities, |path, uid| {
        result.push((path.clone(), uid.clone()));
    });
    let environment = if let Some(environment) = settings.get(ENVIRONMENT) {
        Some(serde_json::from_value::<Environment>(environment.clone())?)
    } else {
        settings.get("environment").and_then(import_environment)
    };
    if let Some(env) = environment
        && let Some(map) = env.map
    {
        result.push((path_string(&map), env.map_uid));
    }
    Ok(result)
}

pub fn legacy_json(path: &Path) -> Result<Option<serde_json::Value>> {
    let bytes = format::read_limited(path, format::MAX_SOURCE_BYTES)?;
    legacy_json_from_slice(&bytes)
}

pub fn legacy_json_from_slice(bytes: &[u8]) -> Result<Option<serde_json::Value>> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))?;
    Ok(
        (value.get("format").is_none() && value["scene"].is_object() && value["models"].is_array())
            .then_some(value),
    )
}

/// Resolve native projects with the same UID and linked-scene semantics used for cooking.
pub fn resolved_level(path: &Path, root: &Path) -> Result<ResolvedScene> {
    let mut scene = if is_packed(path) {
        let bytes = format::read_limited(path, 512 << 20)?;
        format::PackedScene::open(&format::decompress(&bytes)?, None)?.unpack()?
    } else {
        let mut source = read_source(path)?;
        let index = registry::index(root)?;
        bind_scene_refs(&mut source, &index);
        resolve(&source, root)?
    };
    strip_editor_planes(&mut scene.entities, &mut scene.resources);
    Ok(scene)
}

pub fn cook(path: &Path, root: &Path) -> Result<Vec<u8>> {
    Ok(format::compress(&format::cook(&resolved_level(
        path, root,
    )?)?)?)
}

pub fn cook_to(path: &Path, output: &Path) -> Result<()> {
    anyhow::ensure!(
        is_source(path) && is_packed(output),
        "expected a .scene source and .sceneb output"
    );
    let revision = format::Revision::read(output)?;
    format::atomic_write(output, &cook(path, asset_root(path)?)?, revision)?;
    Ok(())
}

pub fn open(path: &Path, root: &Path) -> Result<Document> {
    if is_packed(path) {
        let bytes = format::read_limited(path, 512 << 20)?;
        let bytes = format::decompress(&bytes)?;
        let mut scene = format::PackedScene::open(&bytes, None)?.unpack()?;
        sort_entities(&mut scene);
        return project_level(&scene, root);
    }
    let mut source = read_source(path)?;
    let index = registry::index(root)?;
    bind_scene_refs(&mut source, &index);
    project_source(source, root, None)
}

fn project_source(source: Scene, root: &Path, old: Option<&Source>) -> Result<Document> {
    let mut resolved = resolve(&source, root)?;
    sort_entities(&mut resolved);
    let previous: HashMap<_, _> = old
        .into_iter()
        .flat_map(|source| source.ids.iter().map(|(id, key)| (key.as_str(), *id)))
        .collect();
    let mut next = previous.values().copied().max().unwrap_or(0) + 1;
    let mut ids = HashMap::new();
    let handles: Vec<_> = resolved
        .entities
        .iter()
        .map(|entity| {
            let id = previous
                .get(entity.id.as_str())
                .copied()
                .unwrap_or_else(|| {
                    let id = next;
                    next += 1;
                    id
                });
            ids.insert(id, entity.id.clone());
            id
        })
        .collect();
    let mut document = project_level(&resolved, root)?;
    document.play_camera = document.play_camera.map(|id| handles[id as usize - 1]);
    for node in &mut document.nodes {
        node.id = handles[node.id as usize - 1];
        node.parent = node.parent.map(|id| handles[id as usize - 1]);
    }
    document.native = Some(source_snapshot(source, ids, &document));
    Ok(document)
}

pub(super) fn project_imported(source: Scene, root: &Path) -> Result<Document> {
    project_source(source, root, None)
}

fn instance_links(scene: &Scene, ids: &HashMap<u64, String>) -> HashMap<u64, PathBuf> {
    let resources: HashMap<_, _> = scene
        .entities
        .iter()
        .filter_map(|entity| {
            let instance = entity.instance.as_ref()?;
            let path = scene.resources.get(&instance.resource)?.path.as_deref()?;
            Some((entity.id.as_str(), path))
        })
        .collect();
    ids.iter()
        .filter_map(|(&id, key)| Some((id, PathBuf::from(resources.get(key.as_str())?))))
        .collect()
}

fn source_snapshot(scene: Scene, ids: HashMap<u64, String>, document: &Document) -> Source {
    let links = instance_links(&scene, &ids);
    let inherited: HashMap<_, _> = document
        .nodes
        .iter()
        .filter(|node| ids[&node.id].contains('/'))
        .map(|node| (node.id, node.clone()))
        .collect();
    let mut sibling_order = HashMap::<_, Vec<_>>::new();
    if !inherited.is_empty() {
        for node in &document.nodes {
            sibling_order.entry(node.parent).or_default().push(node.id);
        }
    }
    Source {
        scene: Arc::new(scene),
        ids: Arc::new(ids),
        inherited: Arc::new(inherited),
        links: Arc::new(links),
        sibling_order: Arc::new(sibling_order),
        camera: document.camera,
        light: document.light,
    }
}

// Source components and per-instance overrides have the same texture schema.
// Rewrite just the references. Do not expand default fields or alter unrelated
// game components during an asset rename.
fn visit_material_refs(
    entities: &mut [Entity],
    mut visit: impl FnMut(&mut String, &mut Option<String>),
) {
    fn walk(
        value: &mut serde_json::Value,
        visit: &mut impl FnMut(&mut String, &mut Option<String>),
    ) {
        match value {
            serde_json::Value::Object(obj) => {
                if let Some(file) = obj
                    .get_mut("file")
                    .and_then(serde_json::Value::as_object_mut)
                    && let Some(path) = file.get("path").and_then(serde_json::Value::as_str)
                {
                    let mut path = path.to_owned();
                    let mut uid = file
                        .get("uid")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                    visit(&mut path, &mut uid);
                    file.insert("path".into(), path.into());
                    if let Some(uid) = uid {
                        file.insert("uid".into(), uid.into());
                    } else {
                        file.remove("uid");
                    }
                }
                // A project file and a local draft can both contain references.
                for (name, child) in obj.iter_mut() {
                    if name != "file" {
                        walk(child, visit);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for child in items {
                    walk(child, visit);
                }
            }
            _ => {}
        }
    }
    for entity in entities {
        if let Some(value) = entity.components.get_mut(MATERIAL) {
            walk(value, &mut visit);
        }
        if let Some(instance) = &mut entity.instance {
            for patch in instance.overrides.values_mut() {
                if let Some(value) = patch.components.get_mut(MATERIAL) {
                    walk(value, &mut visit);
                }
            }
        }
    }
}

fn bind_scene_refs(scene: &mut Scene, index: &registry::Index) {
    visit_material_refs(&mut scene.entities, |path, uid| index.read_ref(path, uid));
    for resource in scene.resources.values_mut() {
        if let Some(path) = &mut resource.path {
            let original = path.clone();
            let mut uid = resource.uid.take();
            let mut resolved = original.clone();
            index.read_ref(&mut resolved, &mut uid);
            *path = resolved;
            resource.uid = uid;
        }
    }
}

fn resolve(source: &Scene, root: &Path) -> Result<ResolvedScene> {
    let index = registry::index(root)?;
    Ok(format::resolve(source, &mut |resource: &Resource| {
        let result = (|| -> Result<Scene> {
            let relative = resource
                .path
                .as_deref()
                .context("nested scene requires a path")?;
            let path = resolve_asset_ref(root, Path::new(relative), resource.uid.as_deref())?;
            let mut scene = read_source(&path)?;
            bind_scene_refs(&mut scene, &index);
            Ok(scene)
        })();
        result.map_err(|error| format::Error(format!("{error:#}")))
    })?)
}
fn sort_entities(scene: &mut ResolvedScene) {
    scene
        .entities
        .sort_by(|left, right| (left.order, &left.id).cmp(&(right.order, &right.id)));
}

/// Project native and imported components into the same view used by the editor.
/// Nodes correspond to resolved entities in the original order. Game loaders can
/// retain custom components without interpreting transform or display overrides.
pub fn project_level(scene: &ResolvedScene, root: &Path) -> Result<Document> {
    let ids: HashMap<_, _> = scene
        .entities
        .iter()
        .enumerate()
        .map(|(index, entity)| (entity.id.as_str(), index as u64 + 1))
        .collect();
    let mut document = Document::new(scene.name.clone());
    for (index, entity) in scene.entities.iter().enumerate() {
        let resource = entity
            .model
            .as_ref()
            .and_then(|key| scene.resources.get(key));
        let mesh = resource
            .and_then(|resource| resource.path.as_deref())
            .map(PathBuf::from);
        let mesh_uid = resource.and_then(|resource| resource.uid.clone());
        let mut node = Node::new(
            index as u64 + 1,
            entity.name.clone().unwrap_or_else(|| {
                entity
                    .id
                    .rsplit('/')
                    .next()
                    .unwrap_or(&entity.id)
                    .to_owned()
            }),
            mesh,
        );
        node.mesh_uid = mesh_uid;
        node.parent = entity
            .parent
            .as_deref()
            .and_then(|parent| ids.get(parent).copied());
        (node.transform, node.axis_scale) = project_transform(entity.transform);
        if let Some(display) = entity.components.get(DISPLAY)
            && let Ok(color) = serde_json::from_value(display["color"].clone())
        {
            node.color = color;
        }
        if let Some(value) = entity.components.get(MATERIAL) {
            node.material = serde_json::from_value(value.clone())
                .with_context(|| format!("material on {}", entity.id))?;
        }
        if let Some(value) = entity.components.get(CHARACTER) {
            node.character = serde_json::from_value(value.clone())
                .with_context(|| format!("character on {}", entity.id))?;
        }
        node.light = entity_light(entity)?;
        node.visible = entity_visible(entity);
        node.camera = if let Some(lens) = entity.components.get(CAMERA_LENS) {
            serde_json::from_value(lens.clone())?
        } else {
            entity.components.get("camera").and_then(import_camera)
        };
        document.nodes.push(node);
    }
    let poses = document.world_poses()?;
    if let Some((index, lens)) = scene
        .entities
        .iter()
        .enumerate()
        .find_map(|(index, entity)| {
            let camera = entity.components.get("camera")?;
            let projection = camera["projection"].as_str().unwrap_or("perspective");
            (projection == "perspective").then_some((index, camera["lens"].as_f64()))
        })
    {
        let pose = poses[&(index as u64 + 1)].0;
        aim_camera(&mut document.camera, pose);
        if let Some(lens) = lens {
            document.camera.fov_degrees = (lens as f32).clamp(2., 178.);
        }
    }
    if let Some((index, light)) = scene
        .entities
        .iter()
        .enumerate()
        .find_map(|(index, entity)| {
            let light = entity.components.get("light")?;
            (light["kind"] == "directional").then_some((index, light))
        })
    {
        let pose = poses[&(index as u64 + 1)].0;
        document.light.direction = aim_direction(pose).into();
        if let Ok(color) = serde_json::from_value::<[f32; 3]>(light["color"].clone()) {
            document.light.color = color.map(|value| value.clamp(0., 1.));
        }
    }
    if let Some(camera) = scene.settings.get(CAMERA) {
        document.camera = serde_json::from_value::<Camera>(camera.clone())?;
    }
    document.play_camera = if let Some(value) = scene.settings.get(PLAY_CAMERA) {
        value
            .as_str()
            .and_then(|id| ids.get(id).copied())
            .filter(|&id| document.nodes[id as usize - 1].camera.is_some())
    } else if !scene.settings.contains_key(CAMERA) {
        document
            .nodes
            .iter()
            .find(|node| node.camera.is_some())
            .map(|node| node.id)
    } else {
        None
    };
    if let Some(light) = scene.settings.get(LIGHT) {
        document.light = serde_json::from_value::<DirectionalLight>(light.clone())?;
    }
    if let Some(environment) = scene.settings.get(ENVIRONMENT) {
        document.environment = serde_json::from_value(environment.clone())?;
    } else if let Some(mut environment) = scene
        .settings
        .get("environment")
        .and_then(import_environment)
    {
        if environment
            .map
            .as_ref()
            .is_some_and(|path| resolve_asset_ref(root, path, None).is_err())
        {
            environment.map = None;
        }
        document.environment = environment;
    }
    document.validate()?;
    Ok(document)
}

fn project_transform(source: format::Transform) -> (Transform, Option<[f32; 3]>) {
    let [sx, sy, sz] = source.scale;
    let uniform = sx > 0. && sx == sy && sx == sz;
    decompose_pose(
        source.translation.into(),
        Quat::from_array(source.rotation),
        source.scale.into(),
        uniform,
    )
}
