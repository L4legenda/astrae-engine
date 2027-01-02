//! Bounded frame history. Only sort samples when a visible readout needs updating.
pub(super) const SAMPLES: usize = 120;

#[derive(Default, Clone, Copy)]
pub(super) struct Summary {
    pub fps: f32,
    pub average: f32,
    pub p95: f32,
}

pub(super) struct History {
    values: [f32; SAMPLES],
    next: usize,
    len: usize,
    elapsed: f32,
    cached: Option<Summary>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            values: [0.; SAMPLES],
            next: 0,
            len: 0,
            elapsed: 0.,
            cached: None,
        }
    }
}

impl History {
    pub fn push(&mut self, ms: f32) {
        if !ms.is_finite() || ms <= 0. {
            return;
        }
        self.values[self.next] = ms;
        self.next = (self.next + 1) % SAMPLES;
        self.len = (self.len + 1).min(SAMPLES);
        self.elapsed += ms;
    }

    pub fn samples(&self) -> impl Iterator<Item = f32> + '_ {
        let start = if self.len == SAMPLES { self.next } else { 0 };
        self.values[start..self.len]
            .iter()
            .chain(&self.values[..start])
            .copied()
    }

    pub fn summary(&mut self) -> Option<Summary> {
        if self.len != 0 && (self.cached.is_none() || self.elapsed >= 250.) {
            let mut copy = self.values;
            let samples = &mut copy[..self.len];
            let average = samples.iter().sum::<f32>() / self.len as f32;
            let rank = (self.len * 95).div_ceil(100) - 1;
            let p95 = *samples.select_nth_unstable_by(rank, f32::total_cmp).1;
            self.cached = Some(Summary {
                fps: 1000. / average,
                average,
                p95,
            });
            self.elapsed = 0.;
        }
        self.cached
    }
}
