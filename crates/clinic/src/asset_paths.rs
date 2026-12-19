//! Runtime aliases for assets renamed inside the game's asset directory.
//! Mirrors the original Bevy game: `asset-paths.json` is authoritative, the
//! old sidecar name is read when the main file is absent.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

const FILE: &str = "asset-paths.json";
const LEGACY_FILE: &str = ".bevy-editor-asset-moves.json";

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn relative(path: &Path) -> io::Result<PathBuf> {
    let value = path
        .to_str()
        .ok_or_else(|| invalid("Asset paths must be UTF-8"))?
        .replace('\\', "/");
    if value.starts_with('/') || value.contains(':') || value.contains('\0') {
        return Err(invalid("Asset paths must be relative to the asset root"));
    }
    let mut normalized = PathBuf::new();
    for part in value.split('/') {
        match part {
            "" | "." => {}
            ".." if !normalized.pop() => return Err(invalid("Asset path leaves the asset root")),
            ".." => {}
            part => normalized.push(part),
        }
    }
    Ok(normalized)
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawRedirects {
    moves: BTreeMap<String, String>,
    origins: BTreeMap<String, String>,
}

#[derive(Default)]
pub(crate) struct Redirects {
    index: Option<std::sync::Arc<astrae_assets::registry::Index>>,
    moves: BTreeMap<PathBuf, PathBuf>,
    origins: BTreeMap<PathBuf, PathBuf>,
}

impl Redirects {
    pub(crate) fn read(root: &Path) -> io::Result<Self> {
        let mut redirects = Self::read_sidecar(root)?;
        // A scene may still refer to a historical Bevy name after the
        // same asset is moved again in the Astrae browser.
        redirects.index = Some(astrae_assets::registry::index(root).map_err(io::Error::other)?);
        Ok(redirects)
    }

    fn read_sidecar(root: &Path) -> io::Result<Self> {
        for name in [FILE, LEGACY_FILE] {
            let path = root.join(name);
            match std::fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(invalid("The asset path sidecar must not be a symlink"));
                }
                Ok(_) => return Self::parse(&std::fs::read(path)?),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Self::default())
    }

    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let parsed: RawRedirects = serde_json::from_slice(bytes).map_err(io::Error::other)?;
        let moves = Self::normalize(parsed.moves)?;
        let origins = Self::normalize(parsed.origins)?;
        let result = Self {
            index: None,
            moves: moves.into_iter().filter(|(from, to)| from != to).collect(),
            origins,
        };
        for (from, to) in &result.moves {
            if from.starts_with(to) || to.starts_with(from) {
                return Err(invalid("Invalid or expanding asset alias prefix"));
            }
            result.resolve(from)?;
        }
        for physical in result.origins.keys() {
            if result.resolve(physical)? != *physical {
                return Err(invalid(
                    "Original asset names must identify current physical paths",
                ));
            }
        }
        Ok(result)
    }

    fn normalize(paths: BTreeMap<String, String>) -> io::Result<BTreeMap<PathBuf, PathBuf>> {
        let mut result = BTreeMap::new();
        for (from, to) in paths {
            let (from, to) = (relative(Path::new(&from))?, relative(Path::new(&to))?);
            if from.as_os_str().is_empty() || to.as_os_str().is_empty() {
                return Err(invalid("The asset root cannot be an alias"));
            }
            if let Some(previous) = result.insert(from, to.clone())
                && previous != to
            {
                return Err(invalid("Conflicting asset path aliases"));
            }
        }
        Ok(result)
    }

    pub(crate) fn resolve(&self, path: impl AsRef<Path>) -> io::Result<PathBuf> {
        let mut current = relative(path.as_ref())?;
        let mut visited = HashSet::new();
        for _ in 0..1024 {
            if !visited.insert(current.clone()) || current.as_os_str().len() > 8192 {
                return Err(invalid("Cyclic or expanding asset path aliases"));
            }
            let mapping = self
                .moves
                .iter()
                .filter(|(from, _)| current.starts_with(from))
                .max_by_key(|(from, _)| from.components().count());
            let Some((from, to)) = mapping else {
                return Ok(match &self.index {
                    Some(index) => PathBuf::from(index.resolve(&path_string(&current), None)),
                    None => current,
                });
            };
            let tail = current
                .strip_prefix(from)
                .map_err(|error| invalid(&error.to_string()))?;
            current = if tail.as_os_str().is_empty() {
                to.clone()
            } else {
                to.join(tail)
            };
        }
        Err(invalid("Original asset alias chain is too long"))
    }

    fn original(&self, path: impl AsRef<Path>) -> io::Result<PathBuf> {
        let physical = self.resolve(path)?;
        if let Some((from, to)) = self
            .origins
            .iter()
            .filter(|(from, _)| physical.starts_with(from))
            .max_by_key(|(from, _)| from.components().count())
        {
            let tail = physical
                .strip_prefix(from)
                .map_err(|error| invalid(&error.to_string()))?;
            return Ok(if tail.as_os_str().is_empty() {
                to.clone()
            } else {
                to.join(tail)
            });
        }
        // Move-only files predate explicit origins. Reverse the move prefixes
        // using the same deterministic tie break as the original game.
        let mut current = physical;
        let mut visited = HashSet::new();
        for _ in 0..1024 {
            if !visited.insert(current.clone()) || current.as_os_str().len() > 8192 {
                return Err(invalid("Cyclic original asset names"));
            }
            let mapping = self
                .moves
                .iter()
                .filter(|(_, to)| current.starts_with(to))
                .max_by(|(from_a, to_a), (from_b, to_b)| {
                    to_a.components()
                        .count()
                        .cmp(&to_b.components().count())
                        .then_with(|| from_b.cmp(from_a))
                });
            let Some((from, to)) = mapping else {
                return Ok(current);
            };
            let tail = current
                .strip_prefix(to)
                .map_err(|error| invalid(&error.to_string()))?;
            current = if tail.as_os_str().is_empty() {
                from.clone()
            } else {
                from.join(tail)
            };
        }
        Err(invalid("Original asset alias chain is too long"))
    }
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Resolve a logical asset path to its current physical path under `root`.
pub fn resolve_asset_path(root: impl AsRef<Path>, path: &str) -> io::Result<String> {
    let root = root.as_ref();
    let redirects = Redirects::read(root)?;
    Ok(path_string(&redirects.resolve(path)?))
}

pub fn file(root: &Path, logical: &str) -> io::Result<PathBuf> {
    Ok(root.join(Redirects::read(root)?.resolve(logical)?))
}

/// Original (logical) name for a physical asset path.
pub fn original_asset_path(root: impl AsRef<Path>, path: &str) -> io::Result<String> {
    let root = root.as_ref();
    let redirects = Redirects::read(root)?;
    Ok(path_string(&redirects.original(path)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_redirects_case_dialogues() {
        let root = crate::test_assets_root();
        let logical = "dialogue/cases/ayano_complaint.dialog";
        let resolved = resolve_asset_path(&root, logical).unwrap();
        assert_ne!(resolved, logical);
        assert!(root.join(&resolved).is_file(), "{resolved}");
        let original = original_asset_path(&root, &resolved).unwrap();
        assert_eq!(original, logical);
    }

    #[test]
    fn direct_paths_are_unchanged() {
        let root = crate::test_assets_root();
        assert_eq!(
            resolve_asset_path(&root, "dialogue/intro.dialog").unwrap(),
            "dialogue/intro.dialog"
        );
    }
}
