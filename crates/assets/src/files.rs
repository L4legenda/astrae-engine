//! Shared project-file classification and filtering.
//!
//! The editor browser, asset registry, MCP file listing and scene loaders all
//! traverse the same project tree; keeping the rules here prevents the views
//! from disagreeing about hidden folders, scene files and models.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

use crate::authoring::{SceneFormat, relative_asset, resolve_asset};

/// Paths that never belong to the browsable/indexed project tree.
pub fn is_ignored(path: &Path) -> bool {
    path.components().any(|part| {
        let name = part.as_os_str().to_string_lossy();
        name.starts_with('.')
            || matches!(
                name.as_ref(),
                "target" | "build" | "node_modules" | "dist" | "__pycache__"
            )
    })
}

/// Whether a relative path belongs to the indexed asset space.
pub fn relevant(relative: &Path) -> bool {
    !is_ignored(relative) && !relative.as_os_str().is_empty()
}

/// Validate paths written to portable JSON manifests.
pub fn is_portable_asset_path(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Convert a filesystem path to the same relative spelling on every platform.
pub fn portable_asset_path(path: &Path) -> Option<String> {
    let parts = path
        .iter()
        .map(|part| part.to_str().filter(|name| !name.contains('\\')));
    let portable = parts.collect::<Option<Vec<_>>>()?.join("/");
    is_portable_asset_path(&portable).then_some(portable)
}

/// Visit visible files and directories, skipping symlinks. A depth of one
/// visits the immediate children of the root.
pub fn visit_project_entries(
    root: &Path,
    depth: usize,
    mut visit: impl FnMut(&Path, &fs::DirEntry, fs::FileType) -> Result<()>,
) -> Result<()> {
    if depth == 0 {
        return Ok(());
    }
    let canonical_root = root
        .canonicalize()
        .with_context(|| format!("resolving {}", root.display()))?;
    let mut visited = HashSet::new();
    let mut pending = vec![(PathBuf::new(), depth)];
    while let Some((folder, depth)) = pending.pop() {
        let directory = root.join(&folder);
        let canonical = directory
            .canonicalize()
            .with_context(|| format!("resolving {}", directory.display()))?;
        if !canonical.starts_with(&canonical_root) || !visited.insert(canonical) {
            continue;
        }
        for entry in
            fs::read_dir(&directory).with_context(|| format!("reading {}", directory.display()))?
        {
            let entry = entry.with_context(|| format!("reading {}", directory.display()))?;
            let name = entry.file_name();
            if is_ignored(Path::new(&name)) {
                continue;
            }
            let path = folder.join(name);
            let kind = entry
                .file_type()
                .with_context(|| format!("inspecting {}", entry.path().display()))?;
            if kind.is_dir() || kind.is_file() {
                visit(&path, &entry, kind)?;
                if kind.is_dir() && depth > 1 {
                    pending.push((path, depth - 1));
                }
            }
        }
    }
    Ok(())
}

/// Native `.scene`, packed `.sceneb` and legacy `.astrae.scene` documents.
pub fn is_native_scene(path: &Path) -> bool {
    SceneFormat::of_path(path) != SceneFormat::Flat
}

/// The flat `scene.json` form kept for older projects.
pub fn is_scene_json(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "scene.json")
}

/// Any file the editor browser opens as a scene.
pub fn is_scene_path(path: &Path) -> bool {
    is_native_scene(path) || is_scene_json(path)
}

/// Any file tooling may try to open as a scene or room.
pub fn is_scene_or_json(path: &Path) -> bool {
    is_native_scene(path) || is_json(path)
}

pub fn is_json(path: &Path) -> bool {
    has_extension(path, "json")
}

pub fn is_material(path: &Path) -> bool {
    has_extension(path, "material3d")
}

pub fn is_glb(path: &Path) -> bool {
    has_extension(path, "glb")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelFormat {
    Glb,
    Fbx,
}

impl ModelFormat {
    pub fn of_path(path: &Path) -> Option<Self> {
        if is_glb(path) {
            Some(Self::Glb)
        } else if has_extension(path, "fbx") {
            Some(Self::Fbx)
        } else {
            None
        }
    }
}

pub fn is_model(path: &Path) -> bool {
    ModelFormat::of_path(path).is_some()
}

pub fn is_dialogue(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dialog"))
}
pub fn is_character(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dcharacter"))
}
pub fn is_dataset(path: &Path) -> bool {
    has_extension(path, "dataset")
}
pub fn is_narrative(path: &Path) -> bool {
    is_dialogue(path) || is_character(path)
}

/// File types sharing the editor's document tabs and asset reference journal.
pub fn is_data_document(path: &Path) -> bool {
    is_narrative(path) || is_dataset(path)
}

/// Portable editor-only image planes. Separate from the disposable editor cache.
pub const IMAGE_REFERENCES: &str = ".astrae-references";

pub fn is_image_reference(path: &Path) -> bool {
    (path.starts_with(IMAGE_REFERENCES) || path.starts_with(".bevy-editor/image-references"))
        && is_glb(path)
}

/// Image formats the editor can preview.
pub fn is_image(path: &Path) -> bool {
    [
        "png", "jpeg", "jpg", "webp", "gif", "tga", "bmp", "ico", "svg", "pastrae",
    ]
    .into_iter()
    .any(|ext| has_extension(path, ext))
}

fn has_extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
}

/// Resolve a path inside `root` for creating or replacing a project file.
pub fn destination(root: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(relative_asset(path), "укажите путь внутри assets");
    let parent = path.parent().unwrap_or(Path::new(""));
    let parent = if parent.as_os_str().is_empty() {
        root.canonicalize()?
    } else {
        resolve_asset(root, parent)?
    };
    let name = path.file_name().context("отсутствует имя")?;
    let destination = parent.join(name);
    if destination.exists() {
        resolve_asset(root, path)?;
    }
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_walk_uses_relative_paths_filters_hidden_files_and_limits_depth() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("levels")).unwrap();
        fs::create_dir(root.join(".astrae-engine")).unwrap();
        fs::write(root.join("levels/main.scene"), []).unwrap();
        fs::write(root.join(".astrae-engine/asset-stamps.astraedata"), []).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("levels"), root.join("linked-levels")).unwrap();

        let list = |depth| {
            let mut paths = Vec::new();
            visit_project_entries(root, depth, |relative, _, _| {
                paths.push(portable_asset_path(relative).unwrap());
                Ok(())
            })
            .unwrap();
            paths.sort();
            paths
        };
        assert!(list(0).is_empty());
        assert_eq!(list(1), ["levels"]);
        assert_eq!(list(usize::MAX), ["levels", "levels/main.scene"]);
    }
}
