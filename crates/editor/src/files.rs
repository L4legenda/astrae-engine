use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::{
    authoring::{Document, SceneFormat, native},
    files as project_files,
};
use bevy_scene_format::Revision;

pub mod animation;
pub mod images;
pub mod material;
pub mod model;
pub mod operations;
pub mod pair;
pub mod paths;
pub mod transfer;
pub mod trash;

#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
    pub bytes: u64,
}

impl Entry {
    pub fn order(&self, other: &Self) -> std::cmp::Ordering {
        other
            .directory
            .cmp(&self.directory)
            .then_with(|| self.path.cmp(&other.path))
    }
}

pub fn scan(root: &Path) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    project_files::visit_project_entries(root, usize::MAX, |path, entry, kind| {
        if kind.is_file() && astrae_assets::images::is_companion(root, path) {
            return Ok(());
        }
        entries.push(Entry {
            path: path.to_owned(),
            directory: kind.is_dir(),
            bytes: if kind.is_file() {
                entry.metadata().map_or(0, |metadata| metadata.len())
            } else {
                0
            },
        });
        Ok(())
    })?;
    entries.sort_by(Entry::order);
    Ok(entries)
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    bevy_scene_format::atomic_replace(path, bytes)?;
    Ok(())
}

pub fn atomic_create(path: &Path, bytes: &[u8]) -> Result<()> {
    bevy_scene_format::atomic_create(path, bytes).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("файл уже существует")
        } else {
            error.into()
        }
    })?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveMode {
    New,
    Copy,
    Replace,
}

pub fn save_scene(
    root: &Path,
    path: &Path,
    document: &Document,
    saved_source: Option<&native::Source>,
    mode: SaveMode,
    expected: Revision,
) -> Result<(Option<native::Source>, Revision)> {
    ensure!(
        mode == SaveMode::Replace || !path.exists(),
        "файл уже существует"
    );
    let mut snapshot = document.clone();
    if snapshot.native.is_none() {
        snapshot.native = saved_source.cloned();
    }
    snapshot.bind_assets_for_save(root)?;
    let (bytes, source) = if native::is_source(path) {
        let (bytes, source) = native::save(&snapshot, mode == SaveMode::Copy)?;
        source.validate_instances(root)?;
        (bytes, Some(source))
    } else {
        (snapshot.bytes()?, None)
    };
    let revision = if mode == SaveMode::Replace {
        bevy_scene_format::atomic_write(path, &bytes, expected)?
    } else {
        atomic_create(path, &bytes)?;
        Revision::of(&bytes)
    };
    Ok((source, revision))
}

pub fn mapped(path: &Path, old: &Path, new: &Path) -> PathBuf {
    match path.strip_prefix(old) {
        Ok(suffix) if suffix.as_os_str().is_empty() => new.to_owned(),
        Ok(suffix) => new.join(suffix),
        Err(_) => path.to_owned(),
    }
}

pub fn remap(doc: &mut Document, old: &Path, new: &Path) -> bool {
    let mut changed = doc
        .native
        .as_mut()
        .is_some_and(|source| source.remap(|path| mapped(path, old, new)));
    for slots in doc.nodes.iter_mut().filter_map(|n| n.material.as_mut()) {
        slots.edit_references(|path, _| {
            if Path::new(path).starts_with(old) {
                *path = mapped(Path::new(path), old, new)
                    .to_string_lossy()
                    .replace('\\', "/");
                changed = true;
            }
        });
    }
    for path in doc
        .environment
        .map
        .iter_mut()
        .chain(doc.nodes.iter_mut().filter_map(|node| node.mesh.as_mut()))
    {
        if path.starts_with(old) {
            *path = mapped(path, old, new);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
pub fn move_entry(root: &Path, old: &Path, new: &Path) -> Result<()> {
    move_entry_using(root, old, new, atomic_write)
}

struct PendingWrite {
    path: PathBuf,
    previous: Vec<u8>,
    bytes: Vec<u8>,
}

pub fn same_extension(a: &Path, b: &Path) -> bool {
    let ext = |p: &Path| {
        p.extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
    };
    let (a, b) = (ext(a), ext(b));
    a == b || (matches!(a.as_str(), "jpeg" | "jpg") && matches!(b.as_str(), "jpeg" | "jpg"))
}

fn validate_move(source: &Path, target: &Path, old: &Path, new: &Path) -> Result<()> {
    ensure!(!target.exists(), "назначение уже существует");
    ensure!(
        !target.starts_with(source),
        "нельзя переместить папку внутрь себя"
    );
    if source.is_file() {
        if project_files::is_image(old) || project_files::is_image(new) {
            ensure!(
                !images::occupied(target),
                "В папке назначения уже есть изображение или файл слоёв"
            );
            ensure!(
                astrae_assets::images::canonical_card(source) == source,
                "Переместите изображение вместе со слоями"
            );
            ensure!(
                old.extension()
                    .zip(new.extension())
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)),
                "Сохраните расширение изображения"
            );
        }
        ensure!(
            !pair::sidecar(old) && !pair::sidecar(new),
            "Переносите файл правок вместе с моделью"
        );
        ensure!(
            same_extension(old, new),
            "При переименовании сохраните расширение файла"
        );
        if project_files::is_glb(new) {
            ensure!(
                pair::free(&target.with_extension("editdata"))?,
                "Имя файла правок уже занято"
            );
        }
        ensure!(
            project_files::is_character(old) == project_files::is_character(new)
                && project_files::is_dialogue(old) == project_files::is_dialogue(new)
                && project_files::is_dataset(old) == project_files::is_dataset(new),
            "Сохраните расширение документа"
        );
        ensure!(
            !project_files::is_native_scene(old)
                || (project_files::is_native_scene(new)
                    && native::is_source(old) == native::is_source(new)
                    && native::is_packed(old) == native::is_packed(new)),
            "сохраните исходное расширение сцены"
        );
        ensure!(
            !project_files::is_model(old)
                || project_files::ModelFormat::of_path(old)
                    == project_files::ModelFormat::of_path(new),
            "сохраните исходное расширение модели"
        );
    }
    Ok(())
}

fn is_texture(path: &Path) -> bool {
    project_files::is_image(path)
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "tif" | "tiff" | "exr" | "hdr" | "dds" | "ktx" | "ktx2"
                )
            })
}

// A relative URI in a binary model cannot follow editor path redirects. Moving
// an entire subtree preserves relative paths, as does renaming a model in place.
fn check_texture_move(root: &Path, files: &[Entry], old: &Path, new: &Path) -> Result<()> {
    let textures_moved = files
        .iter()
        .any(|e| !e.directory && e.path.starts_with(old) && is_texture(&e.path));
    let canonical = root.canonicalize()?;
    for entry in files
        .iter()
        .filter(|e| !e.directory && project_files::is_model(&e.path))
    {
        let model = &entry.path;
        let changed_parent =
            model.starts_with(old) && mapped(model, old, new).parent() != model.parent();
        if !textures_moved && !changed_parent {
            continue;
        }
        let textures = astrae_assets::model::external_texture_paths(&root.join(model))
            .with_context(|| format!("Не удалось проверить текстуры {}", model.display()))?;
        for texture in textures {
            let relative = texture.strip_prefix(&canonical).unwrap_or(&texture);
            ensure!(
                changed_parent == relative.starts_with(old),
                "Переместите модель «{}» вместе с текстурой «{}» в общей папке",
                model.display(),
                relative.display()
            );
        }
    }
    Ok(())
}

fn reference_writes(root: &Path, old: &Path, new: &Path) -> Result<Vec<PendingWrite>> {
    let entries = scan(root)?;
    check_texture_move(root, &entries, old, new)?;
    let mut writes = Vec::new();
    for entry in entries.into_iter().filter(|entry| !entry.directory) {
        let path = root.join(&entry.path);
        let previous;
        let change = if project_files::is_material(&entry.path) {
            previous = bevy_scene_format::read_limited(&path, material::LIMIT)?;
            material::rewrite(&previous, old, new)
        } else if project_files::is_data_document(&entry.path) {
            previous = bevy_scene_format::read_limited(&path, 8 * 1024 * 1024)?;
            rewrite_narrative(&previous, &entry.path, old, new)
        } else if native::is_source(&entry.path) {
            previous = bevy_scene_format::read_limited(&path, bevy_scene_format::MAX_SOURCE_BYTES)?;
            rewrite_native_source(&previous, old, new)
        } else if SceneFormat::of_path(&entry.path) == SceneFormat::Legacy {
            previous = fs::read(&path)?;
            rewrite_document(&previous, old, new)
        } else {
            continue;
        }
        .with_context(|| format!("Обновление ссылок в {}", path.display()))?;
        if let Some(bytes) = change {
            writes.push(PendingWrite {
                path: root.join(mapped(&entry.path, old, new)),
                previous,
                bytes,
            });
        }
    }
    Ok(writes)
}

// Update only typed references, so game-specific extensions and legacy links survive moves.
fn rewrite_narrative(bytes: &[u8], path: &Path, old: &Path, new: &Path) -> Result<Option<Vec<u8>>> {
    use crate::documents::Content;
    let mut doc = if project_files::is_dialogue(path) {
        Content::Dialogue(serde_json::from_slice(bytes)?)
    } else if project_files::is_dataset(path) {
        Content::Dataset(serde_json::from_slice(bytes)?)
    } else {
        Content::Character(serde_json::from_slice(bytes)?)
    };
    if !doc.remap(old, new) {
        return Ok(None);
    }
    Ok(Some(match doc {
        Content::Dialogue(d) => serde_json::to_vec_pretty(&d)?,
        Content::Character(c) => serde_json::to_vec_pretty(&c)?,
        Content::Dataset(data) => serde_json::to_vec_pretty(&data)?,
    }))
}
fn rewrite_native_source(bytes: &[u8], old: &Path, new: &Path) -> Result<Option<Vec<u8>>> {
    match bevy_scene_format::Scene::from_slice(bytes) {
        Ok(mut scene) => native::remap_source(&mut scene, |path| mapped(path, old, new))
            .then(|| scene.to_source())
            .transpose()
            .map_err(Into::into),
        Err(error) => {
            let mut scene = native::legacy_json_from_slice(bytes)
                .ok()
                .flatten()
                .ok_or(error)?;
            let mut changed = false;
            for model in scene["models"]
                .as_array_mut()
                .context("legacy Bevy models")?
            {
                if let Some(asset) = model["asset"].as_str() {
                    let mapped = mapped(Path::new(asset), old, new);
                    if mapped != Path::new(asset) {
                        model["asset"] = mapped.to_string_lossy().replace('\\', "/").into();
                        changed = true;
                    }
                }
            }
            changed
                .then(|| serde_json::to_vec_pretty(&scene))
                .transpose()
                .map_err(Into::into)
        }
    }
}

fn rewrite_document(bytes: &[u8], old: &Path, new: &Path) -> Result<Option<Vec<u8>>> {
    let mut doc = Document::from_slice(bytes)?;
    let previous = doc.clone();
    remap(&mut doc, old, new);
    (doc != previous).then(|| doc.bytes()).transpose()
}

#[cfg(test)]
pub(crate) fn move_entry_using(
    root: &Path,
    old: &Path,
    new: &Path,
    write: impl Fn(&Path, &[u8]) -> Result<()>,
) -> Result<()> {
    let lock = transfer::Lock::acquire(root)?;
    lock.execute_using(old, new, None, |path, bytes, _| write(path, bytes))?;
    lock.finish()
}

fn legacy_references(data: &[u8], scene: &Path, old: &Path, new: &Path) -> Result<Option<Vec<u8>>> {
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(data) else {
        return Ok(None);
    };
    if value["version"] != 1 || value.get("camera").is_none() || value.get("light").is_none() {
        return Ok(None);
    }
    let Some(objects) = value
        .get_mut("objects")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return Ok(None);
    };
    let scene_after = mapped(scene, old, new);
    let mut changed = false;
    for object in objects {
        for field in ["mesh", "material"] {
            let Some(asset) = object.get(field).and_then(serde_json::Value::as_str) else {
                continue;
            };
            let parent = scene.parent().unwrap_or(Path::new(""));
            let mut project_path = parent.to_owned();
            for component in Path::new(asset).components() {
                match component {
                    std::path::Component::Normal(name) => project_path.push(name),
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir if project_path.pop() => {}
                    _ => anyhow::bail!("нельзя проверить ссылку {asset} в {}", scene.display()),
                }
            }
            let after = mapped(&project_path, old, new);
            if after == project_path && scene_after == scene {
                continue;
            }
            let from = scene_after.parent().unwrap_or(Path::new(""));
            let prefix = from
                .components()
                .zip(after.components())
                .take_while(|(a, b)| a == b)
                .count();
            let relative: PathBuf = from
                .components()
                .skip(prefix)
                .map(|_| std::ffi::OsStr::new(".."))
                .chain(after.components().skip(prefix).map(|part| part.as_os_str()))
                .collect();
            object[field] = serde_json::to_value(relative)?;
            changed = true;
        }
    }
    changed
        .then(|| serde_json::to_vec_pretty(&value))
        .transpose()
        .map_err(Into::into)
}
