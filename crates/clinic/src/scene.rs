//! Loads a Bevy-editor level document into model instances, lights and named
//! cameras. Models are imported through `astrae_assets::model`.

use std::collections::{HashMap, HashSet};
use std::{path::Path, sync::Arc};

use anyhow::{Context, Result, bail};
use astrae_assets::model::{ModelMeshId, PbrMaterialId};
use astrae_assets::{Assets, authoring::native};
use astrae_render::{Light, LightKind};
use glam::{Mat4, Quat, Vec2, Vec3, Vec3Swizzles};
use serde::Deserialize;

#[derive(Clone, Copy, Debug)]
pub struct SceneObject {
    pub motion_id: Option<astrae_render::MotionId>,
    pub mesh: ModelMeshId,
    pub material: PbrMaterialId,
    pub transform: Mat4,
    /// Index into [`Level::joint_sets`] for skinned meshes, borrowed at rest pose.
    pub skin: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct CameraShot {
    pub position: Vec3,
    pub rotation: Quat,
    pub lens_degrees: f32,
    pub orthographic: bool,
    pub ortho_height: f32,
}

impl CameraShot {
    pub fn forward(&self) -> Vec3 {
        self.rotation * -Vec3::Z
    }

    pub fn up(&self) -> Vec3 {
        self.rotation * Vec3::Y
    }

    pub fn view_projection(&self, aspect: f32, near: f32, far: f32) -> Mat4 {
        let view = Mat4::look_to_rh(self.position, self.forward(), self.up());
        let projection = if self.orthographic {
            let half_height = self.ortho_height.max(0.001);
            Mat4::orthographic_rh(
                -half_height * aspect,
                half_height * aspect,
                -half_height,
                half_height,
                -far,
                far,
            )
        } else {
            Mat4::perspective_rh(self.lens_degrees.to_radians(), aspect, near, far)
        };
        projection * view
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Environment {
    pub ambient_color: [f32; 3],
    pub ambient_brightness: f32,
    pub exposure_ev100: f32,
    pub shadows: bool,
    pub tonemapping: String,
    pub hdri: Option<crate::hdri::Preset>,
    pub hdri_asset: Option<crate::hdri::PanoramaAsset>,
    pub hdri_brightness: f32,
    pub hdri_rotation: f32,
    pub hdri_background: bool,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            ambient_color: [1.0, 0.96, 0.91],
            ambient_brightness: 58.0,
            exposure_ev100: 5.65,
            shadows: true,
            tonemapping: "ag_x".to_owned(),
            hdri: None,
            hdri_asset: None,
            hdri_brightness: 1000.0,
            hdri_rotation: 0.0,
            hdri_background: true,
        }
    }
}

/// Transform gameplay anchors with the authored node, including parent edits.
/// Only changed bindings need storage. Model bounds are explicit editor colliders.
#[derive(Default)]
pub struct RoomEdits {
    pub moved: HashMap<String, Mat4>,
    pub deleted: HashSet<String>,
    pub placed: Vec<(Mat4, Vec3)>,
}

#[derive(Deserialize)]
struct Original {
    position: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 3],
}

#[derive(Deserialize)]
struct PlacedBounds {
    center: [f32; 3],
    half_size: [f32; 3],
}

fn authored_name(entity: &bevy_scene_format::Entity) -> Option<&str> {
    entity
        .id
        .strip_prefix("clinic-node:")
        .or(entity.name.as_deref())
}

impl RoomEdits {
    fn read(scene: &bevy_scene_format::Scene, world: &HashMap<&str, Mat4>) -> Result<Self> {
        let mut edits = Self::default();
        if let Some(originals) = scene
            .settings
            .get("clinic.room.v1")
            .and_then(|room| room.get("originals"))
            .and_then(|v| v.as_object())
        {
            for (name, value) in originals {
                let Some(current) = world.get(format!("clinic-node:{name}").as_str()) else {
                    edits.deleted.insert(name.clone());
                    continue;
                };
                let original: Original = serde_json::from_value(value.clone())
                    .with_context(|| format!("reading binding for {name}"))?;
                let matrix = Mat4::from_scale_rotation_translation(
                    original.scale.into(),
                    Quat::from_array(original.rotation).normalize(),
                    original.position.into(),
                );
                if current.abs_diff_eq(matrix, 1e-5) {
                    continue;
                }
                let delta = *current * matrix.inverse();
                anyhow::ensure!(
                    delta.is_finite() && delta.determinant().abs() > 1e-12,
                    "Invalid transform for {name}"
                );
                edits.moved.insert(name.clone(), delta);
            }
        }
        for entity in &scene.entities {
            if entity.model.is_some()
                && world.contains_key(entity.id.as_str())
                && let Some(value) = entity.components.get("bounds")
            {
                let bounds: PlacedBounds = serde_json::from_value(value.clone())?;
                let half = Vec3::from(bounds.half_size);
                anyhow::ensure!(
                    half.min_element() >= 0.0,
                    "Negative bounds for {}",
                    entity.id
                );
                let pose = world[entity.id.as_str()] * Mat4::from_translation(bounds.center.into());
                edits.placed.push((pose, half));
            }
        }
        Ok(edits)
    }

    pub fn anchor(&self, name: &str, point: Vec3) -> Vec3 {
        self.moved
            .get(name)
            .map_or(point, |delta| delta.transform_point3(point))
    }

    pub fn approach(&self, name: &str, point: Vec2) -> Vec2 {
        self.anchor(name, Vec3::new(point.x, 0.0, point.y)).xz()
    }

    pub fn seat_yaw(&self, name: &str, yaw: f32) -> f32 {
        let Some(delta) = self.moved.get(name) else {
            return yaw;
        };
        let (_, rotation, _) = delta.to_scale_rotation_translation();
        let facing = rotation * Quat::from_rotation_y(yaw) * Vec3::Z;
        facing.x.atan2(facing.z)
    }
}

pub struct Level {
    pub edits: RoomEdits,
    pub mirror_indices: Vec<usize>,
    pub non_casters: Vec<usize>,
    pub post: astrae_render::PostProcess,
    pub lighting: [f32; 2],
    pub ambient: [f32; 3],
    ao_strength: f32,
    pub room: Option<crate::rooms::Room>,
    pub objects: Vec<SceneObject>,
    /// World transforms of scene entities by name and authored ID.
    pub named: HashMap<String, Mat4>,
    /// Object indices grouped by owning entity ID and name.
    pub groups: HashMap<String, Vec<usize>>,
    /// Meshes below the authored cubicle door pivots.
    pub cubicle_parts: [Vec<usize>; 2],
    /// Objects hidden at runtime (for example, replaced by an animated model).
    pub hidden_objects: HashSet<usize>,
    pub joint_sets: Vec<Vec<Mat4>>,
    pub lights: Vec<Light>,
    pub cameras: HashMap<String, CameraShot>,
    pub environment: Environment,
    pub environment_maps: Option<Arc<astrae_render::EnvironmentMaps>>,
}

impl Level {
    pub fn authored_environment(&self) -> Option<[f32; 2]> {
        self.environment_maps.as_ref().map(|_| {
            [
                self.environment.hdri_brightness.clamp(0.0, 1_000_000.0) * 0.001,
                self.environment.hdri_rotation.to_radians(),
            ]
        })
    }

    /// Both washbasins share one mirror plane, including when their parent
    /// is moved or rotated by the editor.
    pub fn reflection(
        &self,
        eye: Vec3,
        view_projection: Mat4,
    ) -> Option<crate::game::ReflectionInfo> {
        let glass = self.objects[*self.mirror_indices.first()?].transform;
        let normal = glass
            .inverse()
            .transpose()
            .transform_vector3(Vec3::Z)
            .try_normalize()?;
        let point = glass.transform_point3(Vec3::Z * GLASS_DEPTH);
        let origin = point.dot(normal);
        if eye.dot(normal) - origin <= 0.02 {
            return None;
        }
        let reflect = |v: Vec3| (v - normal * (2.0 * normal.dot(v))).extend(0.0);
        let matrix = Mat4::from_cols(
            reflect(Vec3::X),
            reflect(Vec3::Y),
            reflect(Vec3::Z),
            (normal * (2.0 * origin)).extend(1.0),
        );
        Some(crate::game::ReflectionInfo {
            view_projection: view_projection * matrix,
            camera_position: matrix.transform_point3(eye),
            clip_plane: normal.extend(-origin - 0.002).to_array(),
        })
    }

    pub fn toggle_ambient_occlusion(&mut self) {
        self.post.ao_strength = if self.post.ao_strength > 0.0 {
            0.0
        } else {
            self.ao_strength
        };
    }

    fn apply_office_surfaces(&mut self, assets: &mut Assets) {
        for name in [
            "BackCove",
            "Diffuser",
            "Diffuser2",
            "DeskLamp",
            "ExaminationCouch",
        ] {
            for &i in self.groups.get(name).into_iter().flatten() {
                let object = &mut self.objects[i];
                let mut material = assets.pbr_material(object.material).clone();
                match name {
                    "BackCove" | "Diffuser" | "Diffuser2" => {
                        self.non_casters.push(i);
                        let (color, energy) = if name == "BackCove" {
                            ([1.0, 0.72, 0.50], 2.4)
                        } else {
                            ([1.0, 0.77, 0.64], 1.7)
                        };
                        material.emissive = srgb_to_linear(color).map(|v| v * energy);
                    }
                    "DeskLamp"
                        if material.emissive_texture.is_none() && material.emissive[0] > 0.0 =>
                    {
                        material.emissive = srgb_to_linear([1.0, 0.68, 0.39]).map(|v| v * 1.15);
                    }
                    "ExaminationCouch" if material.metallic > 0.9 => {
                        for (channel, scale) in
                            material.base_color.iter_mut().zip([0.37, 0.57, 0.47])
                        {
                            *channel *= scale;
                        }
                    }
                    _ => continue,
                }
                object.material = assets.add_pbr_material(material);
            }
        }

        // Keep joints continuous across the four authored floor chunks.
        let [r, g, b] = srgb_to_linear([0.66, 0.69, 0.65]);
        let chunks = ["Floor_NW", "Floor_NE", "Floor_SW", "Floor_SE"];
        let floors = chunks
            .iter()
            .filter_map(|chunk| self.groups.get(*chunk))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        if floors.is_empty() {
            return;
        }
        let material = assets.add_pbr_material(astrae_assets::model::PbrMaterial {
            name: "Clinic floor tile".into(),
            base_color: [r, g, b, 1.0],
            roughness: 0.52,
            tile_grid: Some(astrae_assets::model::TileGrid {
                size: 0.8,
                joint_width: 0.0025,
                grout_color: srgb_to_linear([0.43, 0.48, 0.45]),
                grout_roughness: 0.82,
            }),
            ..Default::default()
        });
        for index in floors {
            self.objects[index].material = material;
        }
    }

    /// Shift model-mesh and material IDs after appending a preloaded asset
    /// store into the main one.
    pub fn remap(&mut self, offsets: astrae_assets::AssetOffsets) {
        for object in &mut self.objects {
            object.mesh.0 += offsets.model_mesh;
            object.material.0 += offsets.pbr_material;
        }
    }
}

#[derive(Deserialize)]
struct RawCamera {
    id: String,
    lens: f32,
    projection: String,
}

pub(crate) fn srgb_to_linear(value: [f32; 3]) -> [f32; 3] {
    value.map(|channel| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn transform_matrix(transform: &bevy_scene_format::Transform) -> Mat4 {
    Mat4::from_scale_rotation_translation(
        Vec3::from_array(transform.scale),
        Quat::from_array(transform.rotation).normalize(),
        Vec3::from_array(transform.translation),
    )
}

const GLASS_DEPTH: f32 = -0.126;

/// Recess the glass behind the frame and follow the arch of the two washroom mirrors.
fn mirror_glass(assets: &mut Assets) -> ModelMeshId {
    use astrae_assets::model::{ModelMesh, ModelVertex};
    let outline = [
        [-0.317, -0.363],
        [0.317, -0.363],
        [0.317, 0.426],
        [0.197, 0.452],
        [0.072, 0.468],
        [-0.072, 0.468],
        [-0.197, 0.452],
        [-0.317, 0.426],
    ];
    let vertices = outline.map(|[x, y]| ModelVertex {
        position: [x, y, GLASS_DEPTH],
        normal: Vec3::Z.to_array(),
        color: [1.0; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
        ..Default::default()
    });
    assets.add_model_mesh(ModelMesh {
        vertices: vertices.into(),
        indices: (2..8).flat_map(|i| [0, i - 1, i]).collect(),
        radius: 0.6,
        morph_targets: Vec::new(),
        default_weights: Vec::new(),
    })
}

/// Load a level document. `root` is the project's `assets` directory.
pub fn load(path: &Path, root: &Path, assets: &mut Assets) -> Result<Level> {
    let source = crate::editor_snapshot::read_source(path, root)
        .with_context(|| format!("parsing {}", path.display()))?;
    let scene = native::resolve_runtime_scene(source, root)
        .with_context(|| format!("resolving {}", path.display()))?;
    let index: HashMap<&str, &bevy_scene_format::Entity> = scene
        .entities
        .iter()
        .map(|entity| (entity.id.as_str(), entity))
        .collect();
    let mut world: HashMap<&str, Mat4> = HashMap::new();
    let mut hidden = HashSet::new();
    for entity in &scene.entities {
        let mut chain = Vec::new();
        let mut cursor = entity;
        let parent = loop {
            if let Some(matrix) = world.get(cursor.id.as_str()) {
                break *matrix;
            }
            chain.push(cursor);
            match cursor
                .parent
                .as_deref()
                .and_then(|parent| index.get(parent))
            {
                Some(parent) => cursor = parent,
                None => break Mat4::IDENTITY,
            }
        };
        let mut matrix = parent;
        for item in chain.into_iter().rev() {
            if !native::entity_visible(item)
                || item.parent.as_deref().is_some_and(|id| hidden.contains(id))
            {
                hidden.insert(item.id.as_str());
            }
            matrix *= transform_matrix(&item.transform);
            world.insert(item.id.as_str(), matrix);
        }
    }

    world.retain(|id, _| !hidden.contains(id));
    let edits = RoomEdits::read(&scene, &world)?;
    let redirects = crate::asset_paths::Redirects::read(root)?;
    let mut objects = Vec::new();
    let mut named = HashMap::new();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    let mut joint_sets: Vec<Vec<Mat4>> = Vec::new();
    let mut cubicle_parts = [Vec::new(), Vec::new()];
    let mut lights = Vec::new();
    let mut cameras = HashMap::new();
    for (source_index, entity) in scene.entities.iter().enumerate() {
        let Some(&matrix) = world.get(entity.id.as_str()) else {
            continue;
        };
        named.insert(entity.id.clone(), matrix);
        if let Some(name) = authored_name(entity) {
            named.insert(name.to_owned(), matrix);
        }
        if let Some(key) = &entity.model {
            let Some(resource) = scene.resources.get(key) else {
                bail!("{}: missing model resource {key}", path.display());
            };
            let Some(relative) = resource.path.as_deref() else {
                bail!("{}: model resource {key} has no path", path.display());
            };
            let model_path = root.join(redirects.resolve(relative)?);
            let model_id = match resource.selector.as_deref() {
                Some(selector) => {
                    let scene = selector
                        .strip_prefix("Scene")
                        .and_then(|index| index.parse::<usize>().ok())
                        .filter(|index| selector == format!("Scene{index}"))
                        .with_context(|| format!("Invalid selector {selector} for {relative}"))?;
                    assets.load_model_scene(&model_path, scene)
                }
                None => assets.load_model(&model_path),
            }
            .with_context(|| format!("{}: loading {relative}", path.display()))?;
            let model = assets.model(model_id);
            let poses = model.rest_pose();
            let node_matrices = model.world_matrices(&poses);
            let group_start = objects.len();
            for (node, node_matrix) in model.nodes.iter().zip(&node_matrices) {
                if !node.visible {
                    continue;
                }
                if node.primitives.is_empty() {
                    continue;
                }
                if let Some(skin) = node.skin {
                    let slot = joint_sets.len();
                    joint_sets.push(model.joint_matrices(skin, &node_matrices));
                    for primitive in &node.primitives {
                        objects.push(SceneObject {
                            motion_id: None,
                            mesh: primitive.mesh,
                            material: primitive.material,
                            transform: matrix,
                            skin: Some(slot),
                        });
                    }
                } else {
                    let transform = matrix * node_matrix * node.mesh_transform;
                    for primitive in &node.primitives {
                        objects.push(SceneObject {
                            motion_id: None,
                            mesh: primitive.mesh,
                            material: primitive.material,
                            transform,
                            skin: None,
                        });
                    }
                }
            }
            let mut parent = entity.parent.as_deref().and_then(|id| index.get(id));
            while let Some(ancestor) = parent {
                // The plaque, lettering, handle and leaf share a single travel action.
                if let Some(name @ ("ToiletEntrance" | "CorridorExit")) = authored_name(ancestor) {
                    groups
                        .entry(name.to_owned())
                        .or_default()
                        .extend(group_start..objects.len());
                }
                let slot = match authored_name(ancestor) {
                    Some("OpenDoor") => Some(0),
                    Some("OpenDoor2") => Some(1),
                    _ => None,
                };
                if let Some(slot) = slot {
                    cubicle_parts[slot].extend(group_start..objects.len());
                    break;
                }
                parent = ancestor.parent.as_deref().and_then(|id| index.get(id));
            }
            if objects.len() > group_start {
                let indices: Vec<usize> = (group_start..objects.len()).collect();
                groups.insert(entity.id.clone(), indices.clone());
                if let Some(name) = authored_name(entity) {
                    groups.entry(name.to_owned()).or_default().extend(indices);
                }
            }
        }
        let original = entity
            .components
            .get("camera")
            .and_then(|value| serde_json::from_value::<RawCamera>(value.clone()).ok());
        let camera = if let Some(value) = entity.components.get("astrae.camera_lens.v1") {
            serde_json::from_value::<Option<astrae_assets::authoring::CameraLens>>(value.clone())?
                .map(|lens| RawCamera {
                    id: original
                        .map(|shot| shot.id)
                        .unwrap_or_else(|| authored_name(entity).unwrap_or(&entity.id).to_owned()),
                    lens: lens.fov_degrees,
                    projection: "perspective".to_owned(),
                })
        } else {
            original
        };
        if let Some(camera) = camera {
            let (_, rotation, position) = matrix.to_scale_rotation_translation();
            cameras.insert(
                camera.id,
                CameraShot {
                    position,
                    rotation,
                    lens_degrees: camera.lens,
                    orthographic: camera.projection == "orthographic",
                    ortho_height: camera.lens,
                },
            );
        }
        if let Some(light) = native::entity_light(entity)? {
            let mut source = Light::from(&light.at(source_index as u64, matrix));
            if matches!(source.kind, LightKind::Directional)
                && std::env::var_os("ASTRAE_DIRECTIONAL_SHADOWS").is_some()
            {
                source.shadows = true;
            }
            source.contact_shadows = entity
                .components
                .get("light")
                .is_some_and(|original| original["contact_shadows"] == true);
            lights.push(source);
        }
    }

    let mut environment: Environment = scene
        .settings
        .get("environment")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .context("reading scene environment")?
        .unwrap_or_default();
    let mut ambient = srgb_to_linear(environment.ambient_color)
        .map(|channel| channel * environment.ambient_brightness * 0.004);
    // The Astrae editor preserves the imported settings and writes its
    // overrides separately. These colors are already linear.
    if let Some(value) = scene.settings.get("astrae.environment.v1") {
        let authored: astrae_assets::lighting::Environment = serde_json::from_value(value.clone())?;
        ambient = authored
            .ambient_color
            .map(|channel| channel * authored.ambient);
        environment.exposure_ev100 = native::BEVY_NEUTRAL_EV100 - authored.exposure;
        environment.hdri_rotation = authored.rotation_degrees;
        environment.hdri_background = authored.background;
        environment.hdri_brightness = authored.intensity * 1000.0;
        environment.hdri = None;
        environment.hdri_asset = match authored.map {
            Some(path) => {
                let asset = astrae_assets::registry::index(root)?
                    .resolve(&path.to_string_lossy(), authored.map_uid.as_deref());
                Some(crate::hdri::PanoramaAsset {
                    asset: asset.into(),
                })
            }
            None => None,
        };
    }

    if !environment.shadows {
        for light in &mut lights {
            light.shadows = false;
            light.contact_shadows = false;
        }
    }

    let environment_maps =
        match crate::hdri::load(root, environment.hdri_asset.as_ref(), environment.hdri) {
            Ok(maps) => maps.map(Arc::new),
            Err(error) => {
                eprintln!("{}: could not load HDRI: {error:#}", path.display());
                None
            }
        };

    let mut mirror_indices = Vec::new();
    let mut glass = None;
    for name in ["MirrorGlass0", "MirrorGlass1"] {
        if let Some(indices) = groups.get(name) {
            for &index in indices {
                let mesh = *glass.get_or_insert_with(|| mirror_glass(assets));
                objects[index].mesh = mesh;
                objects[index].transform = named[name];
                mirror_indices.push(index);
            }
        }
    }
    let room = crate::rooms::Room::from_scene(&scene, path);
    let post = room.map_or_else(
        || astrae_render::PostProcess {
            tonemap: astrae_render::Tonemap::AgX,
            exposure: (astrae_assets::authoring::native::BEVY_NEUTRAL_EV100
                - environment.exposure_ev100)
                .clamp(-12.0, 12.0)
                .exp2(),
            anti_aliasing: astrae_render::AntiAliasing::Fxaa,
            skybox: environment.hdri_background,
            ..Default::default()
        },
        |room| crate::game::room_post(room, &environment),
    );
    let mut level = Level {
        non_casters: Vec::new(),
        post,
        lighting: [0.0; 2],
        ambient,
        ao_strength: if post.ao_strength > 0.0 {
            post.ao_strength
        } else {
            0.48
        },
        mirror_indices,
        edits,
        room,
        objects,
        named,
        groups,
        cubicle_parts,
        hidden_objects: HashSet::new(),
        joint_sets,
        lights,
        cameras,
        environment,
        environment_maps,
    };
    level.lighting = level
        .authored_environment()
        .unwrap_or_else(|| room.map(crate::game::room_environment).unwrap_or_default());
    if room == Some(crate::rooms::Room::Office) {
        level.apply_office_surfaces(assets);
    }
    Ok(level)
}

#[test]
fn hospital_lamps_are_mounted_and_only_live_visitors_are_loaded() -> Result<()> {
    let root = crate::test_assets_root();
    let mut assets = Assets::default();
    for room in [crate::rooms::Room::Corridor, crate::rooms::Room::Toilet] {
        let level = load(&root.join(room.asset()), &root, &mut assets)?;
        for number in 1..=4 {
            let key = format!("wall-lamp:{number}");
            let mount = level.named[&key].w_axis.truncate();
            let mut light = false;
            for &index in &level.groups[&key] {
                let part = level.objects[index];
                let b = assets
                    .model_mesh_bounds(part.mesh, None)
                    .unwrap()
                    .transformed(part.transform);
                assert!(((b.min + b.max) * 0.5).distance(mount) < 0.25);
                let material = assets.pbr_material(part.material);
                light |= material.emissive[0] > 1.0;
                if material.name == "Atlas_01" {
                    assert!(
                        material.base_color_texture.is_some()
                            && material.metallic_roughness_texture.is_some()
                    );
                }
            }
            assert!(light);
        }
        if room == crate::rooms::Room::Corridor {
            let visitors = &level.groups["waiting-visitors"];
            assert!(!visitors.is_empty());
            assert!(
                visitors
                    .iter()
                    .all(|&index| level.objects[index].skin.is_some())
            );
        }
    }
    let fbx = root.join("models/hospital/Meshes/Objects/Wall_Lamp_2.fbx");
    let first = assets.load_model(&fbx)?;
    let second = assets.load_model_scene(&fbx, 1)?;
    assert_ne!(first, second);
    assert_eq!(assets.load_model_scene(&fbx, 1)?, second);
    assert!(assets.load_model_scene(&fbx, 2).is_err());
    Ok(())
}

#[test]
fn preview_respects_editor_visibility_lens_and_light_overrides() -> Result<()> {
    use serde_json::json;
    let root = crate::test_assets_root();
    let dir = tempfile::tempdir()?;
    let preview = dir.path().join("editor-preview.scene");
    let mut document = native::read_source(&root.join(crate::rooms::Room::Office.asset()))?;
    let count = document
        .entities
        .iter()
        .filter(|e| e.components.contains_key("light"))
        .count();
    let mut lights = document
        .entities
        .iter_mut()
        .filter(|e| e.components.contains_key("light"));
    lights
        .next()
        .unwrap()
        .components
        .insert("astrae.light.v1".into(), serde_json::Value::Null);
    lights.next().unwrap().components.insert(
        "astrae.light.v1".into(),
        json!({"kind":"rect","intensity":0.75,"width":2.0,"height":1.0}),
    );
    let camera = document
        .entities
        .iter_mut()
        .find(|e| {
            e.components
                .get("camera")
                .is_some_and(|v| v["id"] == "gameplay")
        })
        .unwrap();
    camera.components.insert(
        "astrae.camera_lens.v1".into(),
        json!({"near":0.2,"far":150.0,"fov_degrees":45.0}),
    );
    let mut group = bevy_scene_format::Entity::new("hidden");
    group
        .components
        .insert("astrae.display.v1".into(), json!({"visible":false}));
    let chair = document
        .entities
        .iter_mut()
        .find(|e| e.id == "clinic-node:DoctorChair")
        .unwrap();
    chair.parent = Some(group.id.clone());
    document.entities.push(group);
    document.settings.insert(
        "astrae.environment.v1".into(),
        json!({"ambient_color":[0.25,0.5,1.0],"ambient":0.5,"exposure":-1.0}),
    );
    std::fs::write(&preview, serde_json::to_vec(&document)?)?;
    let level = load(&preview, &root, &mut Assets::default())?;
    assert!(level.edits.deleted.contains("DoctorChair"));
    assert!(!level.named.contains_key("DoctorChair") && !level.groups.contains_key("DoctorChair"));
    assert_eq!(level.cameras["gameplay"].lens_degrees, 45.0);
    assert_eq!(level.ambient, [0.125, 0.25, 0.50]);
    assert_eq!(level.environment.exposure_ev100, 7.0);
    assert_eq!(level.lights.len(), count - 1);
    assert!(
        level
            .lights
            .iter()
            .any(|light| matches!(light.kind, LightKind::Rect { .. }) && light.intensity == 0.75)
    );
    Ok(())
}

#[test]
fn hospital_atlas_is_lit_by_lamps_not_by_an_unused_fbx_emission_channel() -> Result<()> {
    let root = crate::test_assets_root();
    let mut assets = Assets::default();
    let demo = load(
        &root.join("levels/hospital_demos/Demo_1.scene"),
        &root,
        &mut assets,
    )?;
    assert!(demo.lights.len() > 16);
    let mut count = 0;
    for object in &demo.objects {
        let surface = assets.pbr_material(object.material);
        if surface.name.to_ascii_lowercase().starts_with("atlas") {
            count += 1;
            assert_eq!(surface.emissive, [0.0; 3]);
            assert!(surface.base_color_texture.is_some());
        }
    }
    assert!(count > 0);
    Ok(())
}
