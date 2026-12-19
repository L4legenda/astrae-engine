//! Walk navigation on the XZ plane. The office uses the original 47×34 grid
//! with its 14 furniture boxes; the corridor and toilet use the collision
//! shapes exported from Godot (bundled as `assets/navigation/*.json`).

use std::collections::VecDeque;

use crate::scene::RoomEdits;
use glam::{Mat3, Mat4, Quat, Vec2, Vec3, Vec3Swizzles};
use serde::Deserialize;

use crate::rooms::Room;

pub use astrae_navigation::{NavGrid as RoomNav, Rect2, first_box_hit, ray_box};
#[derive(Deserialize)]
struct RawObstacle {
    node: Option<String>,
    center: [f32; 3],
    half_size: [f32; 3],
}

pub fn room_nav(room: Room, edits: &RoomEdits) -> RoomNav {
    let (min, max, floors, clearance, step, source): (_, _, Vec<Rect2>, _, _, &str) = match room {
        Room::Corridor => (
            Vec2::new(-10.0, -8.0),
            Vec2::new(8.0, 2.0),
            vec![
                Rect2::new(-9.68, -1.68, 7.68, 1.68),
                Rect2::new(4.32, -7.68, 7.68, 1.68),
            ],
            0.30,
            0.15,
            include_str!("../assets/navigation/corridor.json"),
        ),
        Room::Toilet => (
            Vec2::new(-3.0, -3.5),
            Vec2::new(3.0, 3.5),
            vec![Rect2::new(-2.66, -3.16, 2.66, 3.16)],
            0.26,
            0.10,
            include_str!("../assets/navigation/toilet.json"),
        ),
        Room::Office => unreachable!("the office owns its gameplay navigation"),
    };
    let mut blockers: Vec<Rect2> = serde_json::from_str::<Vec<RawObstacle>>(source)
        .expect("bundled room collision data is valid")
        .into_iter()
        .filter(|shape| {
            shape
                .node
                .as_ref()
                .is_none_or(|name| !edits.deleted.contains(name))
        })
        .map(|shape| {
            let mut center = Vec3::from(shape.center);
            let mut half = Vec3::from(shape.half_size);
            if let Some(delta) = shape.node.as_ref().and_then(|name| edits.moved.get(name)) {
                center = delta.transform_point3(center);
                half = Mat3::from_mat4(*delta).abs() * half;
            }
            Rect2::from_center_size(center.xz(), (half.xz() + Vec2::splat(clearance)) * 2.0)
        })
        .collect();
    blockers.extend(edits.placed.iter().filter_map(|&(pose, half)| {
        let center = pose.w_axis.truncate();
        let half = Mat3::from_mat4(pose).abs() * half;
        (center.y + half.y > 0.08 && center.y - half.y < 1.8).then(|| {
            Rect2::from_center_size(center.xz(), (half.xz() + Vec2::splat(clearance)) * 2.0)
        })
    }));
    RoomNav::new(min, max, step, floors, blockers).expect("valid room grid")
}

struct Obstacle {
    center: Vec3,
    half_size: Vec3,
    yaw: f32,
}

impl Obstacle {
    const fn new(center: [f32; 3], half_size: [f32; 3], yaw: f32) -> Self {
        Self {
            center: Vec3::from_array(center),
            half_size: Vec3::from_array(half_size),
            yaw,
        }
    }
}

// World centers, scaled local half extents and yaw from the original BoxShape3D
// colliders (Testing/doctor_office_environment.tscn + placed robe rack).
const OFFICE_OBSTACLES: [Obstacle; 14] = [
    Obstacle::new(
        [2.0025, 1.21715, -2.940195],
        [0.581996, 1.21715, 0.127967],
        0.0,
    ),
    Obstacle::new(
        [-2.289297, 0.592305, -2.429369],
        [0.994784, 0.598808, 0.539853],
        0.0,
    ),
    Obstacle::new(
        [-2.588517, 0.701845, -1.467539],
        [0.38415, 0.701712, 0.436078],
        0.0,
    ),
    Obstacle::new(
        [-0.108379, 0.653726, -2.633126],
        [0.296391, 0.653726, 0.351582],
        0.0,
    ),
    Obstacle::new(
        [-0.853136, 0.653726, -2.615587],
        [0.296391, 0.653726, 0.351582],
        0.0,
    ),
    Obstacle::new(
        [-1.603748, 0.541519, 2.311798],
        [1.467603, 0.541519, 0.599209],
        0.0,
    ),
    Obstacle::new(
        [-3.350355, 1.474948, 2.228059],
        [0.672104, 1.474948, 0.296856],
        std::f32::consts::FRAC_PI_2,
    ),
    Obstacle::new(
        [0.671489, 0.497199, 2.324968],
        [0.511577, 0.497199, 0.362765],
        -0.018993,
    ),
    Obstacle::new(
        [3.571929, 0.852306, 0.454102],
        [0.306177, 0.85235, 0.38157],
        std::f32::consts::FRAC_PI_2,
    ),
    Obstacle::new(
        [3.513804, 0.480982, 1.611731],
        [0.65, 0.480982, 0.46207],
        std::f32::consts::FRAC_PI_2,
    ),
    Obstacle::new(
        [3.649965, 0.781806, -0.304593],
        [0.194268, 0.781806, 0.194268],
        std::f32::consts::FRAC_PI_2,
    ),
    Obstacle::new(
        [-3.673672, 0.14531, -2.441538],
        [0.343741, 0.14531, 0.318876],
        0.349066,
    ),
    Obstacle::new(
        [-3.641622, 0.279267, 0.552505],
        [0.215366, 0.279267, 0.241526],
        -1.567881,
    ),
    Obstacle::new([3.18, 1.03, -2.5], [0.41, 1.03, 0.39], 0.0),
];

const OFFICE_CLEARANCE: f32 = 0.32;
const OFFICE_MIN: Vec2 = Vec2::new(-3.7, -2.7);
const OFFICE_MAX: Vec2 = Vec2::new(3.7, 2.7);
const OFFICE_COLUMNS: usize = 47;
const OFFICE_ROWS: usize = 34;
const OFFICE_CELL_COUNT: usize = OFFICE_COLUMNS * OFFICE_ROWS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObstacleKind {
    Door,
    Desk,
    Chair,
    RobeRack,
    Other,
}

const OBSTACLE_NAMES: [&str; OFFICE_OBSTACLES.len()] = [
    "EntranceDoor",
    "DoctorDesk",
    "DoctorChair",
    "VisitorChair_Left",
    "VisitorChair_Right",
    "ExaminationCouch",
    "PrivacyScreen",
    "MedicalTrolley",
    "RecordsCabinet",
    "MedicalCabinet",
    "WaterDispenser",
    "OfficePlant",
    "WasteBin",
    "RobeRack",
];

struct CollisionBox {
    kind: ObstacleKind,
    center: Vec3,
    half_size: Vec3,
    rotation: Quat,
}

impl CollisionBox {
    fn new(pose: Mat4, half_size: Vec3, kind: ObstacleKind) -> Self {
        let (_, rotation, center) = pose.to_scale_rotation_translation();
        let rotation = rotation.normalize();
        // Non-uniformly scaled parents can skew the authored box.
        let axes = Mat3::from_quat(rotation.inverse()) * Mat3::from_mat4(pose);
        Self {
            kind,
            center,
            rotation,
            half_size: axes.abs() * half_size,
        }
    }

    fn navigation_bounds(&self) -> Option<Rect2> {
        let rotated = Mat3::from_quat(self.rotation).abs() * self.half_size;
        if self.center.y + rotated.y <= 0.08 || self.center.y - rotated.y >= 1.8 {
            return None;
        }
        let center = Vec2::new(self.center.x, self.center.z);
        let extent = Vec2::new(rotated.x, rotated.z) + Vec2::splat(OFFICE_CLEARANCE);
        Some(Rect2 {
            min: center - extent,
            max: center + extent,
        })
    }
}

pub struct OfficeNav {
    boxes: Vec<CollisionBox>,
    blockers: Vec<(Vec2, Vec2)>,
    blocked_cells: [bool; OFFICE_CELL_COUNT],
}

impl Default for OfficeNav {
    fn default() -> Self {
        Self::from_edits(&RoomEdits::default())
    }
}

impl OfficeNav {
    pub fn from_edits(edits: &RoomEdits) -> Self {
        let mut boxes: Vec<_> = OFFICE_OBSTACLES
            .iter()
            .zip(OBSTACLE_NAMES)
            .filter(|(_, name)| !edits.deleted.contains(*name))
            .map(|(source, name)| {
                let kind = match name {
                    "EntranceDoor" => ObstacleKind::Door,
                    "DoctorDesk" => ObstacleKind::Desk,
                    "DoctorChair" => ObstacleKind::Chair,
                    "RobeRack" => ObstacleKind::RobeRack,
                    _ => ObstacleKind::Other,
                };
                let rotation = Quat::from_rotation_y(source.yaw);
                if let Some(delta) = edits.moved.get(name) {
                    let pose = *delta * Mat4::from_rotation_translation(rotation, source.center);
                    CollisionBox::new(pose, source.half_size, kind)
                } else {
                    CollisionBox {
                        kind,
                        center: source.center,
                        half_size: source.half_size,
                        rotation,
                    }
                }
            })
            .collect();
        boxes.extend(
            edits
                .placed
                .iter()
                .map(|&(pose, half)| CollisionBox::new(pose, half, ObstacleKind::Other)),
        );
        let blockers: Vec<_> = boxes
            .iter()
            .filter_map(CollisionBox::navigation_bounds)
            .map(|rect| (rect.min, rect.max))
            .collect();
        let blocked_cells = std::array::from_fn(|index| {
            let (cell_min, cell_max) = office_cell_bounds(index);
            let cell = Rect2 {
                min: cell_min,
                max: cell_max,
            };
            blockers
                .iter()
                .any(|(min, max)| cell.overlaps_bounds(*min, *max))
        });
        Self {
            boxes,
            blockers,
            blocked_cells,
        }
    }
}

fn office_cell_bounds(index: usize) -> (Vec2, Vec2) {
    let step = (OFFICE_MAX - OFFICE_MIN) / Vec2::new(OFFICE_COLUMNS as f32, OFFICE_ROWS as f32);
    let min = OFFICE_MIN
        + step
            * Vec2::new(
                (index % OFFICE_COLUMNS) as f32,
                (index / OFFICE_COLUMNS) as f32,
            );
    (min, min + step)
}

fn office_cell_center(index: usize) -> Vec2 {
    let (min, max) = office_cell_bounds(index);
    (min + max) * 0.5
}

impl OfficeNav {
    pub fn closest_walkable(&self, point: Vec2) -> Option<Vec2> {
        if !point.is_finite() {
            return None;
        }
        (0..OFFICE_CELL_COUNT)
            .filter(|&index| !self.blocked_cells[index])
            .map(|index| {
                let (min, max) = office_cell_bounds(index);
                let rect = Rect2 { min, max };
                (index, rect.clamp(point))
            })
            .min_by(|a, b| {
                point
                    .distance_squared(a.1)
                    .total_cmp(&point.distance_squared(b.1))
            })
            .map(|(_, point)| point)
    }

    fn clear_segment(&self, from: Vec2, to: Vec2) -> bool {
        self.blockers.iter().all(|(min, max)| {
            first_box_hit(
                from.to_array(),
                (to - from).to_array(),
                min.to_array(),
                max.to_array(),
                1.0,
            )
            .is_none()
        })
    }

    pub fn is_walkable(&self, point: Vec2) -> bool {
        point.cmpge(OFFICE_MIN).all()
            && point.cmple(OFFICE_MAX).all()
            && self
                .blockers
                .iter()
                .all(|(min, max)| !(point.cmpge(*min).all() && point.cmple(*max).all()))
    }

    /// Route on the office XZ plane, starting point omitted.
    pub fn path(&self, start: Vec2, goal: Vec2) -> Option<Vec<Vec2>> {
        if !self.is_walkable(start) {
            return None;
        }
        let first = self
            .closest_walkable(start)
            .and_then(|point| self.closest_cell_index(point))?;
        let goal_cell = self.closest_walkable(goal)?;
        let last = self.closest_cell_index(goal_cell)?;
        if start.distance_squared(goal_cell) <= f32::EPSILON {
            return Some(Vec::new());
        }
        if self.clear_segment(start, goal_cell) {
            return Some(vec![goal_cell]);
        }
        let mut predecessors = [usize::MAX; OFFICE_CELL_COUNT];
        let mut queue = VecDeque::from([first]);
        predecessors[first] = first;
        while let Some(index) = queue.pop_front() {
            if index == last {
                break;
            }
            let x = index % OFFICE_COLUMNS;
            let z = index / OFFICE_COLUMNS;
            for neighbor in [
                (x > 0).then(|| index - 1),
                (x + 1 < OFFICE_COLUMNS).then(|| index + 1),
                (z > 0).then(|| index - OFFICE_COLUMNS),
                (z + 1 < OFFICE_ROWS).then(|| index + OFFICE_COLUMNS),
            ]
            .into_iter()
            .flatten()
            {
                if !self.blocked_cells[neighbor] && predecessors[neighbor] == usize::MAX {
                    predecessors[neighbor] = index;
                    queue.push_back(neighbor);
                }
            }
        }
        if predecessors[last] == usize::MAX {
            return None;
        }
        let mut waypoints = vec![goal_cell];
        let mut index = last;
        loop {
            waypoints.push(office_cell_center(index));
            if index == first {
                break;
            }
            index = predecessors[index];
        }
        waypoints.reverse();
        let mut route = Vec::new();
        let mut previous = start;
        let mut next = 0;
        while next < waypoints.len() {
            let farthest = (next..waypoints.len())
                .rev()
                .find(|&index| self.clear_segment(previous, waypoints[index]))?;
            previous = waypoints[farthest];
            if route.last().copied().unwrap_or(start) != previous {
                route.push(previous);
            }
            next = farthest + 1;
        }
        Some(route)
    }

    fn closest_cell_index(&self, point: Vec2) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for index in 0..OFFICE_CELL_COUNT {
            if self.blocked_cells[index] {
                continue;
            }
            let (min, max) = office_cell_bounds(index);
            let clamped = Rect2 { min, max }.clamp(point);
            let distance = point.distance_squared(clamped);
            if best.is_none_or(|(_, previous)| distance < previous) {
                best = Some((index, distance));
            }
        }
        best.map(|(index, _)| index)
    }

    /// Nearest original (unexpanded) furniture hit and its interaction kind.
    pub fn hit_obstacle(
        &self,
        origin: Vec3,
        direction: Vec3,
        limit: f32,
    ) -> Option<(f32, ObstacleKind, usize)> {
        self.boxes
            .iter()
            .enumerate()
            .filter_map(|(index, obstacle)| {
                let local_rotation = obstacle.rotation.inverse();
                let origin = local_rotation * (origin - obstacle.center);
                let direction = local_rotation * direction;
                let hit = first_box_hit(
                    origin.to_array(),
                    direction.to_array(),
                    (-obstacle.half_size).to_array(),
                    obstacle.half_size.to_array(),
                    limit,
                )?;
                Some((hit, obstacle.kind, index))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_spawn_reaches_chair_approach() {
        let nav = OfficeNav::default();
        let spawn = Vec2::new(1.902_831_4, -2.470_508);
        let approach = Vec2::new(-2.410_949, -2.048_416);
        let route = nav.path(spawn, approach).expect("reachable");
        let last = *route.last().expect("route has waypoints");
        assert!(last.distance(Vec2::new(-1.810_638, -1.429_412)) < 0.000_01);
        assert!(nav.is_walkable(last));
    }

    #[test]
    fn office_route_goes_around_doctor_chair() {
        let nav = OfficeNav::default();
        let start = Vec2::new(-3.5, -1.35);
        let goal = Vec2::new(-0.8, -1.35);
        let route = nav.path(start, goal).expect("connected");
        assert_eq!(route.last(), Some(&goal));
        assert!(route.len() > 1);
    }

    #[test]
    fn moved_deleted_and_new_obstacles_update_navigation() {
        let mut edits = RoomEdits::default();
        let plant = Vec2::new(2.33, 2.69);
        assert!(!room_nav(Room::Toilet, &RoomEdits::default()).contains(plant));
        edits.moved.insert(
            "CornerPlant".into(),
            Mat4::from_translation(Vec3::new(-2.33, 0.0, -2.69)),
        );
        let moved = room_nav(Room::Toilet, &edits);
        assert!(moved.contains(plant));
        assert!(!moved.contains(Vec2::ZERO));
        edits.deleted.insert("CornerPlant".into());
        edits.placed.push((
            Mat4::from_translation(Vec3::new(1.0, 0.5, 1.0)),
            Vec3::splat(0.2),
        ));
        edits.placed.push((
            Mat4::from_translation(Vec3::new(0.0, 2.5, 0.0)),
            Vec3::splat(0.2),
        ));
        let placed = room_nav(Room::Toilet, &edits);
        assert!(placed.contains(plant) && placed.contains(Vec2::ZERO));
        assert!(!placed.contains(Vec2::ONE));
    }

    #[test]
    fn corridor_arrival_can_reach_toilet_door_approach() {
        let nav = room_nav(Room::Corridor, &RoomEdits::default());
        let arrival = Vec2::new(-6.0, -1.0);
        let approach = Vec2::new(6.0, -7.0);
        let route = nav.path(arrival, approach).expect("reachable");
        assert_eq!(route.last(), Some(&approach));
    }

    #[test]
    fn toilet_arrival_can_reach_both_seats_and_exit() {
        let nav = room_nav(Room::Toilet, &RoomEdits::default());
        let arrival = Vec2::new(-1.85, 2.3);
        for goal in [
            Vec2::new(-1.35, -1.78),
            Vec2::new(1.35, -1.78),
            Vec2::new(-1.85, 2.3),
        ] {
            let route = nav.path(arrival, goal).expect("reachable");
            if goal != arrival {
                assert_eq!(route.last(), Some(&goal));
            }
        }
    }
}
