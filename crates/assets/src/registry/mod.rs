//! Portable asset identities stored in `.astrae-engine-assets.astraedata`.
//!
//! Scenes reference assets by a stable UUID and a relative path hint. The editor
//! reconciles the committed manifest with files on disk. The local stamp cache
//! under `.astrae-engine/` only accelerates that reconciliation and is never
//! required to load a project: a clean checkout recovers identities from the
//! committed hashes and, when ambiguous, an explicit relink.
mod assign;
mod index;
mod inventory;
mod manifest;
mod scanner;

pub use assign::record_save;
pub use index::{Index, index, reopen};
pub use scanner::{Changes, Scanner};

pub const FILE: &str = ".astrae-engine-assets.astraedata";
pub const CACHE: &str = ".astrae-engine/asset-stamps.astraedata";

type Uid = String;

/// Paths that receive stable asset identities: media, native scene sources and
/// the legacy flat `scene.json`. Other JSON documents (materials, rooms) keep
/// their own path-based identity.
pub fn supported(path: &str) -> bool {
    if path.rsplit('/').next() == Some("scene.json") {
        return true;
    }
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    if path.contains('#') && matches!(ext.as_deref(), Some("glb" | "fbx" | "hdr" | "exr")) {
        return false;
    }
    matches!(
        ext.as_deref(),
        Some(
            "glb"
                | "fbx"
                | "png"
                | "pastrae"
                | "jpg"
                | "jpeg"
                | "webp"
                | "bmp"
                | "tga"
                | "gif"
                | "ico"
                | "svg"
                | "hdr"
                | "exr"
                | "ktx2"
                | "dialog"
                | "dcharacter"
                | "scene"
                | "sceneb"
        )
    )
}

use crate::files::is_portable_asset_path as portable;
