//! Lightweight collision queries for fixed-step systems. No physics world required.
use glam::Vec3;

/// An axis-aligned box for kinematic motion and short-range queries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    min: Vec3,
    max: Vec3,
}

impl Aabb {
    /// Construct from a center and nonnegative half-extents in world units.
    pub fn new(center: Vec3, half: Vec3) -> Self {
        Self {
            min: center - half,
            max: center + half,
        }
    }

    /// Contact at a face, edge, or corner alone does not count as overlap.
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
    /// Axis must be 0 (X), 1 (Y), or 2 (Z). Assumes no initial penetration.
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

    /// First contact along a unit ray within the inclusive range, or zero from inside.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_speed_motion_stops_in_both_directions_and_slides_along_contacts() {
        let wall = Aabb::new(Vec3::ZERO, Vec3::ONE);
        let left = Aabb::new(-Vec3::X * 3.0, Vec3::ONE);
        let right = Aabb::new(Vec3::X * 3.0, Vec3::ONE);
        let travel = left.sweep_axis(wall, 0, 50.0);
        assert!((0.999..=1.0).contains(&travel));
        assert_eq!(right.sweep_axis(wall, 0, -50.0), -travel);
        let touching = Aabb::new(Vec3::X * 2.0, Vec3::ONE);
        assert!(!touching.overlaps(wall));
        assert_eq!(touching.sweep_axis(wall, 2, 3.0), 3.0);
        assert_eq!(touching.sweep_axis(wall, 0, -3.0), 0.0);
        assert!(left.union(right).overlaps(wall));
    }

    #[test]
    fn ray_checks_range_parallel_slabs_and_starts_inside() {
        let bounds = Aabb::new(Vec3::ZERO, Vec3::ONE);
        let start = Vec3::Z * 3.0;
        assert_eq!(bounds.ray_distance(start, -Vec3::Z, 2.0), Some(2.0));
        assert_eq!(bounds.ray_distance(start, -Vec3::Z, 1.9), None);
        assert_eq!(bounds.ray_distance(start, Vec3::X, 10.0), None);
        assert_eq!(bounds.ray_distance(Vec3::ZERO, Vec3::Y, 1.0), Some(0.0));
    }
}
