#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod clock;
#[cfg(feature = "engine")]
pub mod ecs;
#[cfg(feature = "engine")]
mod garment;
mod geometry;
#[cfg(feature = "engine")]
mod mesh;
#[cfg(feature = "nedo")]
pub mod nedo;
mod world;

pub use clock::{FixedClock, STEP, STEP_SECONDS};
#[cfg(feature = "engine")]
pub use garment::{BoneCollider, Garment, Pattern, SkinPose};
pub use geometry::{Surface, Volume};
#[cfg(feature = "engine")]
pub use mesh::DynamicMesh;
pub use rapier::{RigidBodyHandle as RigidId, SoftBodyHandle as SoftId};
pub use rapier3d::prelude as rapier;
pub use world::*;

use glam::{Quat, Vec3};
use rapier::{Pose, Rotation, Vector};

// Rapier and Astrae currently use different versions of glam.
fn vector(value: Vec3) -> Vector {
    Vector::from_array(value.to_array())
}
fn vec3(value: Vector) -> Vec3 {
    Vec3::from_array(value.to_array())
}
fn pose(position: Vec3, rotation: Quat) -> Pose {
    Pose::from_parts(vector(position), Rotation::from_array(rotation.to_array()))
}
