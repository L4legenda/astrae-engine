//! Astrae's editor-only photo engine. Document commands and brush presets are
//! adapted from bevy-editor d534202. UI and file publication belong to the host.
mod book;
pub mod brushes;
mod document;
pub mod photo_effect_params;
pub mod planes;
mod storage;
pub use book::Book;
pub use document::*;
pub use photocraft_color as color;
pub use photocraft_doc as doc;
pub use photocraft_engine as engine;
pub use photocraft_geom as geom;
pub use photocraft_paint as paint;
pub use photocraft_raster as raster;
use serde::{Deserialize, Serialize};
pub use storage::{Prepared, Save, Version};

/// Model-space rotations are relative to the rest pose, keyed by joint path.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ModelReference {
    pub asset: String,
    pub uid: Option<String>,
    pub center: [f32; 2],
    pub scale: f32,
    /// Model rotation about its rest pivot. The camera is orthographic.
    pub rotation: [f32; 4],
    pub camera: [f32; 4],
    pub joints: std::collections::BTreeMap<String, [f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_frame: Option<u64>,
}

impl ModelReference {
    const PREFIX: &str = "astrae:reference:1:";
    pub fn to_xmp(&self) -> Result<std::sync::Arc<str>, String> {
        let json = serde_json::to_string(self).map_err(|e| e.to_string())?;
        Ok(format!("{}{json}", Self::PREFIX).into())
    }
    pub fn read(layer: &doc::Layer) -> Option<Self> {
        let json = layer.xmp.as_deref()?.strip_prefix(Self::PREFIX)?;
        let model: Self = serde_json::from_str(json).ok()?;
        let rotation = |q: &[f32; 4]| (q.iter().map(|x| x * x).sum::<f32>() - 1.).abs() < 0.001;
        (model.scale.is_finite()
            && model.scale > 0.
            && model.center.iter().all(|n| n.is_finite())
            && rotation(&model.rotation)
            && rotation(&model.camera)
            && model.joints.len() <= 4096
            && model.joints.values().all(rotation)
            && astrae_assets::files::is_portable_asset_path(&model.asset))
        .then_some(model)
    }
}

pub struct ReferenceTarget {
    pub packet: std::sync::Arc<str>,
}
