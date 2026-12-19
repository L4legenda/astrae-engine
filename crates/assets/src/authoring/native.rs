use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use bevy_scene_format::{self as format, Entity, ResolvedScene, Resource, Scene};
use glam::Quat;

use super::{
    Document, Node, aim_camera, aim_direction, decompose_pose, path_string, resolve_asset_ref,
};
use crate::{Camera, DirectionalLight, Transform, registry};

const CAMERA: &str = "astrae.camera.v1";
const LIGHT: &str = "astrae.directional_light.v1";
const DISPLAY: &str = "astrae.display.v1";

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    scene: Arc<Scene>,
    ids: Arc<HashMap<u64, String>>,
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

pub fn cook(path: &Path, root: &Path) -> Result<Vec<u8>> {
    let mut source = read_source(path)?;
    let index = registry::index(root)?;
    bind_scene_refs(&mut source, &index);
    Ok(format::compress(&format::cook(&resolve(&source, root)?)?)?)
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
        return project(format::PackedScene::open(&bytes, None)?.unpack()?);
    }
    let mut source = read_source(path)?;
    let index = registry::index(root)?;
    bind_scene_refs(&mut source, &index);
    let composite = source
        .entities
        .iter()
        .any(|entity| entity.instance.is_some());
    let mut document = project(resolve(&source, root)?)?;
    if !composite {
        // The order used for the projection is also used to associate the opaque
        // authoring IDs with the editor's numeric handles.
        let mut entities: Vec<_> = source.entities.iter().collect();
        entities.sort_by(|left, right| (left.order, &left.id).cmp(&(right.order, &right.id)));
        document.native = Some(Source {
            ids: Arc::new(
                entities
                    .into_iter()
                    .enumerate()
                    .map(|(index, entity)| (index as u64 + 1, entity.id.clone()))
                    .collect(),
            ),
            scene: Arc::new(source),
            camera: document.camera,
            light: document.light,
        });
    }
    Ok(document)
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
fn project(mut scene: ResolvedScene) -> Result<Document> {
    scene
        .entities
        .sort_by(|left, right| (left.order, &left.id).cmp(&(right.order, &right.id)));
    let ids: HashMap<_, _> = scene
        .entities
        .iter()
        .enumerate()
        .map(|(index, entity)| (entity.id.as_str(), index as u64 + 1))
        .collect();
    let mut document = Document::new(scene.name);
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
            entity.name.clone().unwrap_or_else(|| entity.id.clone()),
            mesh,
        );
        node.mesh_uid = mesh_uid;
        node.parent = entity
            .parent
            .as_deref()
            .and_then(|parent| ids.get(parent).copied());
        (node.transform, node.axis_scale) = project_transform(entity.transform);
        if let Some(display) = entity.components.get(DISPLAY) {
            if let Some(visible) = display["visible"].as_bool() {
                node.visible = visible;
            }
            if let Ok(color) = serde_json::from_value(display["color"].clone()) {
                node.color = color;
            }
        }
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
    if let Some(light) = scene.settings.get(LIGHT) {
        document.light = serde_json::from_value::<DirectionalLight>(light.clone())?;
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

pub fn remap_source(source: &mut Scene, remap: impl Fn(&Path) -> PathBuf) {
    for resource in source.resources.values_mut() {
        if let Some(path) = &mut resource.path {
            *path = path_string(&remap(Path::new(path)));
        }
    }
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
            let intensity = light["intensity"].as_f64().unwrap_or(0.0) as f32 * 0.001;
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

    pub fn remap(&mut self, remap: impl Fn(&Path) -> PathBuf) {
        remap_source(Arc::make_mut(&mut self.scene), remap);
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
        let [x, y, z] = node.transform.rotation_degrees.map(f32::to_radians);
        entity.transform = format::Transform {
            translation: node.transform.translation,
            rotation: Quat::from_euler(glam::EulerRot::XYZ, x, y, z).into(),
            scale: node
                .axis_scale
                .unwrap_or([1.; 3])
                .map(|axis| axis * node.transform.scale),
        };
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
    for node in &document.nodes {
        let id = &ids[&node.id];
        let entity = previous.remove(id).unwrap_or_else(|| {
            let mut entity = Entity::new(id);
            entity.order = next_order;
            next_order = next_order.saturating_add(1);
            entity
        });
        let entity = merge_node(&mut scene, entity, node, &ids)?;
        scene.entities.push(entity);
    }
    preserve_sibling_order(&mut scene.entities);
    let bytes = scene.to_source()?;
    Ok((
        bytes,
        Source {
            scene: Arc::new(scene),
            ids: Arc::new(ids),
            camera: document.camera,
            light: document.light,
        },
    ))
}
