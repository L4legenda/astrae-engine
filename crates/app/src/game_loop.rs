use glam::Vec3;

const TICKS_PER_SECOND: f64 = 60.0;
/// Fixed simulation step shared by the windowed loop and headless sessions.
pub(crate) const STEP: f64 = 1.0 / TICKS_PER_SECOND;
const MAX_STEPS: usize = 8;

#[derive(Clone, Copy, Default)]
pub(crate) struct Controls {
    pub movement: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fast: bool,
    pub interact: bool,
}

#[derive(Default)]
pub(crate) struct GameLoop {
    remaining: f64,
}

impl GameLoop {
    pub fn advance(&mut self, elapsed: f64, mut tick: impl FnMut(f32)) -> f32 {
        self.remaining = (self.remaining + elapsed).min(STEP * MAX_STEPS as f64);
        let steps = ((self.remaining / STEP).floor() as usize).min(MAX_STEPS);
        self.remaining = (self.remaining - STEP * steps as f64).max(0.0);
        for _ in 0..steps {
            tick(STEP as f32);
        }
        (self.remaining / STEP) as f32
    }

    pub fn reset(&mut self) {
        self.remaining = 0.0;
    }
}
