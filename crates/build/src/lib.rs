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
const MAX_MIB: u64 = 8192;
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
    recent: bool,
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
        // Retention is a preference only. Even a single variant can exceed the cap.
        let recent = !dormant && (*count <= 2 || active);
        plan.push(Candidate {
            profile: profile.to_owned(),
            recent,
            expired: !recent && age(&entry) >= 30 * DAY,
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
    let profiles = layout::profiles(&root);
    for profile in &profiles {
        // Count busy profiles too, but never evict from them without Cargo's lock.
        let stamp = layout::usage(profile)?;
        total = total.saturating_add(stamp.bytes);
        measured.push((profile, stamp.oldest));
    }
    // Common case: a young cache under budget. Don't read hundreds of fingerprints.
    for (profile, oldest) in measured {
        let expired =
            oldest.is_some_and(|time| now.duration_since(time).unwrap_or_default() >= 30 * DAY);
        if (total > limit || expired) && lock(profile).is_some() {
            candidates(profile, layout::inventory(profile), now, &mut plan);
        }
    }
    plan.sort_by_key(|item| {
        (
            !item.expired,
            item.recent,
            item.entry.kind,
            item.entry.stamp.newest,
        )
    });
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
    if removed != 0 || total > limit {
        let remaining = layout::profiles(&root)
            .iter()
            .try_fold(0u64, |sum, profile| {
                layout::usage(profile).map(|s| sum.saturating_add(s.bytes))
            })?;
        if remaining > limit {
            eprintln!(
                "Astrae cache still over limit ({remaining} > {limit} bytes). Busy or unrecognized files retained. Will retry on next maintenance."
            );
        }
    }
    Ok(removed)
}

/// Enforce the shared cap without creating an absent cache.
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
        .unwrap_or(MAX_MIB)
        .min(MAX_MIB);
    collect(&home, budget.saturating_mul(MIB), SystemTime::now())
}

#[cfg(test)]
mod tests;
