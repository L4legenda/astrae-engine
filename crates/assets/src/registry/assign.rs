use std::{collections::HashMap, path::Path};

use anyhow::{Result, anyhow};

use super::CACHE;
use super::index::index;
use super::inventory::{Inventory, format, inventory};
use super::manifest::{Manifest, read_manifest};
use super::scanner::{Changes, Scanner};

fn unique_by<K: std::hash::Hash + Eq>(
    pairs: impl Iterator<Item = (K, String)>,
) -> HashMap<K, Option<String>> {
    let mut map = HashMap::new();
    for (k, v) in pairs {
        map.entry(k).and_modify(|v| *v = None).or_insert(Some(v));
    }
    map
}

pub(super) fn assign(
    manifest: &Manifest,
    old: &Inventory,
    now: &Inventory,
    hints: &[(String, String)],
) -> HashMap<String, String> {
    let mut assignments = HashMap::new();
    let mut used = std::collections::HashSet::new();
    // Keep an unchanged occupant first (also disambiguates hard links and equal copies).
    for (id, r) in &manifest.assets {
        if !r.missing
            && let Some(seen) = now.get(&r.path)
            && old.get(&r.path).is_some_and(|s| {
                s.stamp.identity == seen.stamp.identity
                    && s.hash == r.hash
                    && s.stamp.identity.is_some()
            })
        {
            assignments.insert(r.path.clone(), id.clone());
            used.insert(id.clone());
        }
    }
    // Replay only paired rename notifications. Atomic-save temporary names never enter
    // this map. Unpaired create/remove notifications require identity or digest evidence.
    if !hints.is_empty() {
        let mut routes: HashMap<String, &str> = manifest
            .assets
            .iter()
            .filter(|(_, r)| !r.missing)
            .map(|(id, r)| (r.path.clone(), id.as_str()))
            .collect();
        for (from, to) in hints {
            if let Some(id) = routes.remove(from.as_str()) {
                if format(from) == format(to) {
                    routes.insert(to.clone(), id);
                }
                continue;
            }
            let prefix = format!("{from}/");
            let descendants: Vec<_> = routes
                .keys()
                .filter_map(|path| {
                    path.strip_prefix(&prefix)
                        .map(|tail| (path.clone(), format!("{to}/{tail}")))
                })
                .collect();
            for (old, new) in descendants {
                if let Some(id) = routes.remove(&old) {
                    routes.insert(new, id);
                }
            }
        }
        for (path, id) in routes {
            if manifest.assets[id].path != path
                && now.contains_key(&path)
                && !used.contains(id)
                && !assignments.contains_key(&path)
            {
                assignments.insert(path, id.into());
                used.insert(id.into());
            }
        }
    }
    // Identity on this volume takes precedence over names. Without a cache only
    // a one-to-one full digest match may infer a move.
    for by_identity in [true, false] {
        let before = unique_by(
            manifest
                .assets
                .iter()
                .filter(|(id, _)| !used.contains(*id))
                .filter_map(|(id, r)| {
                    let key = if by_identity {
                        let s = old.get(&r.path)?;
                        if r.missing || s.hash != r.hash {
                            return None;
                        }
                        s.stamp.identity.clone()?
                    } else {
                        format!("{}:{}", r.size, r.hash)
                    };
                    Some(((format(&r.path), key), id.clone()))
                }),
        );
        let after = unique_by(
            now.iter()
                .filter(|(path, _)| !assignments.contains_key(*path))
                .filter_map(|(path, s)| {
                    let key = if by_identity {
                        s.stamp.identity.clone()?
                    } else {
                        format!("{}:{}", s.stamp.size, s.hash)
                    };
                    Some(((format(path), key), path.clone()))
                }),
        );
        for (key, path) in after {
            if let (Some(path), Some(Some(id))) = (path, before.get(&key)) {
                assignments.insert(path, id.clone());
                used.insert(id.clone());
            }
        }
        if by_identity {
            // The current path and digest survive a clean checkout, including identical copies.
            for (id, r) in &manifest.assets {
                if !r.missing
                    && !used.contains(id)
                    && !assignments.contains_key(&r.path)
                    && now.get(&r.path).is_some_and(|s| s.hash == r.hash)
                {
                    assignments.insert(r.path.clone(), id.clone());
                    used.insert(id.clone());
                }
            }
        }
    }
    for (id, r) in &manifest.assets {
        if !r.missing
            && !used.contains(id)
            && now.contains_key(&r.path)
            && !assignments.contains_key(&r.path)
        {
            assignments.insert(r.path.clone(), id.clone());
        }
    }
    assignments
}

/// Atomic asset saves replace the filesystem object. Persist the new evidence before
/// reporting the save complete, even if an external manager moves the result before
/// the next scan.
pub fn record_save(root: &Path, absolute: &Path) -> Result<()> {
    let relative = absolute
        .strip_prefix(root)
        .map_err(|_| anyhow!("Saved asset outside project"))?;
    let path = relative
        .to_str()
        .ok_or_else(|| anyhow!("Invalid asset path"))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    let index = index(root)?;
    let Some(uid) = index.uid(&path) else {
        return Ok(());
    };
    let files = inventory(
        root,
        &Inventory::new(),
        Some(&[relative.to_owned()].into_iter().collect()),
        true,
        &mut Changes::default(),
    )?;
    let seen = files
        .get(&path)
        .ok_or_else(|| anyhow!("Saved asset disappeared before indexing"))?;
    let mut scanner = Scanner::new(root)?;
    for attempt in 0..4 {
        let (mut manifest, rev) = read_manifest(root)?;
        let Some(record) = manifest.assets.get_mut(uid) else {
            return Ok(());
        };
        if record.path != path || record.missing {
            return Ok(());
        }
        let dirty = record.size != seen.stamp.size || record.hash != seen.hash;
        record.size = seen.stamp.size;
        record.hash.clone_from(&seen.hash);
        match scanner.publish(manifest, rev, dirty) {
            Ok(()) => {
                // The portable hash is sufficient without the cache. An unchanged copy can
                // also be distinguished locally by the newly saved filesystem identity.
                let cache = root.join(CACHE);
                let bytes = bevy_scene_format::read_limited(&cache, 128 << 20).unwrap_or_default();
                let mut stamps: Inventory = serde_json::from_slice(&bytes).unwrap_or_default();
                stamps.insert(path.clone(), seen.clone());
                let expected = if bytes.is_empty() {
                    bevy_scene_format::Revision::Missing
                } else {
                    bevy_scene_format::Revision::of(&bytes)
                };
                let _ = bevy_scene_format::atomic_write(
                    &cache,
                    &serde_json::to_vec(&stamps)?,
                    expected,
                );
                return Ok(());
            }
            Err(_) if attempt < 3 => std::thread::sleep(std::time::Duration::from_millis(30)),
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}
