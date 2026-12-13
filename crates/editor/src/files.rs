use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::authoring::{Document, LEGACY_SUFFIX, native, relative_asset, resolve_asset};

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
    pub bytes: u64,
}

pub fn scan(root: &Path) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut stack = vec![PathBuf::new()];
    let mut visited = HashSet::new();
    while let Some(folder) = stack.pop() {
        let directory = root.join(&folder).canonicalize()?;
        if !visited.insert(directory.clone()) {
            continue;
        }
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            if !ty.is_dir() && !ty.is_file() {
                continue;
            }
            let path = folder.join(entry.file_name());
            entries.push(Entry {
                path: path.clone(),
                directory: ty.is_dir(),
                bytes: if ty.is_file() {
                    entry.metadata().map_or(0, |meta| meta.len())
                } else {
                    0
                },
            });
            if ty.is_dir() && resolve_asset(root, &path).is_ok() {
                stack.push(path);
            }
        }
    }
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(entries)
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing parent directory")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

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

pub fn mapped(path: &Path, old: &Path, new: &Path) -> PathBuf {
    match path.strip_prefix(old) {
        Ok(suffix) if suffix.as_os_str().is_empty() => new.to_owned(),
        Ok(suffix) => new.join(suffix),
        Err(_) => path.to_owned(),
    }
}

pub fn remap(doc: &mut Document, old: &Path, new: &Path) {
    if let Some(source) = &mut doc.native {
        source.remap(|path| mapped(path, old, new));
    }
    for node in &mut doc.nodes {
        if let Some(mesh) = &mut node.mesh {
            *mesh = mapped(mesh, old, new);
        }
    }
}

pub fn move_entry(root: &Path, old: &Path, new: &Path) -> Result<()> {
    move_entry_using(root, old, new, atomic_write)
}

pub(crate) fn move_entry_using(
    root: &Path,
    old: &Path,
    new: &Path,
    write: impl Fn(&Path, &[u8]) -> Result<()>,
) -> Result<()> {
    let source = resolve_asset(root, old)?;
    let target = destination(root, new)?;
    ensure!(!target.exists(), "назначение уже существует");
    ensure!(
        !target.starts_with(&source),
        "нельзя переместить папку внутрь себя"
    );
    if source.is_file() {
        ensure!(
            !is_scene(old)
                || (is_scene(new)
                    && native::is_source(old) == native::is_source(new)
                    && native::is_packed(old) == native::is_packed(new)),
            "сохраните исходное расширение сцены"
        );
        ensure!(!is_glb(old) || is_glb(new), "сохраните расширение .glb");
    }
    let mut writes = Vec::new();
    for entry in scan(root)?.into_iter().filter(|entry| !entry.directory) {
        let path = root.join(&entry.path);
        let change = if native::is_source(&entry.path) {
            match native::read_source(&path) {
                Ok(mut scene) => {
                    let original = scene.resources.clone();
                    native::remap_source(&mut scene, |path| mapped(path, old, new));
                    (scene.resources != original)
                        .then(|| scene.to_source())
                        .transpose()?
                }
                Err(error) => {
                    let mut scene = native::legacy_json(&path).ok().flatten().ok_or(error)?;
                    let mut changed = false;
                    for model in scene["models"]
                        .as_array_mut()
                        .context("legacy Bevy models")?
                    {
                        if let Some(asset) = model["asset"].as_str() {
                            let path = mapped(Path::new(asset), old, new);
                            if path != Path::new(asset) {
                                model["asset"] = path.to_string_lossy().replace('\\', "/").into();
                                changed = true;
                            }
                        }
                    }
                    changed
                        .then(|| serde_json::to_vec_pretty(&scene))
                        .transpose()?
                }
            }
        } else if is_astrae_scene(&entry.path) {
            let mut doc = Document::read(&path)?;
            let previous = doc.clone();
            remap(&mut doc, old, new);
            (doc != previous).then(|| doc.bytes()).transpose()?
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            legacy_references(root, &entry.path, old, new)?
        } else {
            None
        };
        if let Some(bytes) = change {
            writes.push((
                root.join(mapped(&entry.path, old, new)),
                fs::read(&path)?,
                bytes,
            ));
        }
    }
    fs::rename(&source, &target).context("перемещение ресурса")?;
    for (index, (file, _, bytes)) in writes.iter().enumerate() {
        if let Err(error) = write(file, bytes) {
            let mut failures = Vec::new();
            for (file, previous, _) in writes[..index].iter().rev() {
                if let Err(restore) = atomic_write(file, previous) {
                    failures.push(restore.to_string());
                }
            }
            if let Err(restore) = fs::rename(&target, &source) {
                failures.push(restore.to_string());
            }
            ensure!(
                failures.is_empty(),
                "ошибка записи {error:#}. Ошибки отката: {}",
                failures.join(", ")
            );
            return Err(error).context("ссылки не записаны, перемещение отменено");
        }
    }
    Ok(())
}

fn legacy_references(root: &Path, scene: &Path, old: &Path, new: &Path) -> Result<Option<Vec<u8>>> {
    let data = fs::read(root.join(scene))?;
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&data) else {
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

pub fn is_scene(path: &Path) -> bool {
    is_astrae_scene(path) || native::is_source(path) || native::is_packed(path)
}

fn is_astrae_scene(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        name.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(LEGACY_SUFFIX)
    })
}

pub fn is_glb(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("glb"))
}
