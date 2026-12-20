use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

/// Startup options for the built-in player. Standalone games own their window.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlayerWindow {
    pub width: u32,
    pub height: u32,
    pub mode: WindowMode,
    pub resizable: bool,
    pub vsync: bool,
}

impl Default for PlayerWindow {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            mode: WindowMode::Windowed,
            resizable: true,
            vsync: true,
        }
    }
}

impl PlayerWindow {
    pub const WIDTH: std::ops::RangeInclusive<u32> = 320..=7680;
    pub const HEIGHT: std::ops::RangeInclusive<u32> = 180..=4320;

    pub fn validate(self) -> Result<()> {
        ensure!(
            Self::WIDTH.contains(&self.width),
            "Ширина окна должна быть от 320 до 7680"
        );
        ensure!(
            Self::HEIGHT.contains(&self.height),
            "Высота окна должна быть от 180 до 4320"
        );
        Ok(())
    }
}
