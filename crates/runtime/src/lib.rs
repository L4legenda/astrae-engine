//! ECS simulation, camera interpolation and scene rendering shared by windowed
//! and offscreen players. Callers install their own fixed-step systems.
pub mod collision;
pub mod game_loop;
mod scene_renderer;
mod world;

pub use scene_renderer::SceneRenderer;
pub use world::{CameraUpdate, FixedUpdate, MeshRenderer, MovingTransform, Runtime, forward, turn};

#[cfg(test)]
mod tests;
