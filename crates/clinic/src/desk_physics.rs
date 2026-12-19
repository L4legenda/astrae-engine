use glam::{Mat4, Quat, Vec3};
use rapier3d::prelude::*;

pub const STEP: f32 = 1.0 / 120.0;
pub const MAX_STEPS: f32 = 6.0;
pub const DESK_HEIGHT: f32 = 1.191_113;
pub const WORLD: Group = Group::GROUP_1;

pub fn world(props: Group) -> PhysicsWorld {
    let mut world = PhysicsWorld::new();
    world.integration_parameters.dt = STEP;
    world.integration_parameters.length_unit = 0.05;
    world.integration_parameters.max_ccd_substeps = 4;
    world.insert(
        RigidBodyBuilder::fixed().translation(Vector::new(0.0, -0.05, 0.0)),
        ColliderBuilder::cuboid(4.0, 0.05, 3.0).collision_groups(groups(WORLD, props)),
    );
    world.insert(
        RigidBodyBuilder::fixed().translation(Vector::new(
            -2.289_297,
            DESK_HEIGHT - 0.022,
            -2.429_369,
        )),
        ColliderBuilder::cuboid(0.994_784, 0.022, 0.539_853)
            .friction(0.65)
            .collision_groups(groups(WORLD, props)),
    );
    world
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
