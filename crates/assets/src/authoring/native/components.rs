//! Translate native and imported camera, light and environment components.
use super::*;

pub(in crate::authoring) fn import_camera(value: &serde_json::Value) -> Option<CameraLens> {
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

pub(in crate::authoring) fn import_light(value: &serde_json::Value) -> Option<SceneLight> {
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

/// Translate Bevy scene and environment preset settings into Astrae units.
pub fn import_environment(value: &serde_json::Value) -> Option<Environment> {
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
    if let Some(fog) = value["fog"].as_object()
        && let (Some(start), Some(end), Some(rgb)) = (
            fog.get("start").and_then(|v| v.as_f64()),
            fog.get("end").and_then(|v| v.as_f64()),
            fog.get("color")
                .and_then(|v| serde_json::from_value::<[f32; 3]>(v.clone()).ok()),
        )
        && (0. ..=100_000.).contains(&start)
        && end > start
    {
        // Match the half-visibility distance of Bevy's linear fog with Astrae's exponential fog.
        environment.fog = crate::lighting::DistanceFog {
            enabled: true,
            start: start as f32,
            density: (std::f32::consts::LN_2 * 2. / (end - start) as f32).min(100.),
            color: rgb.map(|c| srgb_to_linear(c.clamp(0., 1.))),
        };
    }
    Some(environment)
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

    pub(in crate::authoring) fn native_lights_with_poses(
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
