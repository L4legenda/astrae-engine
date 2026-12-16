use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::{FILE, Uid};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub(super) path: String,
    pub(super) size: u64,
    pub(super) hash: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) aliases: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) missing: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Manifest {
    pub(super) version: u32,
    pub(super) assets: BTreeMap<Uid, Record>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) linked: BTreeMap<Uid, Uid>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: 1,
            assets: BTreeMap::new(),
            linked: BTreeMap::new(),
        }
    }
}

pub(super) fn missing_path(uid: &str, path: &str) -> String {
    // Even malformed foreign UIDs cannot inject path components.
    let uid = uuid::Uuid::parse_str(uid).unwrap_or_default();
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("asset");
    format!(".astrae-engine/missing/{uid}.{ext}")
}

pub(super) fn read_manifest(root: &Path) -> Result<(Manifest, bevy_scene_format::Revision)> {
    let path = root.join(FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => {
            bail!("Asset registry must be a regular file");
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Manifest::default(), bevy_scene_format::Revision::Missing));
        }
        Err(e) => return Err(e.into()),
        _ => {}
    }
    let bytes = bevy_scene_format::read_limited(&path, 128 << 20)
        .with_context(|| format!("reading {}", path.display()))?;
    Ok((
        serde_json::from_slice(&bytes).context("parsing asset registry")?,
        bevy_scene_format::Revision::of(&bytes),
    ))
}
