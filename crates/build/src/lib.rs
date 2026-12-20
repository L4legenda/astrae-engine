//! Maintenance for the private intermediate directory selected by .cargo/config.toml.
//! It never discovers caches from a game manifest, the current project or target-dir.

use std::{
    collections::HashMap,
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

mod layout;

const MIB: u64 = 1024 * 1024;
const DEFAULT_MIB: u64 = 8192;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Kind {
    Incremental,
    Cargo,
}

#[derive(Debug, Eq, PartialEq)]
struct Stamp {
    oldest: Option<SystemTime>,
    newest: SystemTime,
    bytes: u64,
    files: u64,
}

struct Entry {
    kind: Kind,
    family: String,
    configuration: Option<(u64, u64)>,
    paths: Vec<PathBuf>,
    stamp: Stamp,
}

impl Entry {
    fn push(
        entries: &mut Vec<Self>,
        family: String,
        configuration: Option<(u64, u64)>,
        paths: Vec<PathBuf>,
    ) {
        if let Ok(stamp) = layout::stamp(&paths) {
            entries.push(Self {
                kind: if configuration.is_some() {
                    Kind::Cargo
                } else {
                    Kind::Incremental
                },
                family,
                configuration,
                paths,
                stamp,
            });
        }
    }

    fn remove(&self, profile: &Path) -> io::Result<()> {
        // Recheck after obtaining Cargo's lock. The unlocked inventory may be stale.
        for path in &self.paths {
            if !path.starts_with(profile) || path.canonicalize()? != *path {
                return Err(io::Error::other("Build cache path changed"));
            }
        }
        if layout::stamp(&self.paths)? != self.stamp {
            return Err(io::Error::other("Build cache contents changed"));
        }
        // In the legacy layout invalidate the fingerprint before removing products.
        for path in &self.paths {
            if layout::directory(path) {
                fs::remove_dir_all(path)?;
            } else if layout::file(path) {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }
}

fn lock(profile: &Path) -> Option<File> {
    let path = profile.join(".cargo-build-lock");
    if !layout::file(&path) || profile.canonicalize().ok()? != profile {
        return None;
    }
    let handle = File::options().read(true).write(true).open(path).ok()?;
    handle.try_lock().ok()?;
    layout::managed(profile).then_some(handle)
}

struct Candidate {
    profile: PathBuf,
    expired: bool,
    entry: Entry,
}

fn candidates(profile: &Path, mut entries: Vec<Entry>, now: SystemTime, plan: &mut Vec<Candidate>) {
    let age = |entry: &Entry| now.duration_since(entry.stamp.newest).unwrap_or_default();
    let dormant = entries.iter().all(|entry| age(entry) >= 60 * DAY);
    entries.sort_by(|a, b| {
        b.stamp
            .newest
            .cmp(&a.stamp.newest)
            .then_with(|| a.paths[0].cmp(&b.paths[0]))
    });
    let mut recent = HashMap::<(Kind, String), usize>::new();
    let mut configurations = HashMap::new();
    for entry in entries {
        let count = recent
            .entry((entry.kind, entry.family.clone()))
            .or_default();
        *count += 1;
        // Keep distinct dependency versions and check/build/test profiles warm.
        // Feature changes alone do not earn another protected slot each time.
        let active = entry.configuration.is_some_and(|config| {
            let copies = configurations
                .entry((entry.family.clone(), config))
                .or_insert(0);
            *copies += 1;
            *copies <= 2 && age(&entry) < 30 * DAY
        });
        if !dormant && (*count <= 2 || active) {
            continue;
        }
        plan.push(Candidate {
            profile: profile.to_owned(),
            expired: age(&entry) >= 30 * DAY,
            entry,
        });
    }
}

fn collect(home: &Path, limit: u64, now: SystemTime) -> io::Result<usize> {
    let astrae = home.join("astrae");
    let root = astrae.join("build-v1");
    if !layout::directory(&astrae) || !layout::directory(&root) {
        return Ok(0);
    }
    let root = root.canonicalize()?;
    let mut total = 0_u64;
    let mut measured = Vec::new();
    let mut plan = Vec::new();
    for profile in layout::profiles(&root) {
        // Don't scan a busy profile. Avoid holding a lock during a potentially slow walk.
        if lock(&profile).is_none() {
            continue;
        }
        // Older Cargo also keeps unhashed executables in deps/. Count them
        // against the budget even though they are never eviction candidates.
        if let Ok(stamp) = layout::stamp(std::slice::from_ref(&profile)) {
            total = total.saturating_add(stamp.bytes);
            measured.push((profile, stamp.oldest));
        } else {
            // A link or a disappearing file must not invalidate other complete units.
            let entries = layout::inventory(&profile);
            for entry in &entries {
                total = total.saturating_add(entry.stamp.bytes);
            }
            candidates(&profile, entries, now, &mut plan);
        }
    }
    // Common case: a young cache under budget. Don't read hundreds of fingerprints.
    for (profile, oldest) in measured {
        let expired =
            oldest.is_some_and(|time| now.duration_since(time).unwrap_or_default() >= 30 * DAY);
        if total > limit || expired {
            candidates(&profile, layout::inventory(&profile), now, &mut plan);
        }
    }
    plan.sort_by_key(|item| (!item.expired, item.entry.kind, item.entry.stamp.newest));
    let mut removed = 0;
    for item in plan {
        if !item.expired && total <= limit {
            break;
        }
        let Some(_lock) = lock(&item.profile) else {
            continue;
        };
        if item.entry.remove(&item.profile).is_ok() {
            total = total.saturating_sub(item.entry.stamp.bytes);
            removed += 1;
        }
    }
    Ok(removed)
}

/// Best effort. No new cache is created just by starting the editor.
pub fn maintain() -> io::Result<usize> {
    let home = env::var_os("CARGO_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|path| path.join(".cargo")));
    let Some(home) = home else {
        return Ok(0);
    };
    let budget = env::var("ASTRAE_BUILD_CACHE_MIB")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(DEFAULT_MIB);
    collect(&home, budget.saturating_mul(MIB), SystemTime::now())
}

#[cfg(test)]
mod tests;
