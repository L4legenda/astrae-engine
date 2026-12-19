//! Fixed simulation ticks shared by the runtime and optional physics module.

/// Duration of the fixed tick shared by headless and windowed applications.
pub const STEP_SECONDS: f64 = 1.0 / 60.0;
pub const STEP: f32 = STEP_SECONDS as f32;
const MAX_STEPS: usize = 8;

/// Convert elapsed wall time to fixed ticks, bounding catch-up after a stall.
#[derive(Default)]
pub struct FixedClock {
    remaining: f64,
}

impl FixedClock {
    /// Returns the tick count and interpolation fraction for the next draw.
    pub fn ticks(&mut self, elapsed: f64) -> (usize, f32) {
        self.remaining = (self.remaining + elapsed.max(0.0)).min(STEP_SECONDS * MAX_STEPS as f64);
        // Snap rounding error at tick boundaries (e.g. 144 frames at 144 Hz).
        let steps =
            ((self.remaining / STEP_SECONDS + 8.0 * f64::EPSILON).floor() as usize).min(MAX_STEPS);
        self.remaining = (self.remaining - STEP_SECONDS * steps as f64).max(0.0);
        (steps, (self.remaining / STEP_SECONDS) as f32)
    }

    pub fn advance(&mut self, elapsed: f64, mut tick: impl FnMut(f32)) -> f32 {
        let (steps, alpha) = self.ticks(elapsed);
        for _ in 0..steps {
            tick(STEP);
        }
        alpha
    }

    pub fn reset(&mut self) {
        self.remaining = 0.0;
    }
}
