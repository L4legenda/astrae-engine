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

mod editing;
pub use editing::{duplicate_branches, unpack_instance};

const CAMERA: &str = "astrae.camera.v1";
const CAMERA_LENS: &str = "astrae.camera_lens.v1";
const PLAY_CAMERA: &str = "astrae.play_camera.v1";
const LIGHT: &str = "astrae.directional_light.v1";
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
    let (resources, settings) = if is_packed(path) {
        let bytes = format::read_limited(path, 512 << 20)?;
        let bytes = format::decompress(&bytes)?;
        let resolved = format::PackedScene::open(&bytes, None)?.unpack()?;
        (resolved.resources, resolved.settings)
    } else {
        let bytes = format::read_limited(path, format::MAX_SOURCE_BYTES)?;
        match Scene::from_slice(&bytes) {
            Ok(scene) => (scene.resources, scene.settings),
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

fn bind_scene_refs(scene: &mut Scene, index: &registry::Index) {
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

pub(super) fn import_camera(value: &serde_json::Value) -> Option<CameraLens> {
    if !value.is_object() || value["projection"].as_str().unwrap_or("perspective") != "perspective"
    {
        return None;
    }
    Some(CameraLens {
        fov_degrees: (value["lens"].as_f64().unwrap_or(55.) as f32).clamp(2., 178.),
        near: 0.1,
        far: 500.,
    })
}

pub fn entity_visible(entity: &Entity) -> bool {
    if let Some(display) = entity.components.get(DISPLAY) {
        return display["visible"].as_bool().unwrap_or(true);
    }
    entity.components.contains_key(SCENE_LIGHT)
        || !entity
            .components
            .get("light")
            .is_some_and(|light| light["enabled"] == false)
}

/// A null light is a deliberate deletion of the original imported component.
pub fn entity_light(entity: &Entity) -> Result<Option<SceneLight>> {
    if let Some(light) = entity.components.get(SCENE_LIGHT) {
        let light: Option<SceneLight> = serde_json::from_value(light.clone())?;
        if let Some(value) = light {
            value.validate()?;
        }
        Ok(light)
    } else {
        Ok(entity.components.get("light").and_then(import_light))
    }
}

pub(super) fn import_light(value: &serde_json::Value) -> Option<SceneLight> {
    if !value.is_object() {
        return None;
    }
    let kind = match value["kind"].as_str().unwrap_or("point") {
        "point" => LightKind::Point,
        "directional" => LightKind::Directional,
        "spot" => LightKind::Spot,
        "rect" => LightKind::Rect,
        _ => return None,
    };
    let mut light = SceneLight::new(kind);
    if let Ok(color) = serde_json::from_value::<[f32; 3]>(value["color"].clone()) {
        light.color = color.map(|value| srgb_to_linear(value.clamp(0., 1.)));
    }
    if let Some(intensity) = value["intensity"].as_f64() {
        // Match native_lights_with_poses and the game. The PBR path
        // consumes scaled scene intensities, not raw lumens or candelas.
        light.intensity = crate::lighting::imported_intensity(intensity as f32);
    }
    if let Some(range) = value["range"].as_f64() {
        light.range = (range as f32).clamp(0.01, 10_000.);
    }
    if let Some(angle) = value["outer_angle"].as_f64() {
        light.outer_angle_degrees = (angle as f32).clamp(0.1, 89.);
    }
    if let Some(angle) = value["inner_angle"].as_f64() {
        light.inner_angle_degrees = (angle as f32).clamp(0., light.outer_angle_degrees);
    } else {
        light.inner_angle_degrees = light.inner_angle_degrees.min(light.outer_angle_degrees);
    }
    if let Some(width) = value["width"].as_f64() {
        light.width = (width as f32).clamp(0.01, 1000.);
    }
    if let Some(height) = value["height"].as_f64() {
        light.height = (height as f32).clamp(0.01, 1000.);
    }
    light.shadows = value["shadows"].as_bool().unwrap_or(false);
    Some(light)
}

/// The exposure reference for scenes imported in Astrae's PBR light units.
pub const BEVY_NEUTRAL_EV100: f32 = crate::lighting::BEVY_NEUTRAL_EV100;

pub(super) fn import_environment(value: &serde_json::Value) -> Option<Environment> {
    let settings = value.as_object()?;
    if ![
        "ambient_color",
        "ambient_brightness",
        "exposure_ev100",
        "hdri",
        "hdri_asset",
    ]
    .iter()
    .any(|key| settings.contains_key(*key))
    {
        return None;
    }
    let mut environment = Environment::default();
    if let Ok(rgb) = serde_json::from_value::<[f32; 3]>(value["ambient_color"].clone()) {
        environment.ambient_color = rgb.map(|channel| srgb_to_linear(channel.clamp(0., 1.)));
    }
    if let Some(brightness) = value["ambient_brightness"].as_f64() {
        environment.ambient = (brightness as f32 * 0.004).clamp(0., 8.);
    }
    if let Some(exposure) = value["exposure_ev100"].as_f64() {
        environment.exposure = crate::lighting::imported_exposure(exposure as f32);
    }
    environment.map = value["hdri_asset"]["asset"]
        .as_str()
        .filter(|path| format::asset_path(path))
        .map(PathBuf::from)
        .or_else(|| {
            let name = match value["hdri"].as_str()? {
                "small_studio" => "studio_small_09",
                "photo_studio" => "brown_photostudio_02",
                "soft_studio" => "christmas_photo_studio_07",
                "warehouse" => "empty_warehouse_01",
                "interior" => "lebombo",
                "cloudy" => "kloofendal_48d_partly_cloudy_puresky",
                "venice_sunset" => "venice_sunset",
                "industrial_sunset" => "industrial_sunset_02_puresky",
                "forest" => "phalzer_forest_01",
                "night" => "moonless_golf",
                _ => return None,
            };
            Some(PathBuf::from(format!("hdri/editor/{name}.specular.ktx2")))
        });
    environment.intensity =
        (value["hdri_brightness"].as_f64().unwrap_or(1000.) as f32 / 1000.).clamp(0., 32.);
    environment.rotation_degrees = value["hdri_rotation"]
        .as_f64()
        .unwrap_or(0.)
        .clamp(-360., 360.) as f32;
    environment.background = value["hdri_background"].as_bool().unwrap_or(true);
    Some(environment)
}

pub fn remap_source(source: &mut Scene, remap: impl Fn(&Path) -> PathBuf) -> bool {
    let mut changed = false;
    for resource in source.resources.values_mut() {
        if let Some(path) = &mut resource.path {
            let replacement = path_string(&remap(Path::new(path)));
            changed |= replacement != *path;
            *path = replacement;
        }
    }
    if let Some(path) = source
        .settings
        .get_mut(ENVIRONMENT)
        .and_then(|value| value.get_mut("map"))
        && let Some(previous) = path.as_str()
    {
        let replacement = path_string(&remap(Path::new(previous)));
        changed |= replacement != previous;
        *path = replacement.into();
    }
    if let Some(path) = source
        .settings
        .get_mut("environment")
        .and_then(|value| value.get_mut("hdri_asset"))
        .and_then(|value| value.get_mut("asset"))
        && let Some(previous) = path.as_str()
    {
        let replacement = path_string(&remap(Path::new(previous)));
        changed |= replacement != previous;
        *path = replacement.into();
    }
    changed
}

/// A light authored in a native scene file, resolved to current world space.
#[derive(Clone, Debug)]
pub struct NativeLight {
    pub kind: String,
    pub position: [f32; 3],
    pub direction: [f32; 3],
    /// Linear RGB.
    pub color: [f32; 3],
    /// Already scaled into the renderer's arbitrary-linear units.
    pub intensity: f32,
    pub range: f32,
    pub shadows: bool,
}

/// Environment settings authored in a native scene file.
#[derive(Clone, Debug)]
pub struct NativeEnvironment {
    pub ambient_color: [f32; 3],
    pub ambient_brightness: f32,
    pub exposure_ev100: f32,
}

impl Document {
    /// Lights from the underlying native scene, using the current editable
    /// node transforms. Legacy documents without native metadata return an
    /// empty list (the caller can fall back to `document.light`).
    pub fn native_lights(&self) -> Vec<NativeLight> {
        if self.native.is_none() {
            return Vec::new();
        }
        let Ok(poses) = self.world_poses() else {
            return Vec::new();
        };
        self.native_lights_with_poses(&poses)
    }

    pub(super) fn native_lights_with_poses(
        &self,
        poses: &HashMap<u64, (glam::Mat4, bool)>,
    ) -> Vec<NativeLight> {
        let Some(source) = &self.native else {
            return Vec::new();
        };
        let authored: HashMap<_, _> = source
            .scene
            .entities
            .iter()
            .filter_map(|entity| Some((entity.id.as_str(), entity.components.get("light")?)))
            .collect();
        let mut lights = Vec::new();
        for (numeric, entity_id) in source.ids.iter() {
            let Some(light) = authored.get(entity_id.as_str()) else {
                continue;
            };
            let Some((pose, visible)) = poses.get(numeric) else {
                continue;
            };
            if !visible {
                continue;
            }
            let kind = light["kind"].as_str().unwrap_or("point").to_owned();
            let color: [f32; 3] =
                serde_json::from_value(light["color"].clone()).unwrap_or([1.0; 3]);
            let intensity = crate::lighting::imported_intensity(
                light["intensity"].as_f64().unwrap_or(0.0) as f32,
            );
            let range = light["range"].as_f64().unwrap_or(0.0) as f32;
            let shadows = light["shadows"].as_bool().unwrap_or(false);
            lights.push(NativeLight {
                kind,
                position: pose.w_axis.truncate().to_array(),
                direction: aim_direction(*pose).to_array(),
                color: color.map(srgb_to_linear),
                intensity,
                range,
                shadows,
            });
        }
        lights
    }

    pub fn native_environment(&self) -> Option<NativeEnvironment> {
        let source = self.native.as_ref()?;
        let environment = source.scene.settings.get("environment")?;
        let ambient_color =
            serde_json::from_value(environment["ambient_color"].clone()).unwrap_or([1.0, 1.0, 1.0]);
        let ambient_brightness = environment["ambient_brightness"].as_f64().unwrap_or(58.0) as f32;
        let exposure_ev100 = environment["exposure_ev100"].as_f64().unwrap_or(5.65) as f32;
        Some(NativeEnvironment {
            ambient_color,
            ambient_brightness,
            exposure_ev100,
        })
    }
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

impl Source {
    pub fn same_revision(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.scene, &other.scene) && Arc::ptr_eq(&self.ids, &other.ids)
    }

    pub(super) fn bind_assets(&mut self, index: &registry::Index, saving: bool) {
        let scene = Arc::make_mut(&mut self.scene);
        bind_scene_refs(scene, index);
        if saving {
            for resource in scene.resources.values_mut() {
                if let Some(path) = &mut resource.path {
                    index.save_ref(path, &mut resource.uid);
                }
            }
        }
        self.links = Arc::new(instance_links(&self.scene, &self.ids));
    }

    pub fn has_instances(&self) -> bool {
        !self.links.is_empty()
    }

    pub fn same_instance_overrides(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.scene, &other.scene) {
            return true;
        }
        if self.links != other.links {
            return false;
        }
        fn instances(scene: &Scene) -> HashMap<&str, &Instance> {
            scene
                .entities
                .iter()
                .filter_map(|entity| {
                    entity
                        .instance
                        .as_ref()
                        .map(|instance| (entity.id.as_str(), instance))
                })
                .collect()
        }
        instances(&self.scene) == instances(&other.scene)
    }

    pub fn instance_path(&self, id: u64) -> Option<&Path> {
        self.links.get(&id).map(PathBuf::as_path)
    }

    pub fn validate_instances(&self, root: &Path) -> Result<()> {
        if self
            .scene
            .entities
            .iter()
            .any(|entity| entity.instance.is_some())
        {
            resolve(&self.scene, root)?;
        }
        Ok(())
    }

    pub fn has_reference(&self, mut matches: impl FnMut(&str, Option<&str>) -> bool) -> bool {
        self.scene.resources.values().any(|resource| {
            resource
                .path
                .as_deref()
                .is_some_and(|path| matches(path, resource.uid.as_deref()))
        })
    }

    pub fn remap(&mut self, remap: impl Fn(&Path) -> PathBuf) -> bool {
        let mut changed = remap_source(Arc::make_mut(&mut self.scene), &remap);
        for path in Arc::make_mut(&mut self.links).values_mut().chain(
            Arc::make_mut(&mut self.inherited)
                .values_mut()
                .filter_map(|node| node.mesh.as_mut()),
        ) {
            let replacement = remap(path);
            changed |= replacement != *path;
            *path = replacement;
        }
        changed
    }

    pub fn is_inherited(&self, id: u64) -> bool {
        self.inherited.contains_key(&id)
    }

    pub fn has_override(&self, id: u64) -> bool {
        let Some((mount, path)) = self.ids.get(&id).and_then(|id| id.split_once('/')) else {
            return false;
        };
        self.scene.entities.iter().any(|entity| {
            entity.id == mount
                && entity
                    .instance
                    .as_ref()
                    .is_some_and(|instance| instance.overrides.contains_key(path))
        })
    }
}

pub fn instantiate(
    document: &Document,
    root: &Path,
    file: &Path,
    position: glam::Vec3,
) -> Result<(Document, u64)> {
    anyhow::ensure!(is_source(file), "Выберите исходный файл .scene");
    let child = read_source(&resolve_asset_ref(root, file, None)?)?;
    let (_, mut source) = save(document, false)?;
    let scene = Arc::make_mut(&mut source.scene);
    let mut path = path_string(file);
    let mut uid = None;
    registry::index(root)?.bind(&mut path, &mut uid);
    let resource = scene
        .resources
        .iter()
        .find(|(_, resource)| resource.kind == "scene" && resource.path.as_deref() == Some(&path))
        .map(|(key, _)| key.clone())
        .unwrap_or_else(|| {
            let mut key = format!("scene_{}", scene.resources.len());
            while scene.resources.contains_key(&key) {
                key.push('_');
            }
            let mut resource = Resource::external("scene", path);
            resource.uid = uid;
            scene.resources.insert(key.clone(), resource);
            key
        });
    let mut key = format!("instance_{}", scene.entities.len());
    while scene.entities.iter().any(|entity| entity.id == key) {
        key.push('_');
    }
    let mut entity = Entity::new(&key);
    entity.name = Some(child.name);
    entity.transform.translation = position.into();
    entity.order = scene
        .entities
        .iter()
        .map(|entity| entity.order)
        .max()
        .unwrap_or(-1)
        .saturating_add(1);
    entity.instance = Some(Instance {
        resource,
        overrides: Default::default(),
    });
    scene.entities.push(entity);
    let scene = scene.clone();
    let next = project_source(scene, root, Some(&source))?;
    let id = next
        .native
        .as_ref()
        .unwrap()
        .ids
        .iter()
        .find_map(|(id, authored)| (authored == &key).then_some(*id))
        .context("Экземпляр сцены не найден")?;
    Ok((next, id))
}

pub fn reset_override(document: &Document, root: &Path, id: u64) -> Result<Document> {
    let (_, mut source) = save(document, false)?;
    let key = source
        .ids
        .get(&id)
        .context("Узел не принадлежит вложенной сцене")?;
    let (mount, path) = key
        .split_once('/')
        .map_or((key.as_str(), None), |(mount, path)| (mount, Some(path)));
    let descendants = path.map(|_| {
        editing::owned_branches(document, &source, &HashSet::from([id]))
            .into_iter()
            .map(str::to_owned)
            .collect::<HashSet<_>>()
    });
    let scene = Arc::make_mut(&mut source.scene);
    let instance = scene
        .entities
        .iter_mut()
        .find(|entity| entity.id == mount)
        .and_then(|entity| entity.instance.as_mut())
        .context("Узел не принадлежит вложенной сцене")?;
    if let Some((path, descendants)) = path.zip(descendants) {
        let prefix = format!("{path}/");
        instance.overrides.retain(|target, _| {
            target != path
                && !target.starts_with(&prefix)
                && !descendants.contains(format!("{mount}/{target}").as_str())
        });
    } else {
        instance.overrides.clear();
    }
    let scene = scene.clone();
    project_source(scene, root, Some(&source))
}

pub fn refresh_instances(document: &Document, root: &Path) -> Result<Option<Document>> {
    if document
        .native
        .as_ref()
        .is_none_or(|source| source.links.is_empty())
    {
        return Ok(None);
    }
    let (_, source) = save(document, false)?;
    let mut scene = (*source.scene).clone();
    let index = registry::index(root)?;
    bind_scene_refs(&mut scene, &index);
    project_source(scene, root, Some(&source)).map(Some)
}

fn authored_transform(node: &Node) -> format::Transform {
    let [x, y, z] = node.transform.rotation_degrees.map(f32::to_radians);
    format::Transform {
        translation: node.transform.translation,
        rotation: Quat::from_euler(glam::EulerRot::XYZ, x, y, z).into(),
        scale: node
            .axis_scale
            .unwrap_or([1.; 3])
            .map(|axis| axis * node.transform.scale),
    }
}

fn sync_settings(document: &Document, scene: &mut Scene) -> Result<()> {
    if document
        .native
        .as_ref()
        .is_none_or(|source| source.camera != document.camera)
    {
        scene
            .settings
            .insert(CAMERA.into(), serde_json::to_value(document.camera)?);
    }
    if scene.settings.contains_key(ENVIRONMENT) || document.environment != Environment::default() {
        scene.settings.insert(
            ENVIRONMENT.into(),
            serde_json::to_value(&document.environment)?,
        );
    }
    if document
        .native
        .as_ref()
        .is_none_or(|source| source.light != document.light)
    {
        scene
            .settings
            .insert(LIGHT.into(), serde_json::to_value(document.light)?);
    }
    Ok(())
}

fn merge_node(
    scene: &mut Scene,
    mut entity: Entity,
    node: &Node,
    ids: &HashMap<u64, String>,
) -> Result<Entity> {
    if entity.name.is_some() || node.name != entity.id {
        entity.name = Some(node.name.clone());
    }
    entity.parent = node.parent.map(|id| ids[&id].clone());
    if project_transform(entity.transform) != (node.transform, node.axis_scale) {
        entity.transform = authored_transform(node);
    }
    if let Some(mesh) = &node.mesh {
        let path = path_string(mesh);
        let current = entity
            .model
            .as_ref()
            .and_then(|key| scene.resources.get(key))
            .and_then(|resource| resource.path.as_deref());
        if current != Some(path.as_str()) {
            let key = scene
                .resources
                .iter()
                .find(|(_, resource)| {
                    resource.kind == "model"
                        && resource.selector.is_none()
                        && resource.path.as_ref() == Some(&path)
                })
                .map(|(key, _)| key.clone())
                .unwrap_or_else(|| {
                    let mut key = format!("model_{}", node.id);
                    while scene.resources.contains_key(&key) {
                        key.push('_');
                    }
                    scene
                        .resources
                        .insert(key.clone(), Resource::external("model", &path));
                    key
                });
            entity.model = Some(key);
        }
        if let Some(resource) = entity
            .model
            .as_ref()
            .and_then(|key| scene.resources.get_mut(key))
        {
            resource.path = Some(path);
            if node.mesh_uid.is_some() {
                resource.uid = node.mesh_uid.clone();
            }
        }
    }
    if entity.components.contains_key(DISPLAY) || !node.visible || node.color != Node::DEFAULT_COLOR
    {
        let mut display = entity
            .components
            .remove(DISPLAY)
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        display.insert("color".into(), serde_json::to_value(node.color)?);
        display.insert("visible".into(), node.visible.into());
        entity.components.insert(DISPLAY.into(), display.into());
    }
    let imported = entity.components.get("light").and_then(import_light);
    if entity.components.contains_key(SCENE_LIGHT) || node.light != imported {
        entity
            .components
            .insert(SCENE_LIGHT.into(), serde_json::to_value(node.light)?);
    }
    let imported_camera = entity.components.get("camera").and_then(import_camera);
    if entity.components.contains_key(CAMERA_LENS) || node.camera != imported_camera {
        entity
            .components
            .insert(CAMERA_LENS.into(), serde_json::to_value(node.camera)?);
    }
    Ok(entity)
}

// Native scenes load by (order, ID). Keep existing metadata for branches whose
// sibling order already matches the editor, and assign ranks only where needed.
fn preserve_sibling_order(entities: &mut [Entity]) {
    let mut siblings = HashMap::<_, Vec<usize>>::new();
    for (index, entity) in entities.iter().enumerate() {
        siblings
            .entry(entity.parent.clone())
            .or_default()
            .push(index);
    }
    for indices in siblings.values() {
        if indices.windows(2).all(|pair| {
            let [a, b] = [&entities[pair[0]], &entities[pair[1]]];
            (a.order, &a.id) <= (b.order, &b.id)
        }) {
            continue;
        }
        for (rank, &index) in indices.iter().enumerate() {
            entities[index].order = rank as i32;
        }
    }
}

fn sync_inherited(
    document: &Document,
    scene: &mut Scene,
    ids: &HashMap<u64, String>,
) -> Result<()> {
    let Some(source) = &document.native else {
        return Ok(());
    };
    let current: HashMap<_, _> = document.nodes.iter().map(|node| (node.id, node)).collect();
    let mounts: HashMap<_, _> = scene
        .entities
        .iter()
        .enumerate()
        .filter(|(_, entity)| entity.instance.is_some())
        .map(|(index, entity)| (entity.id.clone(), index))
        .collect();
    for (&id, old) in source.inherited.iter() {
        let (mount, path) = source.ids[&id].split_once('/').unwrap();
        let Some(&index) = mounts.get(mount) else {
            continue;
        };
        let overrides = &mut scene.entities[index].instance.as_mut().unwrap().overrides;
        let Some(node) = current.get(&id) else {
            if old
                .parent
                .is_some_and(|parent| source.is_inherited(parent) && !current.contains_key(&parent))
            {
                overrides.remove(path);
            } else {
                overrides.insert(
                    path.into(),
                    EntityPatch {
                        remove: true,
                        ..Default::default()
                    },
                );
            }
            continue;
        };
        if *node == old {
            continue;
        }
        let patch = overrides.entry(path.into()).or_default();
        if node.name != old.name {
            patch.name = Some(node.name.clone());
        }
        if node.transform != old.transform || node.axis_scale != old.axis_scale {
            patch.transform = Some(authored_transform(node));
        }
        if node.parent != old.parent {
            patch.parent = node.parent.map(|parent| ids[&parent].clone());
            patch.detach = patch.parent.is_none();
        }
        if node.visible != old.visible || node.color != old.color {
            patch.remove_components.retain(|kind| kind != DISPLAY);
            let mut display = patch
                .components
                .get(DISPLAY)
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            display.insert("visible".into(), node.visible.into());
            display.insert("color".into(), serde_json::to_value(node.color)?);
            patch.components.insert(DISPLAY.into(), display.into());
        }
        if node.light != old.light {
            patch.components.insert(
                SCENE_LIGHT.into(),
                serde_json::to_value::<Option<SceneLight>>(node.light)?,
            );
            patch.remove_components.retain(|kind| kind != SCENE_LIGHT);
        }
        if node.camera != old.camera {
            patch
                .components
                .insert(CAMERA_LENS.into(), serde_json::to_value(node.camera)?);
            patch.remove_components.retain(|kind| kind != CAMERA_LENS);
        }
    }
    Ok(())
}

fn sync_instance_order(document: &Document, scene: &mut Scene, ids: &HashMap<u64, String>) {
    let Some(source) = &document.native else {
        return;
    };
    if source.inherited.is_empty() {
        return;
    }
    let mut siblings = HashMap::<_, Vec<_>>::new();
    for node in &document.nodes {
        siblings.entry(node.parent).or_default().push(node.id);
    }
    let indices: HashMap<_, _> = scene
        .entities
        .iter()
        .enumerate()
        .map(|(index, entity)| (entity.id.clone(), index))
        .collect();
    for (parent, nodes) in siblings {
        if !nodes.iter().any(|id| source.is_inherited(*id)) {
            continue;
        }
        let present: HashSet<_> = nodes.iter().copied().collect();
        let baseline = source
            .sibling_order
            .get(&parent)
            .into_iter()
            .flatten()
            .copied()
            .filter(|id| present.contains(id));
        if baseline.eq(nodes.iter().copied()) {
            continue;
        }
        for (rank, id) in nodes.into_iter().enumerate() {
            let key = &ids[&id];
            if let Some((mount, path)) = key.split_once('/') {
                if let Some(instance) = indices
                    .get(mount)
                    .and_then(|&index| scene.entities[index].instance.as_mut())
                {
                    instance.overrides.entry(path.into()).or_default().order = Some(rank as i32);
                }
            } else if let Some(&index) = indices.get(key) {
                scene.entities[index].order = rank as i32;
            }
        }
    }
}

pub fn save(document: &Document, new_file: bool) -> Result<(Vec<u8>, Source)> {
    document.validate()?;
    let mut scene = document.native.as_ref().map_or_else(
        || Scene::new(&document.name),
        |source| (*source.scene).clone(),
    );
    if new_file && document.native.is_some() {
        scene.id = Scene::new(&document.name).id;
    }
    scene.name.clone_from(&document.name);
    sync_settings(document, &mut scene)?;
    let mut previous: HashMap<_, _> = std::mem::take(&mut scene.entities)
        .into_iter()
        .map(|entity| (entity.id.clone(), entity))
        .collect();
    let mut ids = HashMap::new();
    let mut reserved: HashSet<_> = previous.keys().cloned().collect();
    let mut next_order = previous
        .values()
        .map(|entity| entity.order)
        .max()
        .unwrap_or(-1)
        .saturating_add(1);
    for node in &document.nodes {
        let original = document
            .native
            .as_ref()
            .and_then(|source| source.ids.get(&node.id));
        let id = match original {
            Some(id) => id.clone(),
            None => {
                let mut id = format!("astrae_{}", node.id);
                while !reserved.insert(id.clone()) {
                    id.push('_');
                }
                id
            }
        };
        ids.insert(node.id, id);
    }
    if document.nodes.iter().any(|node| node.camera.is_some())
        || scene.settings.contains_key(PLAY_CAMERA)
    {
        scene.settings.insert(
            PLAY_CAMERA.into(),
            serde_json::to_value(document.play_camera.map(|id| &ids[&id]))?,
        );
    }
    for node in &document.nodes {
        let id = &ids[&node.id];
        if id.contains('/') {
            continue;
        }
        let entity = previous.remove(id).unwrap_or_else(|| {
            let mut entity = Entity::new(id);
            entity.order = next_order;
            next_order = next_order.saturating_add(1);
            entity
        });
        let entity = merge_node(&mut scene, entity, node, &ids)?;
        scene.entities.push(entity);
    }
    sync_inherited(document, &mut scene, &ids)?;
    preserve_sibling_order(&mut scene.entities);
    sync_instance_order(document, &mut scene, &ids);
    let bytes = scene.to_source()?;
    Ok((bytes, source_snapshot(scene, ids, document)))
}
