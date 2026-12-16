//! Windowless rendering and deterministic simulation for automation, CI and
//! the MCP server.
//!
//! A [`Session`] owns a scene or room, steps the simulation at a fixed 60 Hz
//! and renders frames into an offscreen texture. The GPU device is created
//! lazily, so state-only sessions work without a graphics device.

mod cli;
mod script;
mod session;

pub use crate::scenes::{Input, Kind};
pub use cli::{CameraOverride, Options, run, run_cli};
pub use script::{Script, Step, run_script};
pub use session::{KEY_NAMES, Keys, Session, TICK, save_png};
