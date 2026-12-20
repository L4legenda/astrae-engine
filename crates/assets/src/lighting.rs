use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::authoring::{Document, aim_direction, relative_asset, resolve_asset_ref};

/// Legacy Bevy scenes store photometric intensities. Astrae's PBR lights
/// use one unit per thousand source units, including imported area lights.
pub fn imported_intensity(value: f32) -> f32 {
    (value * 0.001).clamp(0., 100_000.)
}

pub const BEVY_NEUTRAL_EV100: f32 = 6.0;

/// Convert camera EV100 into a relative EV offset in the same units that
/// Astrae uses for imported lights. A stop higher halves the exposure.
pub fn imported_exposure(ev100: f32) -> f32 {
    (BEVY_NEUTRAL_EV100 - ev100).clamp(-12., 12.)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightKind {
    Directional,
    Point,
    Spot,
    Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SceneLight {
    pub kind: LightKind,
    pub color: [f32; 3],
    pub intensity: f32,
    pub range: f32,
    pub shadows: bool,
    pub inner_angle_degrees: f32,
    pub outer_angle_degrees: f32,
    pub width: f32,
    pub height: f32,
}

impl SceneLight {
    pub fn new(kind: LightKind) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }

    pub fn at(self, id: u64, pose: Mat4) -> WorldLight {
        WorldLight {
            id,
            light: self,
            position: pose.w_axis.truncate(),
            direction: aim_direction(pose),
            right: pose.x_axis.truncate().normalize_or_zero(),
            up: pose.y_axis.truncate().normalize_or_zero(),
        }
    }

    pub(crate) fn validate(self) -> Result<()> {
        ensure!(
            self.color.iter().all(|value| (0. ..=1.).contains(value))
                && (0. ..=100_000.).contains(&self.intensity)
                && (0.01..=10_000.).contains(&self.range)
                && (0. ..=self.outer_angle_degrees).contains(&self.inner_angle_degrees)
                && (0.1..=89.).contains(&self.outer_angle_degrees)
                && (0.01..=1000.).contains(&self.width)
                && (0.01..=1000.).contains(&self.height),
            "invalid scene light"
        );
        Ok(())
    }
}

impl Default for SceneLight {
    fn default() -> Self {
        Self {
            kind: LightKind::Point,
            color: [1.; 3],
            intensity: 3.,
            range: 12.,
            shadows: false,
            inner_angle_degrees: 20.,
            outer_angle_degrees: 35.,
            width: 1.,
            height: 1.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DistanceFog {
    pub enabled: bool,
    pub color: [f32; 3],
    pub start: f32,
    pub density: f32,
}
impl Default for DistanceFog {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [0.65, 0.72, 0.8],
            start: 0.,
            density: 0.04,
        }
    }
}
impl DistanceFog {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
    pub fn uniform(self) -> [f32; 4] {
        let [r, g, b] = self.color;
        [r, g, b, if self.enabled { self.density } else { 0. }]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Environment {
    pub map: Option<PathBuf>,
    pub map_uid: Option<String>,
    pub ambient: f32,
    pub ambient_color: [f32; 3],
    /// Exposure in EV.
    pub exposure: f32,
    pub intensity: f32,
    pub rotation_degrees: f32,
    pub background: bool,
    #[serde(skip_serializing_if = "DistanceFog::is_default")]
    pub fog: DistanceFog,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            map: None,
            map_uid: None,
            ambient: 0.35,
            ambient_color: [1.; 3],
            exposure: 0.,
            intensity: 1.,
            rotation_degrees: 0.,
            background: false,
            fog: DistanceFog::default(),
        }
    }
}

impl Environment {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.map.as_deref().is_none_or(relative_asset)
                && (0. ..=8.).contains(&self.ambient)
                && self
                    .ambient_color
                    .iter()
                    .all(|value| (0. ..=1.).contains(value))
                && (-12. ..=12.).contains(&self.exposure)
                && (0. ..=32.).contains(&self.intensity)
                && self.rotation_degrees.is_finite()
                && self.fog.color.iter().all(|v| (0. ..=1.).contains(v))
                && (0. ..=100_000.).contains(&self.fog.start)
                && (0. ..=100.).contains(&self.fog.density),
            "invalid scene environment"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldLight {
    pub id: u64,
    pub position: Vec3,
    pub direction: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub light: SceneLight,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lighting {
    pub environment: Environment,
    pub lights: Vec<WorldLight>,
}

impl Lighting {
    pub fn needs_pbr(&self) -> bool {
        let env = &self.environment;
        env.map.is_some()
            || env.fog.enabled
            || env.ambient != Environment::default().ambient
            || env.ambient_color != [1.; 3]
            || env.exposure != 0.
            || !self.lights.is_empty()
    }
}

impl Document {
    pub fn lighting(&self, poses: &HashMap<u64, (Mat4, bool)>) -> Lighting {
        let lights = self
            .nodes
            .iter()
            .filter_map(|node| {
                let light = node.light?;
                let &(pose, visible) = poses.get(&node.id)?;
                visible.then(|| light.at(node.id, pose))
            })
            .collect();
        Lighting {
            environment: self.environment.clone(),
            lights,
        }
    }
}

impl Lighting {
    pub fn resolve_environment(&mut self, root: &Path) -> Result<()> {
        if let Some(path) = &mut self.environment.map {
            *path = resolve_asset_ref(root, path, self.environment.map_uid.as_deref())?;
        }
        Ok(())
    }
}
