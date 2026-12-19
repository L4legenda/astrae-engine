pub(crate) use astrae_physics::{FixedClock as GameLoop, STEP_SECONDS as STEP};
use glam::Vec3;

#[derive(Clone, Copy, Default)]
pub(crate) struct Controls {
    pub movement: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fast: bool,
    pub interact: bool,
}
