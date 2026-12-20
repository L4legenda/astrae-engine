//! Desktop player and benchmarks. Keep the original application API available
//! to users while tools can depend on the windowless session directly.

#[cfg(feature = "physics")]
pub use astrae_physics as physics;

pub use astrae_headless as headless;
pub use astrae_headless::{collision, room, scenes};
pub use astrae_runtime as runtime;
pub use astrae_runtime::game_loop;
pub mod benchmark;
pub mod window;
