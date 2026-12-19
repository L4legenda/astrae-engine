//! Floor navigation and ray queries, independent of game levels and rendering.
use glam::{Quat, Vec2, Vec3};
use std::collections::VecDeque;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect2 {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect2 {
    pub fn new(x0: f32, z0: f32, x1: f32, z1: f32) -> Self {
        Self {
            min: Vec2::new(x0.min(x1), z0.min(z1)),
            max: Vec2::new(x0.max(x1), z0.max(z1)),
        }
    }

    pub fn from_center_size(center: Vec2, size: Vec2) -> Self {
        Self {
            min: center - size * 0.5,
            max: center + size * 0.5,
        }
    }

    pub fn contains(&self, point: Vec2) -> bool {
        point.x >= self.min.x
            && point.x <= self.max.x
            && point.y >= self.min.y
            && point.y <= self.max.y
    }

    pub fn clamp(&self, point: Vec2) -> Vec2 {
        point.clamp(self.min, self.max)
    }

    pub fn overlaps_bounds(&self, min: Vec2, max: Vec2) -> bool {
        self.min.x <= max.x && self.max.x >= min.x && self.min.y <= max.y && self.max.y >= min.y
    }
}

/// Does the segment `start -> end` intersect the axis-aligned rectangle?
fn crosses(start: Vec2, end: Vec2, rect: Rect2) -> bool {
    let mut near = 0.0_f32;
    let mut far = 1.0_f32;
    for ((origin, delta), (min, max)) in start
        .to_array()
        .into_iter()
        .zip((end - start).to_array())
        .zip(rect.min.to_array().into_iter().zip(rect.max.to_array()))
    {
        if delta.abs() < 1e-7 {
            if origin < min || origin > max {
                return false;
            }
        } else {
            let a = (min - origin) / delta;
            let b = (max - origin) / delta;
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return false;
            }
        }
    }
    near <= far
}

/// Connected floor cells with character clearance.
pub struct NavGrid {
    min: Vec2,
    step: f32,
    columns: usize,
    rows: usize,
    cells: Vec<bool>,
    floors: Vec<Rect2>,
    blockers: Vec<Rect2>,
}

impl NavGrid {
    pub fn new(
        min: Vec2,
        max: Vec2,
        step: f32,
        floors: Vec<Rect2>,
        blockers: Vec<Rect2>,
    ) -> Option<Self> {
        if !step.is_finite()
            || step <= 0.0
            || !min.is_finite()
            || !max.is_finite()
            || !max.cmpgt(min).all()
        {
            return None;
        }
        let columns = ((max.x - min.x) / step).ceil() as usize;
        let rows = ((max.y - min.y) / step).ceil() as usize;
        if columns.checked_mul(rows)? > 4_000_000 {
            return None;
        }
        let mut navigation = Self {
            min,
            step,
            columns,
            rows,
            cells: Vec::new(),
            floors,
            blockers,
        };
        navigation.cells = (0..navigation.columns * navigation.rows)
            .map(|index| {
                let center = navigation.center(index);
                navigation.contains(center)
            })
            .collect();
        Some(navigation)
    }

    fn center(&self, index: usize) -> Vec2 {
        self.min
            + (Vec2::new((index % self.columns) as f32, (index / self.columns) as f32)
                + Vec2::splat(0.5))
                * self.step
    }

    fn nearest(&self, point: Vec2) -> Option<usize> {
        if !point.is_finite() {
            return None;
        }
        let walkable = self.contains(point);
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, open)| **open)
            .map(|(index, _)| (index, self.center(index).distance_squared(point)))
            .filter(|(_, distance)| *distance <= 0.45_f32.powi(2))
            .filter(|(index, _)| !walkable || self.clear(point, self.center(*index)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, distance)| *distance <= 0.45_f32.powi(2))
            .map(|(index, _)| index)
    }

    pub fn contains(&self, point: Vec2) -> bool {
        point.is_finite()
            && self.floors.iter().any(|floor| floor.contains(point))
            && self.blockers.iter().all(|blocker| !blocker.contains(point))
    }

    pub fn clear(&self, start: Vec2, end: Vec2) -> bool {
        if !start.is_finite()
            || !end.is_finite()
            || self.blockers.iter().any(|rect| crosses(start, end, *rect))
        {
            return false;
        }
        let samples = (start.distance(end) / (self.step * 0.2)).ceil().max(1.0) as usize;
        (0..=samples).all(|index| {
            let point = start.lerp(end, index as f32 / samples as f32);
            self.floors.iter().any(|floor| floor.contains(point))
        })
    }

    pub fn path(&self, start: Vec2, goal: Vec2) -> Option<Vec<Vec2>> {
        if !self.contains(start) {
            return None;
        }
        let last = self.nearest(goal)?;
        let target = if self.contains(goal) {
            goal
        } else {
            self.center(last)
        };
        if start.distance_squared(target) < 1e-8 {
            return Some(Vec::new());
        }
        if self.clear(start, target) {
            return Some(vec![target]);
        }
        let first = self.nearest(start)?;
        let mut previous = vec![usize::MAX; self.cells.len()];
        let mut queue = VecDeque::from([first]);
        previous[first] = first;
        while let Some(index) = queue.pop_front() {
            if index == last {
                break;
            }
            let (x, y) = (index % self.columns, index / self.columns);
            for next in [
                (x > 0).then(|| index - 1),
                (x + 1 < self.columns).then(|| index + 1),
                (y > 0).then(|| index - self.columns),
                (y + 1 < self.rows).then(|| index + self.columns),
            ]
            .into_iter()
            .flatten()
            {
                if self.cells[next]
                    && previous[next] == usize::MAX
                    && self.clear(self.center(index), self.center(next))
                {
                    previous[next] = index;
                    queue.push_back(next);
                }
            }
        }
        if previous[last] == usize::MAX {
            return None;
        }
        let mut cells = vec![target];
        let mut index = last;
        while index != first {
            cells.push(self.center(index));
            index = previous[index];
        }
        cells.push(self.center(first));
        cells.reverse();
        let mut path = Vec::new();
        let mut origin = start;
        let mut index = 0;
        while index < cells.len() {
            let furthest = (index..cells.len())
                .rev()
                .find(|&end| self.clear(origin, cells[end]))?;
            origin = cells[furthest];
            path.push(origin);
            index = furthest + 1;
        }
        Some(path)
    }
}

/// Ray/oriented-box intersection in the box's local frame.
pub fn ray_box(
    origin: Vec3,
    direction: Vec3,
    center: Vec3,
    half: Vec3,
    rotation: Quat,
    limit: f32,
) -> Option<f32> {
    let local_rotation = rotation.inverse();
    let origin = local_rotation * (origin - center);
    let direction = local_rotation * direction;
    first_box_hit(
        origin.to_array(),
        direction.to_array(),
        (-half).to_array(),
        half.to_array(),
        limit,
    )
}

pub fn first_box_hit<const AXES: usize>(
    origin: [f32; AXES],
    direction: [f32; AXES],
    min: [f32; AXES],
    max: [f32; AXES],
    limit: f32,
) -> Option<f32> {
    let mut enter = 0.0_f32;
    let mut leave = limit;
    for axis in 0..AXES {
        if direction[axis].abs() <= f32::EPSILON {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return None;
            }
            continue;
        }
        let near = (min[axis] - origin[axis]) / direction[axis];
        let far = (max[axis] - origin[axis]) / direction[axis];
        enter = enter.max(near.min(far));
        leave = leave.min(near.max(far));
        if enter > leave {
            return None;
        }
    }
    Some(enter)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routes_around_a_wall() {
        let floor = Rect2::new(0., 0., 8., 8.);
        let wall = Rect2::new(3., 1., 4., 6.);
        let nav = NavGrid::new(Vec2::ZERO, Vec2::splat(8.), 0.2, vec![floor], vec![wall]).unwrap();
        let mut point = Vec2::splat(2.);
        let goal = Vec2::new(6., 2.);
        assert!(!nav.clear(point, goal));
        for next in nav.path(point, goal).unwrap() {
            assert!(nav.clear(point, next));
            point = next;
        }
        assert_eq!(point, goal);
        assert!(NavGrid::new(Vec2::ZERO, Vec2::ONE, 0., vec![], vec![]).is_none());
    }
    #[test]
    fn ray_distance_respects_rotation_and_limit() {
        let hit = |limit| {
            ray_box(
                Vec3::ZERO,
                Vec3::X,
                Vec3::X * 5.,
                Vec3::new(1., 1., 2.),
                Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
                limit,
            )
        };
        assert!(hit(2.).is_none());
        assert!((hit(10.).unwrap() - 3.).abs() < 1e-5);
    }
}
