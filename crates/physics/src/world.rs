use anyhow::{Context, Result, ensure};
use glam::{Mat4, Quat, Vec3};

use crate::{RigidId, STEP, SoftId, Surface, Volume, rapier::*, rigid_pose, vec3, vector};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Body {
    Rigid(RigidId),
    Soft(SoftId),
}

impl From<RigidId> for Body {
    fn from(id: RigidId) -> Self {
        Self::Rigid(id)
    }
}
impl From<SoftId> for Body {
    fn from(id: SoftId) -> Self {
        Self::Soft(id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Fixed,
    Kinematic,
    Dynamic,
}

#[derive(Clone, Copy, Debug)]
pub enum Shape {
    Sphere(f32),
    Box {
        half_extents: Vec3,
    },
    /// Along local Y. Half-length excludes the hemispheres.
    Capsule {
        half_length: f32,
        radius: f32,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Rigid {
    pub motion: Motion,
    pub shape: Shape,
    pub position: Vec3,
    pub rotation: Quat,
    /// Kilograms. Only relevant for dynamic bodies.
    pub mass: f32,
    pub friction: f32,
    pub restitution: f32,
    pub ccd: bool,
}

impl Rigid {
    pub fn new(motion: Motion, shape: Shape, position: Vec3) -> Self {
        Self {
            motion,
            shape,
            position,
            rotation: Quat::IDENTITY,
            mass: 1.0,
            friction: 0.5,
            restitution: 0.0,
            ccd: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Fabric {
    /// kg/m²
    pub density: f32,
    pub stretch_hz: f32,
    pub bend_hz: f32,
    /// Contact margin in metres on each side.
    pub radius: f32,
    pub friction: f32,
    pub self_contact: bool,
}

impl Fabric {
    pub(crate) fn validate(self) -> Result<()> {
        ensure!(
            positive(self.stretch_hz)
                && nonnegative(self.bend_hz)
                && nonnegative(self.radius)
                && nonnegative(self.friction),
            "invalid fabric"
        );
        Ok(())
    }
}

impl Default for Fabric {
    fn default() -> Self {
        Self {
            density: 0.25,
            stretch_hz: 160.0,
            bend_hz: 2.5,
            radius: 0.005,
            friction: 0.5,
            self_contact: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Solid {
    /// kg/m³
    pub density: f32,
    /// Young's modulus in pascals.
    pub young: f32,
    pub poisson: f32,
    /// Positive yield strain enables permanent deformation.
    pub yield_strain: f32,
    pub creep: f32,
    pub radius: f32,
}

impl Default for Solid {
    fn default() -> Self {
        Self {
            density: 120.0,
            young: 15_000.0,
            poisson: 0.38,
            yield_strain: 0.0,
            creep: 3.0,
            radius: 0.005,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub body: Body,
    pub point: Vec3,
    pub normal: Vec3,
    pub distance: f32,
}

pub struct Physics {
    /// Escape hatch for Rapier joints, filters, events and custom colliders.
    pub world: PhysicsWorld,
    wind_impulses: Vec<Vector>,
}

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}
fn nonnegative(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}

impl Default for Physics {
    fn default() -> Self {
        let mut world = PhysicsWorld::new();
        world.integration_parameters.dt = STEP;
        world.integration_parameters.max_ccd_substeps = 4;
        world.into()
    }
}

impl From<PhysicsWorld> for Physics {
    /// Reuse a running Rapier world, preserving bodies, joints, gravity and its configured timestep.
    fn from(world: PhysicsWorld) -> Self {
        Self {
            world,
            wind_impulses: Vec::new(),
        }
    }
}

impl Physics {
    pub fn set_gravity(&mut self, gravity: Vec3) -> Result<()> {
        ensure!(gravity.is_finite(), "invalid gravity");
        self.world.gravity = vector(gravity);
        for (_, body) in self.world.bodies.iter_mut() {
            if body.is_dynamic() {
                body.wake_up(true);
            }
        }
        for (_, body) in self.world.soft_bodies.iter_mut() {
            body.wake_up();
        }
        Ok(())
    }

    /// Advance one fixed tick after setting animation targets and applying impulses.
    pub fn step(&mut self) {
        self.world.step();
    }

    pub fn add_rigid(&mut self, desc: Rigid) -> Result<RigidId> {
        ensure!(
            desc.position.is_finite() && desc.rotation.is_normalized(),
            "invalid rigid pose"
        );
        ensure!(
            nonnegative(desc.friction) && (0.0..=1.0).contains(&desc.restitution),
            "invalid contact properties"
        );
        let body = match desc.motion {
            Motion::Fixed => RigidBodyBuilder::fixed(),
            Motion::Kinematic => RigidBodyBuilder::kinematic_position_based(),
            Motion::Dynamic => RigidBodyBuilder::dynamic(),
        }
        .pose(rigid_pose(desc.position, desc.rotation))
        .ccd_enabled(desc.ccd);
        let mut collider = match desc.shape {
            Shape::Sphere(r) => {
                ensure!(positive(r), "invalid sphere radius");
                ColliderBuilder::ball(r)
            }
            Shape::Box { half_extents: e } => {
                ensure!(
                    e.is_finite() && e.min_element() > 0.0,
                    "invalid box extents"
                );
                ColliderBuilder::cuboid(e.x, e.y, e.z)
            }
            Shape::Capsule {
                half_length,
                radius,
            } => {
                ensure!(
                    nonnegative(half_length) && positive(radius),
                    "invalid capsule"
                );
                ColliderBuilder::capsule_y(half_length, radius)
            }
        }
        .friction(desc.friction)
        .restitution(desc.restitution);
        if desc.motion == Motion::Dynamic {
            ensure!(positive(desc.mass), "invalid mass");
            collider = collider.mass(desc.mass);
        }
        Ok(self.world.insert(body, collider).0)
    }

    pub fn add_cloth(&mut self, surface: &Surface, fabric: Fabric, pins: &[u32]) -> Result<SoftId> {
        fabric.validate()?;
        let masses = surface.masses(fabric.density)?;
        ensure!(
            pins.iter().all(|&i| (i as usize) < masses.len()),
            "invalid pin"
        );
        let material = SoftBodyMaterial {
            edge_softness: SpringCoefficients::new(fabric.stretch_hz, 0.8),
            bend_softness: SpringCoefficients::new(fabric.bend_hz, 0.6),
            ..Default::default()
        };
        let mut builder = SoftBodyBuilder::trimesh(
            surface.positions.iter().copied().map(vector).collect(),
            surface.triangles.clone(),
        )
        .context("empty surface")?
        .shape_matching(false)
        .oriented(false)
        .material(material)
        .linear_damping(0.6)
        .masses(masses)
        .pinned_particles(pins.iter().copied())
        .particle_radius(fabric.radius)
        .self_contacts(fabric.self_contact)
        .surface_collider(ColliderBuilder::ball(1.0).friction(fabric.friction));
        if fabric.bend_hz == 0.0 {
            builder.dihedrals.clear();
        }
        Ok(self.world.insert_soft_body(builder))
    }

    /// Elastic or plastically deformable tetrahedra. Use the boundary triangles
    /// of the resulting body for rendering, or embed a detailed mesh in the cells.
    pub fn add_solid(&mut self, mesh: &Volume, solid: Solid) -> Result<SoftId> {
        Ok(self
            .world
            .insert_soft_body(Self::solid_builder(mesh, solid)?))
    }

    pub(crate) fn solid_builder(mesh: &Volume, solid: Solid) -> Result<SoftBodyBuilder> {
        ensure!(
            positive(solid.young)
                && (0.0..0.5).contains(&solid.poisson)
                && nonnegative(solid.yield_strain)
                && nonnegative(solid.creep)
                && nonnegative(solid.radius),
            "invalid solid material"
        );
        let masses = mesh.masses(solid.density)?;
        let material = SoftBodyMaterial {
            young_modulus: solid.young,
            poisson_ratio: solid.poisson,
            plastic_yield: solid.yield_strain,
            plastic_creep: solid.creep,
            elastic_damping_ratio: 0.35,
            deformation_damping: 1.0,
            ..Default::default()
        };
        let builder = SoftBodyBuilder::new(mesh.positions.iter().copied().map(vector).collect())
            .cells(mesh.cells.clone())
            .masses(masses)
            .cell_model(SoftBodyCellModel::Corotational)
            .material(material)
            .particle_radius(solid.radius);
        Ok(builder)
    }

    pub fn remove(&mut self, id: impl Into<Body>) -> bool {
        match id.into() {
            Body::Rigid(id) => self.world.remove_body(id).is_some(),
            Body::Soft(id) => self.world.remove_soft_body(id).is_some(),
        }
    }

    pub fn rigid_matrix(&self, id: RigidId) -> Option<Mat4> {
        let body = self.world.bodies.get(id)?;
        Some(Mat4::from_rotation_translation(
            Quat::from_array(body.rotation().to_array()),
            vec3(body.translation()),
        ))
    }

    pub fn move_kinematic(&mut self, id: RigidId, position: Vec3, rotation: Quat) -> Result<()> {
        let body = self
            .world
            .bodies
            .get_mut(id)
            .context("missing rigid body")?;
        ensure!(
            body.body_type() == RigidBodyType::KinematicPositionBased,
            "expected kinematic body"
        );
        ensure!(
            position.is_finite() && rotation.is_normalized(),
            "invalid target pose"
        );
        body.set_next_kinematic_position(rigid_pose(position, rotation));
        Ok(())
    }

    pub fn positions(&self, id: SoftId) -> Result<impl ExactSizeIterator<Item = Vec3> + '_> {
        Ok(self
            .world
            .soft_bodies
            .get(id)
            .context("missing soft body")?
            .particle_positions()
            .map(vec3))
    }

    /// Pin to a moving world-space target, or pass None to release with current velocity.
    pub fn pin(&mut self, id: SoftId, index: u32, target: Option<Vec3>) -> Result<()> {
        let soft = self
            .world
            .soft_bodies
            .get_mut(id)
            .context("missing soft body")?;
        let i = index as usize;
        ensure!(
            i < soft.num_particles() && target.is_none_or(|p| p.is_finite()),
            "invalid pin"
        );
        if target.is_some() {
            soft.detach_particle(i);
        }
        if soft.particles()[i].is_pinned() != target.is_some() {
            soft.set_particle_pinned(i, target.is_some());
        }
        if let Some(point) = target {
            soft.set_particle_kinematic_target(i, vector(point));
        }
        Ok(())
    }

    /// Attach a free particle to a point on a rigid body with two-way force transfer.
    pub fn attach(&mut self, id: SoftId, index: u32, rigid: RigidId) -> Result<()> {
        let soft = self
            .world
            .soft_bodies
            .get_mut(id)
            .context("missing soft body")?;
        ensure!(
            self.world.bodies.contains(rigid) && (index as usize) < soft.num_particles(),
            "invalid attachment"
        );
        let i = index as usize;
        soft.detach_particle(i);
        soft.set_particle_pinned(i, false);
        soft.attach_particle(i, rigid, &self.world.bodies);
        Ok(())
    }

    /// Release a two-way attachment without changing the particle velocity.
    pub fn detach(&mut self, id: SoftId, index: u32) -> Result<bool> {
        let soft = self
            .world
            .soft_bodies
            .get_mut(id)
            .context("missing soft body")?;
        ensure!(
            (index as usize) < soft.num_particles(),
            "invalid attachment"
        );
        Ok(soft.detach_particle(index as usize))
    }

    /// Impulse in N·s. For deformables distribute the total across free particles
    /// inside the radius, with linear falloff.
    pub fn impulse(
        &mut self,
        id: impl Into<Body>,
        point: Vec3,
        impulse: Vec3,
        radius: f32,
    ) -> Result<()> {
        ensure!(point.is_finite() && impulse.is_finite(), "invalid impulse");
        match id.into() {
            Body::Rigid(id) => {
                let body = self
                    .world
                    .bodies
                    .get_mut(id)
                    .context("missing rigid body")?;
                body.apply_impulse_at_point(vector(impulse), vector(point), true);
            }
            Body::Soft(id) => {
                ensure!(positive(radius), "invalid impulse radius");
                let soft = self
                    .world
                    .soft_bodies
                    .get_mut(id)
                    .context("missing soft body")?;
                let sum: f32 = soft
                    .particles()
                    .iter()
                    .filter(|p| !p.is_pinned())
                    .map(|p| (1.0 - vec3(p.position()).distance(point) / radius).max(0.0))
                    .sum();
                ensure!(sum > 0.0, "no free particles in impulse radius");
                soft.apply_impulse_at_point(vector(impulse / sum), vector(point), radius, true);
            }
        }
        Ok(())
    }

    /// Two-sided aerodynamic drag for one tick, using relative normal velocity
    /// and world-space triangle area. Does not overwrite persistent user forces.
    pub fn wind(&mut self, id: SoftId, velocity: Vec3, drag: f32) -> Result<()> {
        ensure!(velocity.is_finite() && nonnegative(drag), "invalid wind");
        let dt = self.world.integration_parameters.dt;
        let soft = self
            .world
            .soft_bodies
            .get_mut(id)
            .context("missing soft body")?;
        // Accumulate before applying: every triangle must see the same starting velocities.
        let wind = vector(velocity);
        self.wind_impulses.clear();
        self.wind_impulses
            .resize(soft.num_particles(), Vector::ZERO);
        for &face in soft.boundary() {
            let indices = face.map(|j| j as usize);
            let [a, b, c] = indices.map(|i| soft.particle_position(i));
            let cross = (b - a).cross(c - a);
            let Some(normal) = cross.try_normalize() else {
                continue;
            };
            let [u, v, w] = indices.map(|i| soft.particle_velocity(i));
            let speed = (wind - (u + v + w) / 3.0).dot(normal);
            // Air density 1.225 kg/m³. Split the total impulse equally at the corners.
            let share = 0.25 * 1.225 * cross.length() * drag * speed.abs() * dt / 3.0;
            for i in indices {
                self.wind_impulses[i] += normal * (speed * share);
            }
        }
        let mut changed = false;
        for (i, &impulse) in self.wind_impulses.iter().enumerate() {
            let particle = &soft.particles()[i];
            if particle.is_pinned() || impulse == Vector::ZERO {
                continue;
            }
            // Avoid overshooting the wind speed on extremely light or densely connected patches.
            let cap = particle.mass() * (wind - particle.velocity()).length();
            soft.apply_particle_impulse(i, impulse.clamp_length_max(cap), false);
            changed = true;
        }
        if changed {
            soft.wake_up();
        }
        Ok(())
    }

    /// Query the last simulated state. Direction need not be normalized.
    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_distance: f32) -> Option<Hit> {
        if !origin.is_finite() || !positive(max_distance) {
            return None;
        }
        let direction = direction.try_normalize()?;
        let ray = Ray::new(vector(origin), vector(direction));
        let (collider, hit) = self.world.cast_ray_and_get_normal(
            &ray,
            max_distance,
            true,
            QueryFilter::default().exclude_sensors(),
        )?;
        let rigid = self.world.colliders.get(collider)?.parent()?;
        let body = self
            .world
            .bodies
            .get(rigid)?
            .soft_body()
            .map_or(Body::Rigid(rigid), Body::Soft);
        Some(Hit {
            body,
            point: origin + direction * hit.time_of_impact,
            normal: vec3(hit.normal),
            distance: hit.time_of_impact,
        })
    }
}
