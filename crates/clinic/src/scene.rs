//! Loads a Bevy-editor level document into model instances, lights and named
//! cameras. Models are imported through `astrae_assets::model`.

use std::collections::{HashMap, HashSet};
use std::{path::Path, sync::Arc};

use anyhow::{Context, Result, bail};
use astrae_assets::Assets;
use astrae_assets::model::{ModelMeshId, PbrMaterialId};
use astrae_render::{Light, LightKind};
use glam::{Mat4, Quat, Vec3};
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

pub struct Level {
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

    /// Keep joints continuous across the four authored floor chunks.
    pub fn apply_office_floor(&mut self, assets: &mut Assets) {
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
struct RawLight {
    kind: String,
    color: [f32; 3],
    intensity: f32,
    #[serde(default)]
    range: f32,
    #[serde(default)]
    inner_angle: f32,
    #[serde(default)]
    contact_shadows: bool,
    #[serde(default)]
    outer_angle: f32,
    #[serde(default)]
    shadows: bool,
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

/// Load a level document. `root` is the project's `assets` directory.
pub fn load(path: &Path, root: &Path, assets: &mut Assets) -> Result<Level> {
    let bytes = bevy_scene_format::read_limited(path, bevy_scene_format::MAX_SOURCE_BYTES)?;
    let scene = bevy_scene_format::Scene::from_slice(&bytes)
        .with_context(|| format!("parsing {}", path.display()))?;

    let index: HashMap<&str, &bevy_scene_format::Entity> = scene
        .entities
        .iter()
        .map(|entity| (entity.id.as_str(), entity))
        .collect();
    let mut world: HashMap<&str, Mat4> = HashMap::new();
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
            matrix *= transform_matrix(&item.transform);
            world.insert(item.id.as_str(), matrix);
        }
    }

    let mut objects = Vec::new();
    let mut named = HashMap::new();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    let mut joint_sets: Vec<Vec<Mat4>> = Vec::new();
    let mut cubicle_parts = [Vec::new(), Vec::new()];
    let mut lights = Vec::new();
    let mut cameras = HashMap::new();
    for entity in &scene.entities {
        let matrix = world
            .get(entity.id.as_str())
            .copied()
            .unwrap_or(Mat4::IDENTITY);
        named.insert(entity.id.clone(), matrix);
        if let Some(name) = &entity.name {
            named.insert(name.clone(), matrix);
        }
        if let Some(key) = &entity.model {
            let Some(resource) = scene.resources.get(key) else {
                bail!("{}: missing model resource {key}", path.display());
            };
            let Some(relative) = resource.path.as_deref() else {
                bail!("{}: model resource {key} has no path", path.display());
            };
            let model_path = root.join(relative);
            let model_id = assets
                .load_model(&model_path)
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
                let slot = match ancestor.name.as_deref() {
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
                if let Some(name) = &entity.name {
                    groups.insert(name.clone(), indices);
                }
            }
        }
        if let Some(value) = entity.components.get("camera")
            && let Ok(camera) = serde_json::from_value::<RawCamera>(value.clone())
        {
            let (_, rotation, position) = matrix.to_scale_rotation_translation();
            cameras.insert(
                camera.id.clone(),
                CameraShot {
                    position,
                    rotation,
                    lens_degrees: camera.lens,
                    orthographic: camera.projection == "orthographic",
                    ortho_height: camera.lens,
                },
            );
        }
        if let Some(value) = entity.components.get("light")
            && let Ok(light) = serde_json::from_value::<RawLight>(value.clone())
        {
            let (_, rotation, position) = matrix.to_scale_rotation_translation();
            let color = srgb_to_linear(light.color);
            // Bevy uses physical light units. Scale into this renderer's
            // arbitrary-linear units so the pre-tonemapped range matches the
            // original exposure.
            let intensity = light.intensity * 0.001;
            match light.kind.as_str() {
                "directional" => {
                    let direction = rotation * -Vec3::Z;
                    let mut source =
                        Light::directional(direction, Vec3::from_array(color), intensity);
                    // The authored scenes keep the diffuse daylight shadowless
                    // (as in the original). Opt in for testing/quality via env.
                    source.shadows =
                        light.shadows || std::env::var_os("ASTRAE_DIRECTIONAL_SHADOWS").is_some();
                    source.contact_shadows = light.contact_shadows;
                    lights.push(source);
                }
                "point" => {
                    let mut source =
                        Light::point(position, Vec3::from_array(color), intensity, light.range);
                    source.shadows = light.shadows;
                    source.contact_shadows = light.contact_shadows;
                    lights.push(source);
                }
                "spot" => {
                    let mut source = Light::spot(
                        position,
                        rotation * -Vec3::Z,
                        Vec3::from_array(color),
                        intensity,
                        light.range,
                        [light.inner_angle, light.outer_angle],
                    );
                    source.shadows = light.shadows;
                    source.contact_shadows = light.contact_shadows;
                    lights.push(source);
                }
                _ => {}
            }
        }
    }

    let environment: Environment = scene
        .settings
        .get("environment")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();

    if !environment.shadows {
        for light in &mut lights {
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

    Ok(Level {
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
    })
}

pub fn kind_name(kind: LightKind) -> &'static str {
    match kind {
        LightKind::Directional => "directional",
        LightKind::Point => "point",
        LightKind::Spot { .. } => "spot",
        LightKind::Rect { .. } => "rect",
    }
}
