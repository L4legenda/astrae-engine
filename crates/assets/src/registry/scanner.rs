use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, anyhow, bail};

use super::assign::assign;
use super::index::{Index, LOAD, index, publish};
use super::inventory::{Inventory, format, inventory};
use super::manifest::{Manifest, Record, missing_path, read_manifest};
use super::{CACHE, FILE, portable};

/// Summary of what a scan changed, in space-separated portable paths.
#[derive(Default)]
pub struct Changes {
    pub modified: Vec<String>,
    pub moves: Vec<(String, String)>,
    pub companions: Vec<(String, String)>,
    pub refresh: bool,
    pub hashed: u64,
}

/// Incremental reconciliation of the committed manifest with the asset tree.
pub struct Scanner {
    root: PathBuf,
    old: Inventory,
    initialized: bool,
    published: Arc<Index>,
}

impl Scanner {
    pub fn new(root: &Path) -> Result<Self> {
        let root = root
            .canonicalize()
            .with_context(|| format!("resolving asset root {}", root.display()))?;
        let old = bevy_scene_format::read_limited(&root.join(CACHE), 128 << 20)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let published = index(&root)?;
        Ok(Self {
            root,
            published,
            old,
            initialized: false,
        })
    }

    /// Scan the whole asset tree. Subsequent scoped scans use `run`.
    pub fn run(&mut self, scopes: Option<&BTreeSet<PathBuf>>) -> Result<Changes> {
        self.reconcile(scopes, &[])
    }

    /// Scan changed paths while honoring paired rename notifications.
    pub fn events(
        &mut self,
        scopes: Option<&BTreeSet<PathBuf>>,
        moves: &[(String, String)],
    ) -> Result<Changes> {
        self.reconcile(scopes, moves)
    }

    fn reconcile(
        &mut self,
        scopes: Option<&BTreeSet<PathBuf>>,
        hints: &[(String, String)],
    ) -> Result<Changes> {
        let initial = !self.initialized;
        let mut changes = Changes::default();
        let (mut manifest, rev) = read_manifest(&self.root)?;
        let changed_on_disk = manifest != self.published.manifest;
        if changed_on_disk {
            Index::build(manifest.clone())?;
            let cached = Scanner::new(&self.root)?.old;
            for (path, seen) in cached {
                if self.old.get(&path) != Some(&seen) {
                    self.old.insert(path, seen);
                }
            }
        }
        // A concurrent editor can change paths outside our local notification batch.
        let scopes = if changed_on_disk || initial {
            None
        } else {
            scopes
        };
        let now = inventory(&self.root, &self.old, scopes, initial, &mut changes)?;
        if self.initialized && self.old == now && manifest == self.published.manifest {
            return Ok(changes);
        }
        let assigned = assign(&manifest, &self.old, &now, hints);
        let mut absent: std::collections::HashSet<_> = manifest.assets.keys().cloned().collect();
        let mut dirty = false;
        for (path, s) in &now {
            let id = assigned
                .get(path)
                .cloned()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            absent.remove(&id);
            let r = manifest.assets.entry(id.clone()).or_insert_with(|| {
                dirty = true;
                changes.refresh |= !initial;
                Record {
                    path: path.clone(),
                    size: s.stamp.size,
                    hash: s.hash.clone(),
                    aliases: Default::default(),
                    missing: false,
                }
            });
            if r.path != *path || r.missing {
                if r.path != *path {
                    r.aliases
                        .insert(std::mem::replace(&mut r.path, path.clone()));
                }
                r.missing = false;
                changes.refresh = true;
                dirty = true;
            }
            if r.hash != s.hash || r.size != s.stamp.size {
                r.hash = s.hash.clone();
                r.size = s.stamp.size;
                dirty = true;
            }
        }
        for uid in absent {
            let r = manifest.assets.get_mut(&uid).unwrap();
            if !r.missing {
                r.missing = true;
                dirty = true;
                changes.refresh = true;
            }
        }
        // Compare against this window's last snapshot even if another editor already
        // committed the move. Both windows must update their own scenes and undo history.
        for (id, previous) in &self.published.manifest.assets {
            if let Some(current) = manifest.assets.get(id)
                && (current.path != previous.path || current.missing != previous.missing)
            {
                let location = |r: &Record| {
                    if r.missing {
                        missing_path(id, &r.path)
                    } else {
                        r.path.clone()
                    }
                };
                changes.moves.push((location(previous), location(current)));
                if !current.missing && previous.path != current.path {
                    changes
                        .companions
                        .push((previous.path.clone(), current.path.clone()));
                }
                changes.refresh = true;
            }
        }
        for (id, current) in &manifest.assets {
            match self.published.manifest.assets.get(id) {
                Some(previous)
                    if !current.missing && (current.hash != previous.hash || previous.missing) =>
                {
                    changes.modified.push(current.path.clone());
                }
                None if self.initialized && !current.missing => {
                    changes.modified.push(current.path.clone())
                }
                _ => {}
            }
        }
        self.publish(manifest, rev, dirty)?;
        if now != self.old {
            let path = self.root.join(CACHE);
            let save = || {
                bevy_scene_format::atomic_write(
                    &path,
                    &serde_json::to_vec(&now)?,
                    bevy_scene_format::Revision::read(&path)?,
                )
            };
            if let Err(e) = save() {
                eprintln!("Could not save local asset index cache: {e}");
            }
        }
        self.old = now;
        self.initialized = true;
        Ok(changes)
    }

    pub(super) fn publish(
        &mut self,
        manifest: Manifest,
        revision: bevy_scene_format::Revision,
        dirty: bool,
    ) -> Result<()> {
        let snapshot = Arc::new(Index::build(manifest)?);
        let path = self.root.join(FILE);
        if dirty {
            let mut bytes = serde_json::to_vec_pretty(&snapshot.manifest)?;
            bytes.push(b'\n');
            bevy_scene_format::atomic_write(&path, &bytes, revision)?;
        } else if bevy_scene_format::Revision::read(&path)? != revision {
            bail!("Asset registry changed during scan");
        }
        let _load = LOAD.lock().unwrap();
        self.published = snapshot.clone();
        publish(self.root.clone(), snapshot);
        Ok(())
    }

    /// Manually bind an old UID to a replacement file of the same format. This is
    /// the clean-checkout escape hatch when several files share one digest.
    pub fn relink(&mut self, uid: &str, path: &str) -> Result<Changes> {
        let (mut m, rev) = read_manifest(&self.root)?;
        let idx = Index::build(m.clone())?;
        let missing = m
            .assets
            .get(uid)
            .filter(|r| r.missing)
            .ok_or_else(|| anyhow!("Этот ресурс уже восстановлен"))?;
        if !portable(path) || format(&missing.path) != format(path) {
            bail!("Выберите файл того же формата внутри проекта");
        }
        let target = idx
            .uid(path)
            .filter(|id| {
                m.assets
                    .get(*id)
                    .is_some_and(|r| !r.missing && r.path == path)
            })
            .ok_or_else(|| anyhow!("Файл ещё не проиндексирован"))?
            .to_owned();
        let selected = m.assets.remove(&target).unwrap();
        let record = m.assets.get_mut(uid).unwrap();
        let previous = std::mem::replace(record, selected);
        record.aliases.extend(previous.aliases);
        record.aliases.insert(previous.path.clone());
        for to in m.linked.values_mut() {
            if *to == target {
                *to = uid.to_owned();
            }
        }
        m.linked.insert(target, uid.to_owned());
        self.publish(m, rev, true)?;
        Ok(Changes {
            moves: vec![(missing_path(uid, &previous.path), path.into())],
            companions: vec![(previous.path, path.into())],
            refresh: true,
            ..Default::default()
        })
    }
}
