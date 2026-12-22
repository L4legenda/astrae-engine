//! Loads a Bevy-editor level document into model instances, lights and named
//! cameras. Models are imported through `astrae_assets::model`.

use std::collections::{HashMap, HashSet};
use std::{path::Path, sync::Arc};

use anyhow::{Context, Result};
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
    pub hdri: Option<astrae_render::hdri::Preset>,
    pub hdri_asset: Option<astrae_render::hdri::PanoramaAsset>,
    pub hdri_brightness: f32,
    pub hdri_rotation: f32,
    pub hdri_background: bool,
    pub fog: astrae_assets::lighting::DistanceFog,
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
            fog: Default::default(),
        }
    }
}

pub struct Level {
    pub objects: Vec<SceneObject>,
    /// World transforms of scene entities by name and authored ID.
    pub named: HashMap<String, Mat4>,
    /// Object indices grouped by owning entity ID and name.
    pub groups: HashMap<String, Vec<usize>>,
    /// Descendant meshes grouped under explicitly requested named pivots.
    pub pivot_parts: HashMap<String, Vec<usize>>,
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

    /// Shift model-mesh and material IDs after appending a preloaded asset
    /// store into the main one.
    pub fn remap(&mut self, offsets: astrae_assets::AssetOffsets) {
        for object in &mut self.objects {
            object.mesh.0 += offsets.model_mesh;
            object.material.0 += offsets.pbr_material;
        }
    }
}

pub fn srgb_to_linear(value: [f32; 3]) -> [f32; 3] {
    value.map(|channel| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    })
}

/// Load a level document. `root` is the project's `assets` directory.
pub fn load(path: &Path, root: &Path, assets: &mut Assets) -> Result<Level> {
    load_with_pivots(path, root, assets, &[])
}

pub fn load_with_pivots(
    path: &Path,
    root: &Path,
    assets: &mut Assets,
    pivots: &[&str],
) -> Result<Level> {
    let scene = astrae_assets::authoring::native::resolved_level(path, root)?;
    let index: HashMap<&str, &bevy_scene_format::Entity> = scene
        .entities
        .iter()
        .map(|entity| (entity.id.as_str(), entity))
        .collect();
    let document = astrae_assets::authoring::native::project_level(&scene, root)?;
    let world = document.world_poses()?;
    let lighting = document.lighting(&world);
    let mut objects = Vec::new();
    let mut named = HashMap::new();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    let mut joint_sets: Vec<Vec<Mat4>> = Vec::new();
    let mut pivot_parts: HashMap<String, Vec<usize>> = pivots
        .iter()
        .map(|name| (name.to_string(), Vec::new()))
        .collect();
    let mut cameras = HashMap::new();
    let mut lights: Vec<_> = lighting
        .lights
        .iter()
        .map(|world| {
            let mut light = Light::from(world);
            let entity = &scene.entities[world.id as usize - 1];
            if let Some(raw) = entity.components.get("light") {
                light.contact_shadows = raw["contact_shadows"].as_bool().unwrap_or(false);
            }
            light
        })
        .collect();
    for (entity, node) in scene.entities.iter().zip(&document.nodes) {
        let (matrix, visible) = world[&node.id];
        named.insert(entity.id.clone(), matrix);
        if let Some(name) = &entity.name {
            named.insert(name.clone(), matrix);
        }
        if !visible {
            continue;
        }
        if let Some(relative) = &node.mesh
            && !astrae_assets::files::is_image_reference(relative)
        {
            let model_path = astrae_assets::authoring::resolve_asset_ref(
                root,
                relative,
                node.mesh_uid.as_deref(),
            )?;
            let model_id = if let Some(actor) = node.character.as_deref() {
                assets.load_character_view(&model_path, actor)
            } else {
                assets.load_model(&model_path)
            }
            .with_context(|| format!("{}: loading {}", path.display(), relative.display()))?;
            let mut prepared = astrae_assets::materials::PreparedMaterials::default();
            if let Some(slots) = &node.material {
                assets.prepare_surfaces(root, slots, Some(model_id), &mut prepared)?;
            }
            let mut surface = 0;
            let model = assets.model(model_id);
            let poses = model.rest_pose();
            let node_matrices = model.world_matrices(&poses);
            let group_start = objects.len();
            for (i, (node, node_matrix)) in model.nodes.iter().zip(&node_matrices).enumerate() {
                if !node.visible {
                    if assets.hidden_garment(model_id, i) {
                        surface += node.primitives.len();
                    }
                    continue;
                }
                if node.primitives.is_empty() {
                    continue;
                }
                let skin = node.skin.map(|skin| {
                    let slot = joint_sets.len();
                    joint_sets.push(model.joint_matrices(skin, &node_matrices));
                    slot
                });
                let transform = if skin.is_some() {
                    matrix
                } else {
                    matrix * node_matrix * node.mesh_transform
                };
                for primitive in &node.primitives {
                    let ids = prepared.surface(surface);
                    let ids = if ids.is_empty() {
                        std::slice::from_ref(&primitive.material)
                    } else {
                        ids
                    };
                    for &material in ids {
                        objects.push(SceneObject {
                            motion_id: None,
                            mesh: primitive.mesh,
                            material,
                            transform,
                            skin,
                        });
                    }
                    surface += 1;
                }
            }
            if !pivot_parts.is_empty() {
                let mut parent = entity.parent.as_deref().and_then(|id| index.get(id));
                while let Some(ancestor) = parent {
                    if let Some(parts) = ancestor
                        .name
                        .as_ref()
                        .and_then(|name| pivot_parts.get_mut(name))
                    {
                        parts.extend(group_start..objects.len());
                        break;
                    }
                    parent = ancestor.parent.as_deref().and_then(|id| index.get(id));
                }
            }
            if objects.len() > group_start {
                let indices: Vec<usize> = (group_start..objects.len()).collect();
                groups.insert(entity.id.clone(), indices.clone());
                if let Some(name) = &entity.name {
                    groups.insert(name.clone(), indices);
                }
            }
        }
        let raw = entity.components.get("camera");
        let ortho = raw.is_some_and(|v| v["projection"] == "orthographic") && node.camera.is_none();
        if node.camera.is_some() || ortho {
            let (_, rotation, position) = matrix.to_scale_rotation_translation();
            let id = raw
                .and_then(|raw| raw["id"].as_str())
                .or(entity.name.as_deref())
                .unwrap_or(&entity.id);
            let lens = node
                .camera
                .map(|lens| lens.fov_degrees)
                .or_else(|| raw.and_then(|v| v["lens"].as_f64()).map(|n| n as f32))
                .unwrap_or(55.);
            cameras.insert(
                id.to_owned(),
                CameraShot {
                    position,
                    rotation,
                    lens_degrees: lens,
                    orthographic: ortho,
                    ortho_height: lens,
                },
            );
        }
    }

    let mut environment: Environment = scene
        .settings
        .get("environment")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();

    // Preserve extensions from Bevy documents while honoring editor overrides.
    if scene
        .settings
        .contains_key(astrae_assets::authoring::native::ENVIRONMENT)
    {
        let env = lighting.environment;
        environment.ambient_color = env.ambient_color;
        environment.ambient_brightness = env.ambient / 0.004;
        environment.exposure_ev100 = astrae_assets::lighting::BEVY_NEUTRAL_EV100 - env.exposure;
        environment.hdri_background = env.background;
        environment.fog = env.fog;
        environment.hdri_rotation = env.rotation_degrees;
        environment.hdri_brightness = env.intensity * 1000.;
        environment.hdri = None;
        environment.hdri_asset = env.map.map(|asset| {
            let resolved =
                astrae_assets::authoring::resolve_asset_ref(root, &asset, env.map_uid.as_deref())
                    .unwrap_or(asset);
            astrae_render::hdri::PanoramaAsset { asset: resolved }
        });
    }
    if !environment.shadows {
        for light in &mut lights {
            light.contact_shadows = false;
        }
    }

    let environment_maps =
        match astrae_render::hdri::load(root, environment.hdri_asset.as_ref(), environment.hdri) {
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
        pivot_parts,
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

pub mod prop;

#[cfg(test)]
#[path = "../../../ai-tests/level.rs"]
mod tests;
