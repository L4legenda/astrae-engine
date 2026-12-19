//! Fixed-step desk interaction for the filling kit.

use astrae_physics::{
    Substeps, body_matrix, from_vector, groups, pose, rapier3d::prelude::*, vector,
};
use glam::{Mat4, Quat, Vec3};

use crate::desk_physics::{self, DESK_HEIGHT, MAX_STEPS, STEP, WORLD};
use crate::injection::PLUNGER_TRAVEL;
use crate::navigation::ray_box;

const PROPS: Group = Group::GROUP_5;
const KIT_POSITION: Vec3 = Vec3::new(-2.12, DESK_HEIGHT, -2.35);
pub const NEEDLE_STRETCH: f32 = 2.7;
pub const NEEDLE_OFFSET: f32 = 0.023 * (1.0 - NEEDLE_STRETCH);
pub const TIP_Y: f32 = 0.0002 * NEEDLE_STRETCH + NEEDLE_OFFSET;
pub const PORT_Y: f32 = 0.054;
const APPROACH_TIME: f32 = 0.18;
const INSERT_TIME: f32 = 0.30;

pub fn syringe_start() -> Mat4 {
    Mat4::from_rotation_translation(
        Quat::from_rotation_z(0.35),
        KIT_POSITION + Vec3::new(-0.045, -TIP_Y + 0.003, 0.0),
    )
}

pub fn vial_start() -> Mat4 {
    Mat4::from_translation(KIT_POSITION + Vec3::X * 0.04)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Barrel,
    Thumb,
    Vial,
}

enum Connection {
    Free,
    Aligning { start: Pose, elapsed: f32 },
    Docked,
}

pub struct KitPhysics {
    world: PhysicsWorld,
    syringe: RigidBodyHandle,
    vial: RigidBodyHandle,
    barrel: ColliderHandle,
    connection: Connection,
    drag: Option<(Vector, Vector)>,
    vial_target: Option<Vector>,
    can_snap: bool,
    travel: f32,
    debt: Substeps,
}

impl KitPhysics {
    pub fn new() -> Self {
        let mut world = desk_physics::world(PROPS);
        let (syringe, barrel) = world.insert(
            RigidBodyBuilder::dynamic()
                .pose(pose(syringe_start()))
                .linear_damping(0.6)
                .angular_damping(1.5)
                .ccd_enabled(true),
            ColliderBuilder::new(shape(0.0))
                .mass(0.02)
                .friction(0.65)
                .restitution(0.08)
                .collision_groups(groups(PROPS, WORLD | PROPS)),
        );
        let (vial, _) = world.insert(
            RigidBodyBuilder::kinematic_position_based().pose(pose(vial_start())),
            ColliderBuilder::cylinder(0.027, 0.013)
                .translation(Vector::Y * 0.027)
                .collision_groups(groups(PROPS, PROPS)),
        );
        Self {
            world,
            syringe,
            vial,
            barrel,
            connection: Connection::Free,
            drag: None,
            vial_target: None,
            can_snap: true,
            travel: 0.0,
            debt: Substeps::default(),
        }
    }

    pub fn syringe(&self) -> Mat4 {
        body_matrix(&self.world.bodies[self.syringe], Vec3::ONE)
    }

    pub fn vial(&self) -> Mat4 {
        body_matrix(&self.world.bodies[self.vial], Vec3::ONE)
    }

    pub fn docked(&self) -> bool {
        matches!(self.connection, Connection::Docked)
    }

    pub fn aligning(&self) -> bool {
        matches!(self.connection, Connection::Aligning { .. })
    }

    pub fn pick(&self, origin: Vec3, direction: Vec3) -> Option<(Part, Vec3)> {
        let syringe = self.syringe();
        let vial = self.vial();
        let candidates = [
            (
                Part::Barrel,
                syringe,
                0.064,
                Vec3::new(0.008, 0.037, 0.0085),
            ),
            (
                Part::Thumb,
                syringe,
                0.1115 + self.travel,
                Vec3::new(0.010, 0.0045, 0.010),
            ),
            (Part::Vial, vial, 0.0275, Vec3::new(0.014, 0.0275, 0.014)),
        ];
        let (part, distance) = candidates
            .into_iter()
            .filter_map(|(part, transform, y, half)| {
                let (_, rotation, _) = transform.to_scale_rotation_translation();
                let center = transform.transform_point3(Vec3::Y * y);
                ray_box(origin, direction, center, half, rotation, 20.0)
                    .map(|distance| (part, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        Some((part, origin + direction * distance))
    }

    pub fn begin_barrel_drag(&mut self, point: Vec3) -> Vec3 {
        if !matches!(self.connection, Connection::Free) {
            self.detach();
        }
        let body = &mut self.world.bodies[self.syringe];
        let local = Vector::Y
            * (body.position().inverse() * vector(point))
                .y
                .clamp(0.025, 0.10);
        let target = *body.position() * local;
        body.set_angular_damping(3.0);
        self.drag = Some((local, target));
        from_vector(target)
    }

    pub fn move_barrel_target(&mut self, point: Vec3) {
        if let Some((_, target)) = &mut self.drag {
            *target = vector(point);
        }
    }

    pub fn move_vial_target(&mut self, point: Vec3) {
        let offset =
            (point - KIT_POSITION).clamp(Vec3::new(-0.10, 0.0, -0.08), Vec3::new(0.10, 0.0, 0.08));
        self.vial_target = Some(vector(KIT_POSITION + offset));
    }

    pub fn release(&mut self) {
        self.vial_target = None;
        if self.drag.take().is_some() {
            let body = &mut self.world.bodies[self.syringe];
            body.set_angular_damping(1.5);
            body.set_linvel(body.linvel().clamp_length_max(0.4), true);
            body.set_angvel(body.angvel().clamp_length_max(5.0), true);
        }
    }

    pub fn cancel_alignment(&mut self) {
        if self.aligning() {
            self.detach();
        }
    }

    fn detach(&mut self) {
        self.connection = Connection::Free;
        self.can_snap = false;
        self.world.bodies[self.syringe].set_body_type(RigidBodyType::Dynamic, true);
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn update(
        &mut self,
        dt: f32,
        chamber_fraction: f32,
        vial_fraction: f32,
        right: Vec3,
        up: Vec3,
    ) {
        let travel = chamber_fraction * PLUNGER_TRAVEL;
        if travel != self.travel {
            self.travel = travel;
            self.world.colliders[self.barrel].set_shape(shape(travel));
        } else if matches!(self.connection, Connection::Free)
            && self.drag.is_none()
            && self.vial_target.is_none()
            && self.world.bodies[self.syringe].is_sleeping()
        {
            self.debt = Substeps::default();
            return;
        }
        let steps = self.debt.advance(dt, STEP, MAX_STEPS);
        for _ in 0..steps {
            self.step(vial_fraction, vector(right), vector(up));
        }
    }

    fn step(&mut self, vial_fraction: f32, right: Vector, up: Vector) {
        let vial = &mut self.world.bodies[self.vial];
        let position = vial.translation();
        let next_vial = self.vial_target.map_or(position, |target| {
            position + (target - position).clamp_length_max(STEP * 1.2)
        });
        vial.set_next_kinematic_translation(next_vial);
        let port = next_vial + Vector::Y * PORT_Y;
        let seated = self.docked_pose(next_vial, vial_fraction);
        let difference = *self.world.bodies[self.syringe].position() * (Vector::Y * TIP_Y) - port;
        match &mut self.connection {
            Connection::Free => {
                if !self.can_snap
                    && (difference.y > 0.035 || difference.x.hypot(difference.z) > 0.04)
                {
                    self.can_snap = true;
                }
                let body = &mut self.world.bodies[self.syringe];
                if let Some((local, target)) = self.drag {
                    let grip = *body.position() * local;
                    let min_y = DESK_HEIGHT + 0.014;
                    let target = Vector::new(target.x, target.y.max(min_y), target.z);
                    let velocity = ((target - grip) * 38.0).clamp_length_max(1.5);
                    let impulse = (velocity - body.velocity_at_point(grip)) * body.mass() * 0.32;
                    body.apply_impulse_at_point(impulse.clamp_length_max(0.005), grip, true);
                    let miss = difference.dot(right).hypot(difference.dot(up));
                    if self.can_snap
                        && miss < 0.014
                        && difference.length() < 0.075
                        && difference.y.abs() < 0.025
                    {
                        self.connection = Connection::Aligning {
                            start: *body.position(),
                            elapsed: 0.0,
                        };
                        body.set_body_type(RigidBodyType::KinematicPositionBased, true);
                        self.drag = None;
                    }
                }
            }
            Connection::Aligning { start, elapsed } => {
                *elapsed += STEP;
                let above = port + Vector::Y * (0.006 - TIP_Y);
                let first = ease(*elapsed / APPROACH_TIME);
                let after = ease((*elapsed - APPROACH_TIME) / INSERT_TIME);
                let next = Pose::from_parts(
                    start
                        .translation
                        .lerp(above, first)
                        .lerp(seated.translation, after),
                    start.rotation.slerp(Rotation::IDENTITY, first),
                );
                self.world.bodies[self.syringe].set_next_kinematic_position(next);
                if *elapsed >= APPROACH_TIME + INSERT_TIME {
                    self.connection = Connection::Docked;
                }
            }
            Connection::Docked => {
                self.world.bodies[self.syringe].set_next_kinematic_position(seated)
            }
        }
        let bypass = !matches!(self.connection, Connection::Free)
            || (!self.can_snap && difference.y < 0.01 && difference.x.hypot(difference.z) < 0.03);
        let collision = groups(PROPS, if bypass { WORLD } else { WORLD | PROPS });
        if self.world.colliders[self.barrel].collision_groups() != collision {
            self.world.colliders[self.barrel].set_collision_groups(collision);
        }
        self.world.step();
    }

    fn docked_pose(&self, vial: Vector, fraction: f32) -> Pose {
        let needle_depth = (0.003 + 0.026 * fraction - 0.002).max(0.004);
        Pose::from_translation(vial + Vector::Y * (needle_depth - TIP_Y))
    }

    pub fn debug_dock(&mut self, fraction: f32) {
        let dest = self.docked_pose(self.world.bodies[self.vial].translation(), fraction);
        self.connection = Connection::Docked;
        let body = &mut self.world.bodies[self.syringe];
        body.set_body_type(RigidBodyType::KinematicPositionBased, true);
        body.set_position(dest, true);
        body.set_next_kinematic_position(dest);
    }
}

fn ease(value: f32) -> f32 {
    0.5 - 0.5 * (value.clamp(0.0, 1.0) * std::f32::consts::PI).cos()
}

fn shape(travel: f32) -> SharedShape {
    SharedShape::compound(
        [
            (0.065, SharedShape::capsule_y(0.0285, 0.0065)),
            (-0.0075, SharedShape::capsule_y(0.0308, 0.0007)),
            (0.100, SharedShape::cuboid(0.0125, 0.00125, 0.0055)),
            (
                0.104 + travel * 0.5,
                SharedShape::capsule_y(0.002 + travel * 0.5, 0.003),
            ),
            (0.1115 + travel, SharedShape::cylinder(0.0012, 0.009)),
        ]
        .into_iter()
        .map(|(y, shape)| (Pose::from_translation(Vector::Y * y), shape))
        .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_syringe_falls_and_settles_on_the_desktop() {
        let mut kit = KitPhysics::new();
        let baseline = kit.world.bodies[kit.syringe].translation();
        kit.world.bodies[kit.syringe].set_translation(baseline + Vector::Y * 0.12, true);
        for _ in 0..360 {
            kit.update(STEP, 0.0, 1.0, Vec3::X, Vec3::Y);
        }
        let body = &kit.world.bodies[kit.syringe];
        assert!(
            (DESK_HEIGHT - 0.003..DESK_HEIGHT + 0.03).contains(&body.translation().y),
            "syringe above desk: {:?}",
            body.translation()
        );
        assert!(
            body.linvel().length() < 0.01,
            "settled velocity: {:?}",
            body.linvel()
        );
        assert!(
            kit.world
                .narrow_phase
                .contact_pairs_with(kit.barrel)
                .any(|pair| pair.has_any_active_contact()),
            "the syringe must be supported by a contact"
        );
        assert!(!kit.docked());
    }

    #[test]
    fn closing_during_alignment_releases_the_needle() {
        let mut kit = KitPhysics::new();
        let start = *kit.world.bodies[kit.syringe].position();
        kit.connection = Connection::Aligning {
            start,
            elapsed: 0.1,
        };
        kit.world.bodies[kit.syringe].set_body_type(RigidBodyType::KinematicPositionBased, true);
        kit.cancel_alignment();
        assert!(!kit.aligning() && !kit.docked());
        assert!(kit.world.bodies[kit.syringe].is_dynamic());
    }
}
