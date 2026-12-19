//! Unsaved Bevy Editor launches contain a complete native scene or the older
//! set of overrides for a named clinic room. Never write these to the project.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::authoring::native;
use bevy_scene_format::{Entity, Resource, Scene, Transform};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{asset_paths, rooms::Room};

pub(super) fn check_room(root: &Path, level: &Path, snapshot: &Path) -> Result<()> {
    let expected = base_asset(root, level)?;
    let document = read_source(snapshot, root)
        .with_context(|| format!("reading editor snapshot {}", snapshot.display()))?;
    let room = Room::from_scene(&document, snapshot).context("Unknown editor room")?;
    ensure!(
        Path::new(room.asset()) == expected,
        "Editor snapshot contains {}, expected {}",
        room.asset(),
        expected.display()
    );
    Ok(())
}

fn base_asset(root: &Path, path: &Path) -> Result<PathBuf> {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let original =
        asset_paths::original_asset_path(root, relative.to_str().context("Invalid level path")?)?;
    let mut asset = PathBuf::from(original);
    if asset.extension().is_some_and(|s| s == "json") {
        asset.set_extension("scene");
    }
    ensure!(
        [Room::Office, Room::Corridor, Room::Toilet]
            .into_iter()
            .any(|room| Path::new(room.asset()) == asset),
        "Unknown clinic level {}",
        path.display()
    );
    Ok(asset)
}

#[derive(Deserialize)]
struct Snapshot {
    scene: Option<Scene>,
    level: Option<LegacyLevel>,
}

#[derive(Deserialize)]
struct LegacyLevel {
    asset: String,
    edits: Value,
}

pub(super) fn read_source(path: &Path, root: &Path) -> Result<Scene> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return native::read_source(path);
    }
    let bytes = bevy_scene_format::read_limited(path, bevy_scene_format::MAX_SOURCE_BYTES)?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let snapshot: Snapshot = serde_json::from_slice(bytes)?;
    let scene = if let Some(document) = snapshot.scene {
        document
    } else {
        let (base, edits) = if let Some(level) = snapshot.level {
            (
                base_asset(root, Path::new(&level.asset))?,
                serde_json::from_value(level.edits)?,
            )
        } else {
            (base_asset(root, path)?, serde_json::from_slice(bytes)?)
        };
        let source = asset_paths::file(root, base.to_str().context("Invalid asset name")?)?;
        let mut document = native::read_source(&source)?;
        apply_edits(&mut document, edits)?;
        document
    };
    scene.validate()?;
    Ok(scene)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Edits {
    nodes: BTreeMap<String, NodeEdit>,
    deleted_nodes: BTreeSet<String>,
    node_names: BTreeMap<String, String>,
    cameras: BTreeMap<String, CameraEdit>,
    models: Vec<Model>,
    model_names: BTreeMap<u32, String>,
    lights: Vec<Value>,
    lighting: Option<Value>,
}

#[derive(Deserialize)]
struct NodeEdit {
    original: Value,
    pose: Pose,
}
#[derive(Deserialize)]
struct CameraEdit {
    pose: Pose,
    lens: f32,
}
#[derive(Deserialize)]
struct Model {
    id: u32,
    asset: String,
    pose: Pose,
    selector: Option<usize>,
    uid: Option<String>,
    bounds: Option<Value>,
}
#[derive(Deserialize)]
struct Pose {
    position: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 3],
}

impl From<Pose> for Transform {
    fn from(pose: Pose) -> Self {
        Self {
            translation: pose.position,
            rotation: pose.rotation,
            scale: pose.scale,
        }
    }
}

fn apply_edits(scene: &mut Scene, mut edits: Edits) -> Result<()> {
    // Previous editor poses are world-space even when a native node is
    // grouped. Detach only overridden nodes, keeping their stable IDs.
    for entity in &mut scene.entities {
        if let Some(key) = entity.id.strip_prefix("clinic-node:") {
            if edits.deleted_nodes.contains(key) {
                entity
                    .components
                    .insert("astrae.display.v1".into(), json!({"visible":false}));
            }
            if let Some(name) = edits.node_names.remove(key) {
                entity.name = Some(name);
            }
            if let Some(edit) = edits.nodes.remove(key) {
                entity.parent = None;
                entity.transform = edit.pose.into();
                let binding = scene
                    .settings
                    .get_mut("clinic.room.v1")
                    .context("Missing clinic binding")?;
                let originals = binding
                    .get_mut("originals")
                    .and_then(Value::as_object_mut)
                    .context("Missing clinic node bindings")?;
                originals.insert(key.to_owned(), edit.original);
            }
        }
        if let Some(camera) = entity.components.get_mut("camera")
            && let Some(edit) = camera["id"]
                .as_str()
                .and_then(|id| edits.cameras.remove(id))
        {
            let limits = if camera["projection"] == "orthographic" {
                0.05..=20.0
            } else {
                5.0..=145.0
            };
            ensure!(limits.contains(&edit.lens), "Invalid camera lens");
            entity.parent = None;
            entity.transform = edit.pose.into();
            camera["lens"] = json!(edit.lens);
            entity.components.remove("astrae.camera_lens.v1");
        }
    }
    for model in edits.models {
        let id = format!("placed_{}", model.id);
        let mut resource = Resource::external("model", model.asset);
        resource.uid = model.uid;
        resource.selector = model.selector.map(|n| format!("Scene{n}"));
        ensure!(
            scene.resources.insert(id.clone(), resource).is_none(),
            "Duplicate placement {id}"
        );
        let mut entity = Entity::new(format!("placed:{}", model.id));
        entity.model = Some(id);
        entity.name = edits.model_names.remove(&model.id);
        entity.transform = model.pose.into();
        if let Some(bounds) = model.bounds {
            entity.components.insert("bounds".into(), bounds);
        }
        scene.entities.push(entity);
    }
    if !edits.lights.is_empty() {
        // The old light list replaces the authored lights as a group.
        for entity in &mut scene.entities {
            entity.components.remove("light");
            entity.components.remove("astrae.light.v1");
        }
        for (index, mut light) in edits.lights.into_iter().enumerate() {
            ensure!(light.is_object(), "Invalid light {index}");
            if light["enabled"] == false {
                continue;
            }
            let mut entity = Entity::new(format!("placed-light:{index}"));
            entity.name = light["name"].as_str().map(str::to_owned);
            entity.transform = if light["pose"].is_null() {
                Transform {
                    translation: [0.0, 2.0, 0.0],
                    ..Default::default()
                }
            } else {
                serde_json::from_value::<Pose>(light["pose"].take())?.into()
            };
            entity.components.insert("light".into(), light);
            scene.entities.push(entity);
        }
    }
    if let Some(lighting) = edits.lighting {
        scene.settings.remove("astrae.environment.v1");
        scene.settings.insert("environment".into(), lighting);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use astrae_assets::Assets;
    use glam::Vec3;
    use std::fs;

    #[test]
    fn unsaved_native_snapshot_uses_the_embedded_scene_only_for_the_selected_room() -> Result<()> {
        let root = crate::test_assets_root();
        let original = root.join(Room::Corridor.asset());
        let before = fs::read(&original)?;
        let mut scene = Scene::from_slice(&before)?;
        scene.name = "Temporary preview".into();
        let camera = scene
            .entities
            .iter_mut()
            .find(|e| e.id == "camera:gameplay")
            .unwrap();
        camera.components.get_mut("camera").unwrap()["lens"] = json!(43.5);
        let temp = tempfile::tempdir()?;
        let snapshot = temp.path().join("editor.json");
        fs::write(
            &snapshot,
            serde_json::to_vec(&json!({
                "scene":scene, "level":{"asset":Room::Corridor.asset(),"edits":{}}
            }))?,
        )?;
        check_room(&root, &original, &snapshot)?;
        assert!(check_room(&root, Path::new(Room::Toilet.asset()), &snapshot).is_err());
        let level = crate::scene::load(&snapshot, &root, &mut Assets::default())?;
        assert_eq!(level.room, Some(Room::Corridor));
        assert_eq!(level.cameras["gameplay"].lens_degrees, 43.5);
        assert_eq!(fs::read(original)?, before);
        Ok(())
    }

    #[test]
    fn legacy_overrides_affect_room_anchors_colliders_lights_and_cameras_in_memory() -> Result<()> {
        let root = crate::test_assets_root();
        let base = root.join(Room::Office.asset());
        let before = fs::read(&base)?;
        let source = Scene::from_slice(&before)?;
        let original = source.settings["clinic.room.v1"]["originals"]["DoctorChair"].clone();
        let mut moved = original.clone();
        moved["position"][0] = json!(original["position"][0].as_f64().unwrap() + 1.0);
        let pose = json!({"position":[1.5,2.0,3.0],"rotation":[0,0,0,1],"scale":[1,1,1]});
        let temp = tempfile::tempdir()?;
        let snapshot = temp.path().join("preview.json");
        fs::write(
            &snapshot,
            serde_json::to_vec(&json!({"level":{
                "asset":Room::Office.asset(),
                "edits":{
                    "nodes":{"DoctorChair":{"original":original,"pose":moved}},
                    "node_names":{"DoctorChair":"Кресло"},
                    "deleted_nodes":["VisitorChair_Left"],
                    "models":[{"id":7,"asset":"models/clinic_rooms/doctor_office/DoctorChair.fbx",
                        "pose":pose,"bounds":{"center":[0,0,0],"half_size":[0.3,0.5,0.3]}}],
                    "cameras":{"gameplay":{"pose":pose,"lens":52.5}},
                    "lights":[{"pose":pose,"kind":"point","intensity":2500.0},{"enabled":false}],
                    "lighting":{"ambient_brightness":525.0,"ambient_color":[1.0,1.0,1.0]}
                }
            }}))?,
        )?;
        check_room(&root, Path::new("levels/doctor_office.json"), &snapshot)?;
        let level = crate::scene::load(&snapshot, &root, &mut Assets::default())?;
        assert_eq!(level.room, Some(Room::Office));
        assert!(level.edits.deleted.contains("VisitorChair_Left"));
        assert!(!level.groups.contains_key("VisitorChair_Left"));
        assert!(
            level
                .edits
                .anchor("DoctorChair", Vec3::ZERO)
                .abs_diff_eq(Vec3::X, 1e-5)
        );
        assert_eq!(level.edits.placed.len(), 1);
        assert_eq!(level.cameras["gameplay"].lens_degrees, 52.5);
        assert_eq!(level.lights.len(), 1);
        assert!((level.ambient[0] - 2.1).abs() < 0.001);
        assert_eq!(fs::read(base)?, before);
        Ok(())
    }
}
