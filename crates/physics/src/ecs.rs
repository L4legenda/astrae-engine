//! Optional ownership and pose synchronization for Astrae's sparse-set ECS.
use std::collections::HashMap;

use anyhow::{Result, ensure};
use astrae_ecs::{Entity, World};
use glam::Mat4;

use crate::{Body, Physics};

/// A world-space pose pair for rendering a rigid entity between ticks.
/// Apply the visual scale to the result, not to the physics collider.
#[derive(Clone, Copy, Debug)]
pub struct PhysicsPose {
    pub previous: Mat4,
    pub current: Mat4,
}

impl PhysicsPose {
    pub fn interpolate(self, alpha: f32) -> Mat4 {
        let t = alpha.clamp(0.0, 1.0);
        let (_, a, x) = self.previous.to_scale_rotation_translation();
        let (_, b, y) = self.current.to_scale_rotation_translation();
        Mat4::from_rotation_translation(a.slerp(b, t), x.lerp(y, t))
    }
}

/// Links are one-to-one. A world may also contain unlinked bodies, such as
/// several skeleton colliders belonging to the same character.
#[derive(Default)]
pub struct PhysicsScene {
    pub physics: Physics,
    owners: HashMap<Body, Entity>,
}

impl PhysicsScene {
    pub fn bind(&mut self, world: &mut World, entity: Entity, body: impl Into<Body>) -> Result<()> {
        let body = body.into();
        ensure!(world.contains(entity), "dead entity");
        ensure!(
            world.get::<Body>(entity).is_none() && !self.owners.contains_key(&body),
            "body or entity already linked"
        );
        match body {
            Body::Rigid(id) => {
                let Some(current) = self.physics.rigid_matrix(id) else {
                    anyhow::bail!("missing rigid body")
                };
                world
                    .insert(
                        entity,
                        PhysicsPose {
                            previous: current,
                            current,
                        },
                    )
                    .unwrap();
            }
            Body::Soft(id) => ensure!(
                self.physics.world.soft_bodies.contains(id),
                "missing soft body"
            ),
        }
        world.insert(entity, body).unwrap();
        self.owners.insert(body, entity);
        Ok(())
    }

    pub fn owner(&self, body: impl Into<Body>) -> Option<Entity> {
        self.owners.get(&body.into()).copied()
    }

    /// Substitutes for Physics::step when using ECS ownership. Despawning an
    /// entity or removing its Body component also removes the owned body.
    pub fn step(&mut self, world: &mut World) {
        self.owners.retain(|&body, &mut entity| {
            if world.get::<Body>(entity) != Some(&body) {
                self.physics.remove(body);
                if matches!(body, Body::Rigid(_))
                    && !matches!(world.get::<Body>(entity), Some(Body::Rigid(_)))
                {
                    world.remove::<PhysicsPose>(entity);
                }
                return false;
            }
            let alive = match body {
                Body::Rigid(id) => self.physics.world.bodies.contains(id),
                Body::Soft(id) => self.physics.world.soft_bodies.contains(id),
            };
            if !alive {
                world.remove::<Body>(entity);
                world.remove::<PhysicsPose>(entity);
            }
            alive
        });
        self.physics.step();
        for (&body, &entity) in &self.owners {
            if let Body::Rigid(id) = body
                && let Some(current) = self.physics.rigid_matrix(id)
                && let Some(pose) = world.get_mut::<PhysicsPose>(entity)
            {
                pose.previous = pose.current;
                pose.current = current;
            }
        }
    }
}
