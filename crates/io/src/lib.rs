//! Read-only access to project assets. Native builds keep OS file semantics.
#[cfg(not(target_arch = "wasm32"))]
pub use std::fs::{File, canonicalize, metadata, read, read_to_string, symlink_metadata};

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::*;

pub fn is_file(path: impl AsRef<std::path::Path>) -> bool {
    metadata(path).is_ok_and(|m| m.is_file())
}

pub fn exists(path: impl AsRef<std::path::Path>) -> bool {
    metadata(path).is_ok()
}
