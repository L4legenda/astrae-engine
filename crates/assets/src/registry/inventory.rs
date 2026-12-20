use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use super::scanner::Changes;
use super::supported;
use crate::files::{is_ignored, is_image, portable_asset_path, relevant};
use crate::images;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    pub(super) size: u64,
    pub(super) modified: u128,
    pub(super) identity: Option<String>,
}

#[cfg(windows)]
fn file_key(path: &Path, _meta: &fs::Metadata) -> Result<Option<String>> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_READ_ATTRIBUTES, GetFileInformationByHandle,
    };
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .open(path)?;
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // The owned handle outlives the call and the OS initializes info on success.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let i = unsafe { info.assume_init() };
    Ok(((i.nFileIndexHigh, i.nFileIndexLow) != (0, 0)).then(|| {
        format!(
            "{}:{}:{}:{}:{}",
            i.dwVolumeSerialNumber,
            i.nFileIndexHigh,
            i.nFileIndexLow,
            i.ftCreationTime.dwHighDateTime,
            i.ftCreationTime.dwLowDateTime
        )
    }))
}

#[cfg(unix)]
fn file_key(_path: &Path, m: &fs::Metadata) -> Result<Option<String>> {
    use std::os::unix::fs::MetadataExt;
    Ok(m.created()
        .ok()
        .map(|birth| format!("{}:{}:{birth:?}", m.dev(), m.ino())))
}

#[cfg(not(any(windows, unix)))]
fn file_key(_path: &Path, _meta: &fs::Metadata) -> Result<Option<String>> {
    Ok(None)
}

pub(super) fn stamp(path: &Path, m: &fs::Metadata) -> Result<Stamp> {
    Ok(Stamp {
        size: m.len(),
        modified: m
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        identity: file_key(path, m)?,
    })
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Seen {
    pub(super) stamp: Stamp,
    pub(super) hash: String,
}

pub(super) type Inventory = BTreeMap<String, Seen>;

pub(super) fn format(path: &str) -> String {
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "jpeg" { "jpg".into() } else { ext }
}

pub(super) fn inventory(
    root: &Path,
    old: &Inventory,
    scopes: Option<&BTreeSet<PathBuf>>,
    initial: bool,
    stats: &mut Changes,
) -> Result<Inventory> {
    let mut found = if scopes.is_some() && !initial {
        old.clone()
    } else {
        Inventory::new()
    };
    let mut pending = vec![];
    if let Some(paths) = scopes {
        for rel in paths {
            if !relevant(rel) {
                continue;
            }
            // A directory event covers its descendants. Removing by ordered prefix avoids
            // walking every unrelated record for every newly created file in a batch.
            if rel.ancestors().skip(1).any(|p| paths.contains(p)) {
                continue;
            }
            if initial && !supported(&rel.to_string_lossy()) {
                continue;
            }
            let Some(name) = portable_asset_path(rel) else {
                continue;
            };
            if !initial {
                found.remove(&name);
                let prefix = format!("{name}/");
                let children: Vec<_> = found
                    .range(prefix.clone()..)
                    .take_while(|(p, _)| p.starts_with(&prefix))
                    .map(|(p, _)| p.clone())
                    .collect();
                for child in children {
                    found.remove(&child);
                }
            }
            if let Ok(physical) = root.join(rel).canonicalize()
                && !physical.starts_with(root)
            {
                continue;
            }
            // An external tool can remove or restore just the source image.
            // Its sidecar then becomes or ceases to be an independent asset,
            // even if the watcher reported no changes to the document itself.
            if is_image(rel) && !images::is_document(rel) {
                let doc = images::companion(rel);
                if !paths.contains(&doc) {
                    found.remove(&format!("{name}.pastrae"));
                    if !root.join(rel).is_file() {
                        pending.push(doc);
                    }
                }
            }
            pending.push(rel.clone());
        }
    } else {
        pending.push(PathBuf::new())
    }
    let mut keys: HashMap<&str, Option<&Seen>> = HashMap::new();
    for s in old.values() {
        if let Some(k) = s.stamp.identity.as_deref() {
            keys.entry(k).and_modify(|v| *v = None).or_insert(Some(s));
        }
    }
    while let Some(rel) = pending.pop() {
        let abs = root.join(&rel);
        let m = match fs::symlink_metadata(&abs) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_dir() {
            for entry in fs::read_dir(abs)? {
                let path = rel.join(entry?.file_name());
                if !is_ignored(&path) {
                    pending.push(path)
                }
            }
            continue;
        }
        let Some(name) = portable_asset_path(&rel) else {
            continue;
        };
        if !m.is_file() || !supported(&name) || images::is_companion(root, &rel) {
            continue;
        }
        let stamp_before = stamp(&abs, &m)?;
        let cached = old
            .get(&name)
            .filter(|p| p.stamp == stamp_before)
            .or_else(|| {
                keys.get(stamp_before.identity.as_deref()?)
                    .copied()
                    .flatten()
                    .filter(|p| p.stamp == stamp_before)
            });
        let item = if let Some(cached) = cached {
            cached.clone()
        } else {
            let mut hasher = blake3::Hasher::new();
            let mut reader = fs::File::open(&abs)?;
            let bytes = std::io::copy(&mut reader, &mut hasher)?;
            if bytes != stamp_before.size || stamp(&abs, &fs::metadata(&abs)?)? != stamp_before {
                bail!("Asset changed during indexing");
            }
            stats.hashed += bytes;
            Seen {
                stamp: stamp_before,
                hash: hasher.finalize().to_hex().to_string(),
            }
        };
        found.insert(name, item);
    }
    Ok(found)
}
