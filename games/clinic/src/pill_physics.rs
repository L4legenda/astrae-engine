//! Rigid pills and the moving tray interact with authored desktop colliders.

use anyhow::{Result, bail};
use astrae_assets::Assets;
use astrae_physics::{
    Substeps, body_matrix, from_vector, groups, pose, rapier3d::prelude::*, vector,
};
use glam::{Mat4, Vec3};

use crate::desk_physics::{self, MAX_STEPS, STEP, WORLD};
use crate::prop::ModelProp;

const CLOSED_MIN: Vector = Vector::new(-0.0445, 0.0085, -0.069);
const CLOSED_MAX: Vector = Vector::new(0.0445, 0.052, 0.070);
const CONTAINER: Group = Group::GROUP_2;
const PILLS: Group = Group::GROUP_3;

// Full collider dimensions and centres in the two part frames.
const HOUSING: [([f32; 3], [f32; 3]); 5] = [
    ([0.102, 0.003, 0.155], [0.0, 0.0535, -0.0015]),
    ([0.102, 0.003, 0.155], [0.0, 0.0015, -0.0015]),
    ([0.003, 0.049, 0.155], [-0.0535, 0.0275, -0.0015]),
    ([0.003, 0.049, 0.155], [0.0535, 0.0275, -0.0015]),
    ([0.104, 0.049, 0.004], [0.0, 0.0275, -0.077]),
];
const TRAY: [([f32; 3], [f32; 3]); 9] = [
    ([0.094, 0.003, 0.145], [0.0, 0.007, 0.0005]),
    ([0.003, 0.036, 0.145], [-0.046, 0.025, 0.0005]),
    ([0.003, 0.036, 0.145], [0.046, 0.025, 0.0005]),
    ([0.091, 0.036, 0.003], [0.0, 0.025, -0.0705]),
    ([0.091, 0.036, 0.003], [0.0, 0.025, 0.0715]),
    ([0.002, 0.033, 0.139], [0.0, 0.024, 0.0005]),
    ([0.090, 0.033, 0.002], [0.0, 0.024, -0.023]),
    ([0.090, 0.033, 0.002], [0.0, 0.024, 0.024]),
    ([0.101, 0.047, 0.005], [0.0, 0.0265, 0.078]),
];

struct Pill {
    node: usize,
    scale: Vec3,
    body: RigidBodyHandle,
    collider: ColliderHandle,
    enclosed: bool,
}

pub enum BoxPick {
    Pill { node: usize, position: Vec3 },
    Drawer,
    Housing { distance: f32 },
}

// A small, massless, cursor-driven body pulls the box at the actual hit
// point. The joint allows gravity and tray contacts to rotate it freely.
struct Grip {
    anchor: RigidBodyHandle,
    local: Vec3,
}

pub struct PillPhysics {
    grip: Option<Grip>,
    world: PhysicsWorld,
    housing: RigidBodyHandle,
    shell: ColliderHandle,
    tray: ColliderHandle,
    sliding_body: RigidBodyHandle,
    sliding_tray: ColliderHandle,
    sliding: bool,
    drawer_node: usize,
    drawer_transform: Mat4,
    housing_scale: Vec3,
    pills: Vec<Pill>,
    debt: Substeps,
    was_closed: bool,
    held: Option<usize>,
}

impl PillPhysics {
    pub fn new(prop: &ModelProp, assets: &Assets) -> Result<Self> {
        let model = assets.model(prop.model);
        let Some(drawer_node) = model.nodes.iter().position(|node| node.name == "Drawer") else {
            bail!("pill box has no Drawer node");
        };
        let mut world = desk_physics::world(CONTAINER | PILLS);
        let (housing, shell) = world.insert(
            RigidBodyBuilder::dynamic()
                .pose(pose(prop.transform))
                .linear_damping(0.35)
                .angular_damping(1.5)
                .ccd_enabled(true),
            compound(&HOUSING)
                .mass(0.055)
                .collision_groups(groups(CONTAINER, WORLD | PILLS)),
        );
        let drawer_transform = prop.node_model_transform(drawer_node);
        let tray_shape = || compound(&TRAY).collision_groups(groups(CONTAINER, PILLS));
        let tray = world.colliders.insert_with_parent(
            tray_shape().position(pose(drawer_transform)).mass(0.025),
            housing,
            &mut world.bodies,
        );
        let (sliding_body, sliding_tray) = world.insert(
            RigidBodyBuilder::kinematic_position_based()
                .pose(pose(prop.transform * drawer_transform)),
            tray_shape().enabled(false),
        );
        let mut pills = Vec::with_capacity(24);
        for (index, node) in model.nodes.iter().enumerate() {
            if node.parent != Some(drawer_node) || !node.name.starts_with("Pill_") {
                continue;
            }
            let transform = prop.node_world_transform(index);
            let (scale, _, _) = transform.to_scale_rotation_translation();
            let points: Vec<_> = node
                .primitives
                .iter()
                .flat_map(|primitive| &assets.model_mesh(primitive.mesh).vertices)
                .map(|vertex| vector(Vec3::from_array(vertex.position) * scale))
                .collect();
            let Some(collider) = ColliderBuilder::convex_hull(&points) else {
                bail!("could not construct convex collider for {}", node.name);
            };
            let (body, collider) = world.insert(
                RigidBodyBuilder::dynamic()
                    .pose(pose(transform))
                    .linear_damping(0.35)
                    .angular_damping(1.0)
                    .ccd_enabled(true),
                collider
                    .mass(0.0006)
                    .friction(0.55)
                    .restitution(0.08)
                    .collision_groups(groups(PILLS, WORLD | CONTAINER | PILLS)),
            );
            pills.push(Pill {
                node: index,
                scale,
                body,
                collider,
                enclosed: true,
            });
        }
        if pills.len() != 24 {
            bail!("expected 24 pill meshes, found {}", pills.len());
        }
        world.step();
        Ok(Self {
            grip: None,
            world,
            housing,
            shell,
            tray,
            sliding_body,
            sliding_tray,
            sliding: false,
            drawer_node,
            drawer_transform,
            housing_scale: prop.transform.to_scale_rotation_translation().0,
            pills,
            debt: Substeps::default(),
            was_closed: true,
            held: None,
        })
    }

    pub fn pick(&self, origin: Vec3, direction: Vec3) -> Option<BoxPick> {
        let ray = Ray::new(vector(origin), vector(direction));
        let (collider, distance) = self
            .world
            .cast_ray(&ray, 20.0, true, QueryFilter::default())?;
        if collider == self.shell {
            return Some(BoxPick::Housing { distance });
        }
        if collider == self.tray || collider == self.sliding_tray {
            return Some(BoxPick::Drawer);
        }
        let pill = self.pills.iter().find(|item| item.collider == collider)?;
        Some(BoxPick::Pill {
            node: pill.node,
            position: from_vector(self.world.bodies[pill.body].translation()),
        })
    }

    fn release_grip(&mut self) {
        if let Some(grip) = self.grip.take() {
            // Removing the body also removes its attached impulse joint.
            self.world.remove_body(grip.anchor);
            self.world.bodies[self.housing].set_angular_damping(1.5);
        }
    }

    pub fn restore_housing(&mut self, start: Mat4) {
        self.release_grip();
        let body = &mut self.world.bodies[self.housing];
        body.set_position(pose(start), true);
        body.set_linvel(Vector::ZERO, true);
        body.set_angvel(Vector::ZERO, true);
    }

    fn drive_housing(&mut self, hit: Vec3, mut target: Vec3) {
        let transform = body_matrix(&self.world.bodies[self.housing], Vec3::ONE);
        let grip = self.grip.get_or_insert_with(|| {
            let local = transform.inverse().transform_point3(hit);
            let anchor = self
                .world
                .insert_body(RigidBodyBuilder::kinematic_position_based().translation(vector(hit)));
            self.world.insert_impulse_joint(
                anchor,
                self.housing,
                SphericalJointBuilder::new().local_anchor2(vector(local)),
            );
            self.world.bodies[self.housing].set_angular_damping(3.0);
            Grip { anchor, local }
        });
        let ray = Ray::new(vector(target + Vec3::Y * 0.5), -Vector::Y);
        let filter = QueryFilter::default().groups(groups(CONTAINER, WORLD));
        if let Some((_, distance)) = self.world.cast_ray(&ray, 1.5, true, filter) {
            let support = target.y + 0.5 - distance;
            let grip_y = transform.transform_point3(grip.local).y;
            let mut bottom = f32::INFINITY;
            for x in [-0.055, 0.055] {
                for y in [0.0, 0.055] {
                    for z in [-0.079, 0.082 + self.drawer_transform.w_axis.z] {
                        bottom = bottom.min(transform.transform_point3(Vec3::new(x, y, z)).y);
                    }
                }
            }
            target.y = target.y.max(support + grip_y - bottom + 0.0005);
        }
        let anchor = &mut self.world.bodies[grip.anchor];
        let at = from_vector(anchor.translation());
        anchor.set_next_kinematic_translation(vector(at.move_towards(target, 2.0 * STEP)));
    }

    pub fn update(
        &mut self,
        dt: f32,
        prop: &mut ModelProp,
        target: Option<(usize, Vec3)>,
        housing_target: Option<(Vec3, Vec3)>,
    ) {
        let steps = self.debt.advance(dt, STEP, MAX_STEPS);
        let drawer_transform = prop.node_model_transform(self.drawer_node);
        self.move_drawer(drawer_transform, prop.transform);
        let held = target.map(|(node, _)| node);
        self.update_gravity(held);
        if housing_target.is_none() {
            self.release_grip();
        }
        for _ in 0..steps {
            self.keep_closed_contents(held);
            if let Some((hit, target)) = housing_target {
                self.drive_housing(hit, target);
            }
            if let Some((node, target)) = target
                && let Some(pill) = self.pills.iter().find(|pill| pill.node == node)
            {
                let body = &mut self.world.bodies[pill.body];
                let velocity =
                    ((target - from_vector(body.translation())) * 18.0).clamp_length_max(0.35);
                body.set_linvel(vector(velocity), true);
                body.set_angvel(body.angvel() * 0.8, true);
            }
            self.world.step();
        }
        prop.transform = body_matrix(&self.world.bodies[self.housing], self.housing_scale);
        for pill in &self.pills {
            prop.set_node_world_transform(
                pill.node,
                body_matrix(&self.world.bodies[pill.body], pill.scale),
            );
        }
    }

    fn move_drawer(&mut self, drawer: Mat4, housing: Mat4) {
        let moving = drawer != self.drawer_transform;
        if moving && !self.sliding {
            self.world.bodies[self.sliding_body]
                .set_position(pose(housing * self.drawer_transform), false);
            self.world.colliders[self.tray].set_enabled(false);
            self.world.colliders[self.sliding_tray].set_enabled(true);
            self.world.bodies[self.housing].set_body_type(RigidBodyType::Fixed, true);
        } else if !moving && self.sliding {
            self.world.colliders[self.tray].set_position_wrt_parent(pose(drawer));
            self.world.colliders[self.sliding_tray].set_enabled(false);
            self.world.colliders[self.tray].set_enabled(true);
            self.world.bodies[self.housing].set_body_type(RigidBodyType::Dynamic, true);
        }
        if moving {
            self.world.bodies[self.sliding_body]
                .set_next_kinematic_position(pose(housing * drawer));
        }
        self.sliding = moving;
        self.drawer_transform = drawer;
    }

    fn update_gravity(&mut self, held: Option<usize>) {
        if self.held == held {
            return;
        }
        for pill in &mut self.pills {
            if self.held == Some(pill.node) {
                let body = &mut self.world.bodies[pill.body];
                body.set_gravity_scale(1.0, true);
                body.set_linvel(body.linvel().clamp_length_max(0.15), true);
            }
            if held == Some(pill.node) {
                pill.enclosed = false;
                self.world.bodies[pill.body].set_gravity_scale(0.0, true);
            }
        }
        self.held = held;
    }

    fn keep_closed_contents(&mut self, held: Option<usize>) {
        let closed = self.drawer_transform.w_axis.z < 0.0001;
        if !closed {
            if self.was_closed {
                for pill in &mut self.pills {
                    pill.enclosed = false;
                }
            }
            self.was_closed = false;
            return;
        }
        let housing = &self.world.bodies[self.housing];
        let pose = *housing.position();
        let linvel = housing.linvel();
        let angvel = housing.angvel();
        let center = housing.center_of_mass();
        let sleeping = housing.is_sleeping();
        let inverse = pose.inverse();
        for pill in &mut self.pills {
            if held == Some(pill.node) {
                continue;
            }
            let body = &mut self.world.bodies[pill.body];
            let relative = inverse * *body.position();
            if !pill.enclosed {
                if self.was_closed
                    || !relative.translation.cmpge(CLOSED_MIN).all()
                    || !relative.translation.cmple(CLOSED_MAX).all()
                {
                    continue;
                }
                pill.enclosed = true;
            } else if self.was_closed && sleeping && body.is_sleeping() {
                continue;
            }
            let bounds = self.world.colliders[pill.collider]
                .shape()
                .compute_aabb(&relative);
            let correction = (CLOSED_MIN - bounds.mins).max(Vector::ZERO)
                + (CLOSED_MAX - bounds.maxs).min(Vector::ZERO);
            if correction.length_squared() <= 1e-10 {
                continue;
            }
            let position = body.translation() + pose.rotation * correction;
            let wall = linvel + angvel.cross(position - center);
            let mut velocity = inverse.rotation * (body.linvel() - wall);
            for axis in 0..3 {
                if correction[axis] * velocity[axis] < 0.0 {
                    velocity[axis] = 0.0;
                }
            }
            body.set_translation(position, true);
            body.set_linvel(wall + pose.rotation * velocity, true);
        }
        self.was_closed = true;
    }
}

fn compound(parts: &[([f32; 3], [f32; 3])]) -> ColliderBuilder {
    ColliderBuilder::compound(
        parts
            .iter()
            .map(|(size, center)| {
                (
                    Pose::from_translation(Vector::from_array(*center)),
                    SharedShape::cuboid(size[0] * 0.5, size[1] * 0.5, size[2] * 0.5),
                )
            })
            .collect(),
    )
    .friction(0.65)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_released_pill_collides_with_another_pill_and_rests_on_the_desk() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut prop = ModelProp::spawn(
            &mut assets,
            &root.join("models/pill_box/pill_box.glb"),
            Mat4::from_translation(Vec3::new(-1.590_964_2, 1.191_113, -2.125_041_2)),
            None,
        )
        .unwrap();
        let mut physics = PillPhysics::new(&prop, &assets).unwrap();
        let lower = physics.pills[0].body;
        let upper = physics.pills[1].body;
        let colliders = (physics.pills[0].collider, physics.pills[1].collider);
        for pill in &mut physics.pills[..2] {
            pill.enclosed = false;
        }
        physics.world.bodies[lower].set_translation(Vector::new(-1.43, 1.21, -2.39), true);
        physics.world.bodies[upper].set_translation(Vector::new(-1.428, 1.28, -2.39), true);
        let mut collided = false;
        for _ in 0..180 {
            physics.update(STEP, &mut prop, None, None);
            collided |= physics
                .world
                .narrow_phase
                .contact_pair(colliders.0, colliders.1)
                .is_some_and(|pair| pair.has_any_active_contact());
        }
        assert!(collided, "the convex pill meshes must produce a contact");
        for handle in [lower, upper] {
            let height = physics.world.bodies[handle].translation().y;
            assert!(
                (1.19..1.23).contains(&height),
                "pill rests on the desktop, y={height}"
            );
        }
    }
}
