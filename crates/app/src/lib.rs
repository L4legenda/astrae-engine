//! Shared Astrae Engine runtime. The `astrae` binary, the `astrae-mcp` server
//! and integration tests all build on the modules below.

#[cfg(feature = "physics")]
pub use astrae_physics as physics;

pub mod benchmark;
pub mod collision;
pub mod game_loop;
pub mod headless;
pub mod room;
pub mod runtime;
mod scene_renderer;
pub mod scenes;
pub mod window;

#[cfg(test)]
#[path = "../../../ai-tests/room/checks.rs"]
mod room_checks;
