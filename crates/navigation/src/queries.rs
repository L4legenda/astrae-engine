//! Range-limited picking against simple shapes.
use glam::{Quat, Vec3, Vec3Swizzles};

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

/// Does the ray hit an upright capsule within the given distance?
/// The base is the lowest point, height includes the two rounded caps.
pub fn hit_vertical_capsule(
    origin: Vec3,
    direction: Vec3,
    base: Vec3,
    radius: f32,
    height: f32,
    max_distance: f32,
) -> bool {
    if !base.is_finite()
        || !origin.is_finite()
        || !height.is_finite()
        || !radius.is_finite()
        || radius <= 0.0
        || height < 2.0 * radius
        || max_distance.is_nan()
        || max_distance < 0.0
    {
        return false;
    }
    let Some(direction) = direction.try_normalize() else {
        return false;
    };
    let offset = origin - base - Vec3::Y * (height * 0.5);
    let half_segment = height * 0.5 - radius;
    let radius_squared = radius * radius;
    if offset.y.abs() <= half_segment && offset.xz().length_squared() <= radius_squared {
        return true;
    }
    for y in [-half_segment, half_segment] {
        let relative = offset - Vec3::Y * y;
        let closest = -relative.dot(direction);
        if (relative + direction * closest.clamp(0.0, max_distance)).length_squared()
            <= radius_squared
        {
            return true;
        }
    }
    let flat = direction.xz();
    let a = flat.length_squared();
    if a <= f32::EPSILON {
        return false;
    }
    let b = offset.xz().dot(flat);
    let c = offset.xz().length_squared() - radius_squared;
    let discriminant = b * b - a * c;
    if discriminant < 0.0 {
        return false;
    }
    let root = discriminant.sqrt();
    if -b + root < 0.0 {
        return false;
    }
    let entry = ((-b - root) / a).max(0.0);
    entry <= max_distance && (offset.y + direction.y * entry).abs() <= half_segment
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn capsule_accepts_body_caps_and_inside_and_respects_max_distance() {
        let hit = |origin, direction, range| {
            hit_vertical_capsule(origin, direction, Vec3::ZERO, 0.5, 2.0, range)
        };
        let from = Vec3::new(0., 1., 3.);
        assert!(hit(from, -Vec3::Z * 2., 2.5));
        assert!(!hit(from, -Vec3::Z, 2.49));
        assert!(!hit(from, Vec3::Z, 9.0));
        assert!(hit(Vec3::Y * 3., -Vec3::Y, 1.0));
        assert!(hit(-Vec3::Y, Vec3::Y, 1.0));
        assert!(hit(Vec3::Y, Vec3::Z, 0.0));
        assert!(!hit(Vec3::X, Vec3::Y, 5.0));
        assert!(!hit(Vec3::Y, Vec3::ZERO, 5.0));
        assert!(!hit(from, -Vec3::Z, -1.0));
        assert!(!hit_vertical_capsule(
            from,
            -Vec3::Z,
            Vec3::ZERO,
            1.0,
            1.5,
            7.
        ));
    }
}
