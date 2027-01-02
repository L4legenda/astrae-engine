//! Small OGG and PCM WAV audio layer for Astrae games.
//!
//! Opens the default output device once and plays files relative to the
//! project's asset root. Missing or unavailable audio devices are not fatal:
//! every call simply becomes a no-op so headless environments keep working.

#[cfg(all(feature = "preview", not(target_arch = "wasm32")))]
pub use native::preview;

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{Audio, AudioHandle};
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::{Audio, AudioHandle};
