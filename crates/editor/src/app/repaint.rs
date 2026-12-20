use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Repaint {
    deadline: Option<Instant>,
    occluded: bool,
    surface_probe: Option<Instant>,
}

impl Repaint {
    pub(super) fn request(&mut self, at: Instant) {
        if !self.occluded {
            let at = self.surface_probe.map_or(at, |probe| probe.max(at));
            self.deadline = Some(self.deadline.map_or(at, |old| old.min(at)));
        }
    }

    pub(super) fn set_occluded(&mut self, occluded: bool, now: Instant) {
        self.occluded = occluded;
        self.surface_probe = None;
        if occluded {
            self.deadline = None;
        } else {
            self.request(now);
        }
    }

    pub(super) fn visible(&self) -> bool {
        !self.occluded
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub(super) fn begin_frame(&mut self) {
        self.deadline = None;
        self.surface_probe = None;
    }

    /// Metal can report occlusion without a matching winit event, e.g. on
    /// startup behind the lock screen. Coalesce animation and worker wakeups
    /// into a visibility probe. Direct input and focus still wake immediately.
    pub(super) fn surface_hidden(&mut self, now: Instant) {
        let probe = now + Duration::from_millis(250);
        self.surface_probe = Some(probe);
        self.deadline = Some(probe);
    }

    pub(super) fn take_due(&mut self, now: Instant) -> bool {
        let due = self.deadline.is_some_and(|at| at <= now);
        if due {
            self.deadline = None;
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_surface_throttles_animation_until_the_next_probe_or_focus() {
        let mut repaint = Repaint::default();
        let now = Instant::now();
        repaint.surface_hidden(now);
        repaint.request(now);
        repaint.request(now + Duration::from_millis(33));
        let probe = now + Duration::from_millis(250);
        assert_eq!(repaint.deadline(), Some(probe));
        assert!(!repaint.take_due(now));
        assert!(repaint.take_due(probe));
        repaint.begin_frame();
        repaint.request(probe);
        assert!(repaint.take_due(probe));

        repaint.surface_hidden(probe);
        repaint.set_occluded(false, probe);
        assert!(repaint.take_due(probe));
        repaint.begin_frame();
        repaint.surface_hidden(probe);
        repaint.set_occluded(true, probe);
        repaint.request(probe);
        assert_eq!(repaint.deadline(), None);
    }

    #[test]
    fn sleeps_until_requested_and_wakes_when_visible_again() {
        let now = Instant::now();
        let future = now + Duration::from_millis(33);
        let mut repaint = Repaint::default();
        assert_eq!(repaint.deadline(), None);
        repaint.request(future);
        assert!(!repaint.take_due(now));
        repaint.request(now);
        assert!(repaint.take_due(now));
        assert!(!repaint.take_due(future));
        repaint.set_occluded(true, now);
        repaint.request(now);
        assert_eq!(repaint.deadline(), None);
        repaint.set_occluded(false, future);
        assert!(repaint.take_due(future));
    }
}
