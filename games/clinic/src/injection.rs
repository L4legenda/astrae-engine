//! Syringe and vial state for the 3D filling view.

pub const CAPACITY: f32 = 5.0;
pub const TARGET: f32 = 3.0;
pub const TOLERANCE: f32 = 0.1;

pub const INITIAL_SOLUTION: f32 = 10.0;
pub const PLUNGER_TRAVEL: f32 = 0.0585;

pub struct Injection {
    open: bool,
    pub docked: bool,
    pub aligning: bool,
    chamber: f32,
    volume: f32,
    vial_volume: f32,
    spilled: f32,
    reset_requested: bool,
}

impl Injection {
    pub fn new() -> Self {
        Self {
            open: false,
            docked: false,
            aligning: false,
            chamber: 0.0,
            volume: 0.0,
            vial_volume: INITIAL_SOLUTION,
            spilled: 0.0,
            reset_requested: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn reset(&mut self) {
        self.chamber = 0.0;
        self.volume = 0.0;
        self.vial_volume = INITIAL_SOLUTION;
        self.docked = false;
        self.aligning = false;
        self.spilled = 0.0;
        self.reset_requested = true;
    }

    pub fn take_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset_requested)
    }

    pub fn ready(&self) -> bool {
        (self.volume - TARGET).abs() <= TOLERANCE
    }

    pub fn chamber(&self) -> f32 {
        self.chamber
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn vial_fraction(&self) -> f32 {
        self.vial_volume / INITIAL_SOLUTION
    }

    /// Returns true when the dose enters the target range.
    pub fn set_chamber(&mut self, chamber: f32) -> bool {
        let was_ready = self.ready();
        let chamber = chamber.clamp(0.0, CAPACITY);
        let delta = chamber - self.chamber;
        if delta > 0.0 && self.docked {
            let transfer = delta.min(self.vial_volume);
            self.volume += transfer;
            self.vial_volume -= transfer;
        } else if delta < 0.0 {
            let expelled = (-delta).min(self.volume);
            self.volume -= expelled;
            if self.docked {
                self.vial_volume += expelled;
            } else {
                self.spilled += expelled;
            }
        }
        self.chamber = chamber;
        self.ready() && !was_ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dose_ready_band_matches_the_target() {
        let mut injection = Injection::new();
        injection.open();
        assert!(!injection.ready());
        injection.docked = true;
        injection.set_chamber(2.8);
        assert!(!injection.ready());
        assert!(injection.set_chamber(3.0));
        assert!(injection.ready());
        assert!(!injection.set_chamber(3.09));
        assert!(injection.ready());
        injection.set_chamber(3.2);
        assert!(!injection.ready());
        injection.reset();
        assert_eq!(injection.volume(), 0.0);
    }

    #[test]
    fn plunger_transfers_liquid_only_through_a_connected_vial() {
        let mut injection = Injection::new();
        injection.set_chamber(2.0);
        assert_eq!(injection.volume(), 0.0);
        injection.set_chamber(0.0);
        injection.docked = true;
        injection.set_chamber(3.0);
        assert_eq!(injection.volume(), 3.0);
        assert_eq!(injection.vial_volume, 7.0);
        injection.set_chamber(2.0);
        assert_eq!(injection.vial_volume, 8.0);
        injection.docked = false;
        injection.set_chamber(1.0);
        assert_eq!(injection.volume(), 1.0);
        assert_eq!(injection.vial_volume, 8.0);
    }
}
