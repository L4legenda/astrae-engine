use glam::Vec3;

#[derive(Clone, Copy)]
pub(crate) struct Aabb {
    min: Vec3,
    max: Vec3,
}

impl Aabb {
    pub fn new(center: Vec3, half: Vec3) -> Self {
        Self {
            min: center - half,
            max: center + half,
        }
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.min.cmplt(other.max).all() && self.max.cmpgt(other.min).all()
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// Limit motion on one axis while allowing travel parallel to a touching face.
    pub fn sweep_axis(self, other: Self, axis: usize, delta: f32) -> f32 {
        for side in [(axis + 1) % 3, (axis + 2) % 3] {
            if self.max[side] <= other.min[side] || self.min[side] >= other.max[side] {
                return delta;
            }
        }
        if delta > 0.0 && self.max[axis] <= other.min[axis] {
            delta.min((other.min[axis] - self.max[axis] - 0.0001).max(0.0))
        } else if delta < 0.0 && self.min[axis] >= other.max[axis] {
            delta.max((other.max[axis] - self.min[axis] + 0.0001).min(0.0))
        } else {
            delta
        }
    }

    pub fn ray_distance(self, origin: Vec3, direction: Vec3, range: f32) -> Option<f32> {
        let mut enter = 0.0_f32;
        let mut exit = range;
        for axis in 0..3 {
            if direction[axis].abs() < 1e-6 {
                if origin[axis] < self.min[axis] || origin[axis] > self.max[axis] {
                    return None;
                }
                continue;
            }
            let a = (self.min[axis] - origin[axis]) / direction[axis];
            let b = (self.max[axis] - origin[axis]) / direction[axis];
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
        }
        (enter <= exit).then_some(enter)
    }
}
