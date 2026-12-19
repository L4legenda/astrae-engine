use std::time::Instant;

#[derive(Default)]
pub(super) struct Repaint {
    deadline: Option<Instant>,
    occluded: bool,
}

impl Repaint {
    pub(super) fn request(&mut self, at: Instant) {
        if !self.occluded {
            self.deadline = Some(self.deadline.map_or(at, |old| old.min(at)));
        }
    }

    pub(super) fn set_occluded(&mut self, occluded: bool, now: Instant) {
        self.occluded = occluded;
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
    use std::time::Duration;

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
