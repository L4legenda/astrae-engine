//! Shared project defaults. Session-only changes to the viewport stay in View.
use anyhow::{Result, ensure};
use astrae_assets::project::PlayerWindow;
use astrae_render::EditorShading;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub restore_tabs: bool,
    pub play_from_menu: bool,
    pub window: PlayerWindow,
    pub viewport: Viewport,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            restore_tabs: true,
            play_from_menu: false,
            window: PlayerWindow::default(),
            viewport: Viewport::default(),
        }
    }
}

impl Settings {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(self) -> Result<()> {
        self.window.validate()?;
        self.viewport.steps.validate()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Viewport {
    pub shading: Shading,
    pub grid: bool,
    pub local_space: bool,
    pub snap: bool,
    pub steps: SnapSteps,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            shading: Shading::Solid,
            grid: true,
            local_space: false,
            snap: false,
            steps: SnapSteps::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shading {
    Wire,
    Solid,
    Material,
    Lit,
}

impl From<Shading> for EditorShading {
    fn from(value: Shading) -> Self {
        match value {
            Shading::Wire => Self::Wire,
            Shading::Solid => Self::Solid,
            Shading::Material => Self::Material,
            Shading::Lit => Self::Lit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SnapSteps {
    pub movement: f32,
    pub rotation: f32,
    pub scale: f32,
}

impl Default for SnapSteps {
    fn default() -> Self {
        Self {
            movement: 0.25,
            rotation: 15.,
            scale: 0.1,
        }
    }
}

impl SnapSteps {
    pub const MOVEMENT: std::ops::RangeInclusive<f32> = 0.001..=1000.;
    pub const ROTATION: std::ops::RangeInclusive<f32> = 0.1..=180.;
    pub const SCALE: std::ops::RangeInclusive<f32> = 0.001..=10.;

    pub fn validate(self) -> Result<()> {
        ensure!(
            Self::MOVEMENT.contains(&self.movement),
            "Шаг перемещения должен быть от 0,001 до 1000"
        );
        ensure!(
            Self::ROTATION.contains(&self.rotation),
            "Шаг поворота должен быть от 0,1 до 180°"
        );
        ensure!(
            Self::SCALE.contains(&self.scale),
            "Шаг масштаба должен быть от 0,001 до 10"
        );
        Ok(())
    }
}
