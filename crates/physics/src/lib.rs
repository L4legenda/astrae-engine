//! Optional Rapier integration. Games own their colliders and collision layers.
use glam::{Mat4, Quat, Vec3};
pub use rapier3d;
use rapier3d::prelude::*;

pub fn world(step: f32, length_unit: f32, max_ccd_substeps: usize) -> PhysicsWorld {
    assert!(step.is_finite() && step > 0. && length_unit.is_finite() && length_unit > 0.);
    let mut world = PhysicsWorld::new();
    world.integration_parameters.dt = step;
    world.integration_parameters.length_unit = length_unit;
    world.integration_parameters.max_ccd_substeps = max_ccd_substeps;
    world
}

/// Bound catch-up work while retaining the fractional step across frames.
#[derive(Default)]
pub struct Substeps(f32);
impl Substeps {
    pub fn advance(&mut self, dt: f32, step: f32, max: u32) -> u32 {
        assert!(step.is_finite() && step > 0.);
        if !dt.is_finite() || dt <= 0. {
            return 0;
        }
        self.0 = (self.0 + dt).min(step * max as f32);
        let count = ((self.0 / step).floor() as u32).min(max);
        self.0 = (self.0 - count as f32 * step).max(0.);
        count
    }
}
pub fn vector(value: Vec3) -> Vector {
    Vector::from_array(value.to_array())
}

pub fn from_vector(value: Vector) -> Vec3 {
    Vec3::from_array(value.to_array())
}

pub fn pose(transform: Mat4) -> Pose {
    let (_, rotation, translation) = transform.to_scale_rotation_translation();
    Pose::from_parts(
        vector(translation),
        Rotation::from_array(rotation.to_array()),
    )
}

pub fn body_matrix(body: &RigidBody, scale: Vec3) -> Mat4 {
    Mat4::from_scale_rotation_translation(
        scale,
        Quat::from_array(body.rotation().to_array()),
        from_vector(body.translation()),
    )
}

pub const fn groups(memberships: Group, filter: Group) -> InteractionGroups {
    InteractionGroups::new(memberships, filter, InteractionTestMode::And)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catches_up_without_spiralling() {
        let mut timer = Substeps::default();
        assert_eq!(timer.advance(0.025, 0.05, 4), 0);
        assert_eq!(timer.advance(0.025, 0.05, 4), 1);
        assert_eq!(timer.advance(60., 0.05, 4), 4);
        assert_eq!(timer.advance(f32::NAN, 0.05, 4), 0);
    }
    #[test]
    fn pose_conversion_preserves_scale_and_orientation() {
        let scale = Vec3::new(2., 3., 5.);
        let matrix = Mat4::from_scale_rotation_translation(
            scale,
            Quat::from_rotation_y(0.7),
            Vec3::new(1., 2., 3.),
        );
        let body = RigidBodyBuilder::fixed().pose(pose(matrix)).build();
        assert!(body_matrix(&body, scale).abs_diff_eq(matrix, 1e-5));
    }
}
