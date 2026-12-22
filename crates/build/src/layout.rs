//! Only inventory complete, recognizable units in Astrae's private build directory.
//! A change in Cargo's internal layout must cause a skip, never a wider deletion.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use super::{Entry, Stamp};

fn redirected(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}

pub(super) fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !redirected(&m))
}

pub(super) fn file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !redirected(&m))
}

fn children(path: &Path) -> impl Iterator<Item = fs::DirEntry> {
    let entries = if directory(path) {
        fs::read_dir(path).ok()
    } else {
        None
    };
    entries.into_iter().flatten().filter_map(Result::ok)
}

fn hex(value: &str, width: usize) -> bool {
    value.len() == width && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn managed(profile: &Path) -> bool {
    let Some(workspace) = profile.parent() else {
        return false;
    };
    directory(profile)
        && tagged(workspace)
        && fs::symlink_metadata(profile.join(".cargo-artifact-lock"))
            .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
}

fn tagged(workspace: &Path) -> bool {
    let tag = workspace.join("CACHEDIR.TAG");
    directory(workspace)
        && file(&tag)
        && fs::read(tag)
            .is_ok_and(|bytes| bytes.starts_with(b"Signature: 8a477f597d28d172789f06886806bc55"))
}

// Cargo splits {workspace-path-hash} into two levels, e.g. 41/4c756a05115cc4.
pub(super) fn profiles(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    for prefix in children(root) {
        if !hex(&prefix.file_name().to_string_lossy(), 2) {
            continue;
        }
        for workspace in children(&prefix.path()) {
            let path = workspace.path();
            if !hex(&workspace.file_name().to_string_lossy(), 14) || !directory(&path) {
                continue;
            }
            if !tagged(&path) {
                continue;
            }
            // Cargo places explicit --target builds one tagged level deeper.
            // Discover custom profiles by their Cargo lock, never by name alone.
            for child in children(&path) {
                let dir = child.path();
                if tagged(&dir) {
                    result.extend(children(&dir).map(|item| item.path()));
                } else {
                    result.push(dir);
                }
            }
        }
    }
    result.retain(|p| managed(p) && file(&p.join(".cargo-build-lock")));
    result
}

fn measure(path: &Path, info: fs::Metadata, stamp: &mut Stamp, strict: bool) -> io::Result<()> {
    if redirected(&info) || !(info.is_file() || info.is_dir()) {
        return if strict {
            Err(io::Error::other("Unexpected link or special file"))
        } else {
            Ok(())
        };
    }
    let modified = info.modified()?;
    stamp.newest = stamp.newest.max(modified);
    if info.is_file() {
        stamp.oldest = Some(stamp.oldest.unwrap_or(modified).min(modified));
        stamp.bytes = stamp.bytes.saturating_add(info.len());
        stamp.files += 1;
    } else {
        for child in fs::read_dir(path)? {
            let child = child?;
            let result = child
                .metadata()
                .and_then(|info| measure(&child.path(), info, stamp, strict));
            if let Err(error) = result
                && (strict || error.kind() != io::ErrorKind::NotFound)
            {
                return Err(error);
            }
        }
    }
    Ok(())
}

pub(super) fn stamp(paths: &[PathBuf]) -> io::Result<Stamp> {
    scan(paths, true)
}

// Size accounting tolerates links without following them. Deletion never does.
pub(super) fn usage(profile: &Path) -> io::Result<Stamp> {
    scan(&[profile.to_owned()], false)
}

fn scan(paths: &[PathBuf], strict: bool) -> io::Result<Stamp> {
    let mut result = Stamp {
        oldest: None,
        newest: SystemTime::UNIX_EPOCH,
        bytes: 0,
        files: 0,
    };
    for path in paths {
        measure(path, fs::symlink_metadata(path)?, &mut result, strict)?;
    }
    Ok(result)
}

fn complete_sessions(path: &Path) -> io::Result<bool> {
    let mut complete = false;
    for item in fs::read_dir(path)? {
        let item = item?;
        let name = item.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("s-") {
            return Ok(false);
        }
        if name.ends_with(".lock") && file(&item.path()) {
            continue;
        }
        let Some((session, hash)) = name.rsplit_once('-') else {
            return Ok(false);
        };
        // In particular, never remove an interrupted "-working" session.
        if hash.len() != 25
            || !hash.bytes().all(|b| b.is_ascii_alphanumeric())
            || !directory(&item.path())
            || !file(&item.path().join("dep-graph.bin"))
            || !file(&path.join(format!("{session}.lock")))
        {
            return Ok(false);
        }
        for product in fs::read_dir(item.path())? {
            let product = product?;
            let name = product.file_name();
            let name = name.to_string_lossy();
            let known = matches!(
                name.as_ref(),
                "dep-graph.bin"
                    | "query-cache.bin"
                    | "work-products.bin"
                    | "thin-lto-past-keys.bin"
                    | "metadata.rmeta"
            ) || name.split_once('.').is_some_and(|(id, ext)| {
                id.len() == 25
                    && id.bytes().all(|b| b.is_ascii_alphanumeric())
                    && matches!(ext, "o" | "pre-lto.bc")
            });
            if !known || !product.file_type()?.is_file() {
                return Ok(false);
            }
        }
        complete = true;
    }
    Ok(complete)
}

fn target_name(stem: &str) -> Option<&str> {
    let target = stem.strip_prefix("test-").unwrap_or(stem);
    [
        "lib-",
        "bin-",
        "example-",
        "integration-test-",
        "bench-",
        "build-script-",
        "run-build-script-",
    ]
    .iter()
    .find_map(|prefix| target.strip_prefix(prefix))
    .filter(|name| !name.is_empty())
}

fn only_names(path: &Path, allowed: &[&str]) -> bool {
    fs::read_dir(path).is_ok_and(|mut items| {
        items.all(|item| {
            item.is_ok_and(|item| {
                item.file_name()
                    .to_str()
                    .is_some_and(|name| allowed.contains(&name))
            })
        })
    })
}

fn unit(fingerprint: &Path) -> Option<(String, (u64, u64))> {
    children(fingerprint).find_map(|item| {
        let name = item.file_name();
        let stem = name.to_str()?.strip_suffix(".json")?;
        target_name(stem)?;
        // A failed build may leave JSON and an empty or invalid fingerprint.
        let marker = fingerprint.join(stem);
        if !file(&item.path())
            || !file(&marker)
            || !fs::read_to_string(&marker).is_ok_and(|s| hex(&s, 16))
            || !only_names(
                fingerprint,
                &[
                    stem,
                    &format!("{stem}.json"),
                    "invoked.timestamp",
                    &format!("dep-{stem}"),
                    &format!("output-{stem}"),
                ],
            )
        {
            return None;
        }
        let json: serde_json::Value = serde_json::from_slice(&fs::read(item.path()).ok()?).ok()?;
        let config = (json.get("path")?.as_u64()?, json.get("profile")?.as_u64()?);
        Some((stem.to_owned(), config))
    })
}

fn hashed(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once('-').filter(|(_, hash)| hex(hash, 16))
}

fn script_directory(path: &Path, unit: &str, hash: &str) -> bool {
    if !directory(path) {
        return false;
    }
    if unit.starts_with("run-build-script-") {
        return only_names(
            path,
            &[
                "invoked.timestamp",
                "out",
                "output",
                "root-output",
                "stderr",
            ],
        );
    }
    let Some(target) = unit.strip_prefix("build-script-") else {
        return false;
    };
    let krate = target.replace('-', "_");
    let stem = format!("{krate}-{hash}");
    only_names(
        path,
        &[
            target,
            &format!("{target}.exe"),
            &format!("{krate}.pdb"),
            &stem,
            &format!("{stem}.d"),
            &format!("{stem}.exe"),
            &format!("{stem}.pdb"),
        ],
    )
}

// Before Cargo 1.100 each fingerprint, dependency and build script lived in a
// different directory. Remove a unit only with its matching fingerprint.
fn legacy(profile: &Path, entries: &mut Vec<Entry>) {
    let mut products: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for item in children(&profile.join("deps")).chain(children(&profile.join("examples"))) {
        let name = item.file_name();
        let name = name.to_string_lossy();
        let (stem, ext) = name.split_once('.').unwrap_or((&name, ""));
        // Incremental builds also link codegen objects into deps/.
        let object =
            ext.strip_suffix(".rcgu.o").is_some_and(|key| {
                let mut parts = key.split('.');
                parts.next().is_some_and(|id| {
                    id.len() == 25 && id.bytes().all(|b| b.is_ascii_alphanumeric())
                }) && parts.next().is_some_and(|id| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
                }) && parts.next().is_none()
            });
        if !object
            && !matches!(
                ext,
                "" | "d"
                    | "rlib"
                    | "rmeta"
                    | "exe"
                    | "dll"
                    | "dll.exp"
                    | "dll.lib"
                    | "pdb"
                    | "so"
                    | "dylib"
                    | "a"
                    | "lib"
            )
        {
            continue;
        }
        if hashed(stem).is_some() && file(&item.path()) {
            products
                .entry(stem.to_owned())
                .or_default()
                .push(item.path());
        }
    }
    let build = profile.join("build");
    for fingerprint in children(&profile.join(".fingerprint")) {
        let name = fingerprint.file_name();
        let name = name.to_string_lossy();
        let Some((package, hash)) = hashed(&name) else {
            continue;
        };
        let Some((name_in_package, config)) = unit(&fingerprint.path()) else {
            continue;
        };
        let mut paths = vec![fingerprint.path()];
        if directory(&build) && script_directory(&build.join(name.as_ref()), &name_in_package, hash)
        {
            paths.push(build.join(name.as_ref()));
        }
        if let Some(target) = target_name(&name_in_package) {
            let krate = target.replace('-', "_");
            let library = format!("lib{krate}");
            for stem in [target, &krate, &library] {
                if let Some(files) = products.remove(&format!("{stem}-{hash}")) {
                    paths.extend(files);
                }
            }
        }
        if paths.len() > 1 {
            Entry::push(
                entries,
                format!("{package}/{name_in_package}"),
                Some(config),
                paths,
            );
        }
    }
}

pub(super) fn inventory(profile: &Path) -> Vec<Entry> {
    let mut entries = Vec::new();
    for variant in children(&profile.join("incremental")) {
        let name = variant.file_name();
        let name = name.to_string_lossy();
        if let Some((krate, hash)) = name.rsplit_once('-')
            && hash.len() == 13
            && hash.bytes().all(|b| b.is_ascii_alphanumeric())
            && directory(&variant.path())
            && complete_sessions(&variant.path()).unwrap_or(false)
        {
            Entry::push(&mut entries, krate.to_owned(), None, vec![variant.path()]);
        }
    }
    legacy(profile, &mut entries);
    // Since 1.100 Cargo groups a unit under build/<package>/<hash>.
    for package in children(&profile.join("build")) {
        for folder in children(&package.path()) {
            if hex(&folder.file_name().to_string_lossy(), 16)
                && directory(&folder.path())
                && directory(&folder.path().join("out"))
                && only_names(&folder.path(), &["fingerprint", "out", "run"])
                && let Some((name, config)) = unit(&folder.path().join("fingerprint"))
            {
                let package = package.file_name();
                let key = format!("{}/{name}", package.to_string_lossy());
                Entry::push(&mut entries, key, Some(config), vec![folder.path()]);
            }
        }
    }
    entries
}
