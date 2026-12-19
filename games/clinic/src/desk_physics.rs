use astrae_physics::{groups, rapier3d::prelude::*};
pub const STEP: f32 = 1.0 / 120.0;
pub const MAX_STEPS: u32 = 6;
pub const DESK_HEIGHT: f32 = 1.191_113;
pub const WORLD: Group = Group::GROUP_1;

pub fn world(props: Group) -> PhysicsWorld {
    let mut world = astrae_physics::world(STEP, 0.05, 4);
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
