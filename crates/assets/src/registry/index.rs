use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, RwLock},
};

use anyhow::{Context, Result, ensure};

use super::manifest::{Manifest, missing_path, read_manifest};
use super::{Uid, portable, supported};

/// In-memory snapshot of one project's asset manifest.
#[derive(Default)]
pub struct Index {
    pub(super) manifest: Manifest,
    paths: HashMap<String, Uid>,
    historical: HashMap<String, Option<Uid>>,
}

impl Index {
    pub(super) fn build(manifest: Manifest) -> Result<Self> {
        ensure!(manifest.version == 1, "Unsupported asset registry version");
        let mut paths = HashMap::new();
        let mut aliases = HashMap::new();
        let mut historical = HashMap::new();
        for (uid, record) in &manifest.assets {
            ensure!(
                uuid::Uuid::parse_str(uid).is_ok()
                    && portable(&record.path)
                    // Keep registries from before the switch to .scene readable.
                    && (supported(&record.path) || crate::files::is_scene_json(Path::new(&record.path)))
                    && record.hash.len() == 64
                    && record.hash.bytes().all(|c| c.is_ascii_hexdigit()),
                "Invalid asset registry entry"
            );
            ensure!(
                record.missing || paths.insert(record.path.clone(), uid.clone()).is_none(),
                "Duplicate physical asset path"
            );
            for path in record.aliases.iter().chain(std::iter::once(&record.path)) {
                ensure!(portable(path), "Invalid asset alias");
                aliases
                    .entry(path.clone())
                    .and_modify(|v: &mut Option<Uid>| *v = None)
                    .or_insert_with(|| Some(uid.clone()));
            }
            for path in &record.aliases {
                historical
                    .entry(path.clone())
                    .and_modify(|v| *v = None)
                    .or_insert_with(|| Some(uid.clone()));
            }
            paths.insert(missing_path(uid, &record.path), uid.clone());
        }
        for (path, uid) in aliases {
            if let Some(uid) = uid {
                paths.entry(path).or_insert(uid);
            }
        }
        for (from, to) in &manifest.linked {
            ensure!(
                uuid::Uuid::parse_str(from).is_ok()
                    && !manifest.assets.contains_key(from)
                    && manifest.assets.contains_key(to),
                "Invalid linked asset UID"
            );
        }
        Ok(Self {
            manifest,
            paths,
            historical,
        })
    }

    /// Current asset UID for a physical or historical relative path.
    pub fn uid(&self, path: &str) -> Option<&str> {
        self.paths.get(path).map(String::as_str)
    }

    /// Resolve a stored reference to its current relative path. A known UID
    /// wins over the path hint; an unknown UID falls back to the path.
    pub fn resolve(&self, path: &str, uid: Option<&str>) -> String {
        if !portable(path) {
            return path.into();
        }
        let Some(uid) = uid.or_else(|| self.uid(path)) else {
            return path.to_owned();
        };
        let id = self
            .manifest
            .linked
            .get(uid)
            .map(String::as_str)
            .unwrap_or(uid);
        match self.manifest.assets.get(id) {
            Some(r) if !r.missing => r.path.clone(),
            // Old registries can list a JSON import that is no longer scanned.
            Some(r) if crate::files::is_scene_json(Path::new(&r.path)) => path.to_owned(),
            Some(r) => missing_path(id, &r.path),
            None => path.to_owned(), // Foreign/legacy resource UIDs use their path fallback.
        }
    }

    /// Fill a missing UID from the manifest and update the path hint.
    pub fn bind(&self, path: &mut String, uid: &mut Option<String>) {
        if uid.is_none() {
            *uid = self.uid(path).map(str::to_owned);
        }
        *path = self.resolve(path, uid.as_deref());
    }

    /// Resolve a reference read from a scene, using historical aliases when the
    /// scene has no UID yet.
    pub fn read_ref(&self, path: &mut String, uid: &mut Option<String>) {
        if uid.is_none() {
            *uid = self.historical.get(path).cloned().flatten();
        }
        self.bind(path, uid);
    }

    /// Write a reference to a scene: the current path plus a bound UID.
    pub fn save_ref(&self, path: &mut String, uid: &mut Option<String>) {
        self.bind(path, uid);
        if let Some(id) = uid.as_deref() {
            let id = self
                .manifest
                .linked
                .get(id)
                .map(String::as_str)
                .unwrap_or(id);
            if let Some(record) = self.manifest.assets.get(id) {
                path.clone_from(&record.path);
            }
        }
    }

    /// Assets whose file disappeared, as `(uid, last_known_path)`.
    pub fn missing(&self) -> impl Iterator<Item = (&str, &str)> {
        self.manifest
            .assets
            .iter()
            .filter(|(_, r)| r.missing && supported(&r.path))
            .map(|(id, r)| (id.as_str(), r.path.as_str()))
    }
}

type Snapshots = HashMap<PathBuf, Arc<Index>>;
static INDICES: LazyLock<RwLock<Snapshots>> = LazyLock::new(Default::default);
pub(super) static LOAD: Mutex<()> = Mutex::new(());

pub(super) fn publish(root: PathBuf, snapshot: Arc<Index>) {
    // Inactive project snapshots can be reconstructed from their portable manifest.
    let mut indices = INDICES.write().unwrap();
    if indices.len() >= 16
        && !indices.contains_key(&root)
        && let Some(old) = indices.keys().next().cloned()
    {
        indices.remove(&old);
    }
    indices.insert(root, snapshot);
}

/// Load the manifest, reusing the in-memory snapshot when available.
pub fn index(root: &Path) -> Result<Arc<Index>> {
    load_snapshot(root, false)
}

/// Force a fresh read of the committed manifest, used when opening a project.
pub fn reopen(root: &Path) -> Result<Arc<Index>> {
    load_snapshot(root, true)
}

fn load_snapshot(root: &Path, refresh: bool) -> Result<Arc<Index>> {
    if !refresh && let Some(index) = INDICES.read().unwrap().get(root) {
        return Ok(index.clone());
    }
    let key = astrae_io::canonicalize(root)
        .with_context(|| format!("resolving asset root {}", root.display()))?;
    let _load = LOAD.lock().unwrap();
    if !refresh && let Some(index) = INDICES.read().unwrap().get(&key) {
        return Ok(index.clone());
    }
    let snapshot = Arc::new(Index::build(read_manifest(&key)?.0)?);
    publish(key, snapshot.clone());
    Ok(snapshot)
}
