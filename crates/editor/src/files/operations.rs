use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::{
    authoring::{Document, LEGACY_SUFFIX, SceneFormat, native, resolve_asset},
    files as project_files,
    registry::{self, Index},
};
use bevy_scene_format::Scene;

use super::{pair, scan};

pub fn duplicate(root: &Path, relative: &Path) -> Result<PathBuf> {
    let original = resolve_asset(root, relative)?;
    ensure!(
        original.is_file() && !pair::sidecar(relative),
        "Выберите основной файл для дублирования"
    );
    if let Some((game, edit)) = pair::read(&original)? {
        return pair::publish(root, relative, &game, &edit, Some(1));
    }
    let directory = original.parent().context("Отсутствует папка файла")?;
    let paired = project_files::is_image(relative)
        && !astrae_assets::images::is_document(relative)
        && astrae_assets::images::companion(&original).try_exists()?;
    let temporary = if paired {
        None
    } else {
        Some(stage_copy(&original, relative, directory)?)
    };
    persist_copy(root, relative, temporary, 1)
}

pub(crate) fn import_file(root: &Path, folder: &Path, source: &Path) -> Result<PathBuf> {
    ensure!(
        source.symlink_metadata()?.is_file(),
        "Перетащите обычный файл"
    );
    let relative = folder.join(source.file_name().context("Отсутствует имя файла")?);
    ensure!(
        project_files::relevant(&relative)
            && project_files::portable_asset_path(&relative).is_some(),
        "Имя файла не поддерживается в проекте"
    );
    let target = project_files::destination(root, &relative)?;
    ensure!(
        !pair::sidecar(source),
        "Перетащите GLB вместе с файлом правок"
    );
    if target == source.canonicalize()? {
        return Ok(relative);
    }
    if let Some((game, edit)) = pair::read(source)? {
        return pair::publish(root, &relative, &game, &edit, Some(0));
    }
    let mut temporary =
        tempfile::NamedTempFile::new_in(target.parent().context("Нет папки назначения")?)?;
    io::copy(&mut File::open(source)?, &mut temporary)?;
    temporary.as_file().sync_all()?;
    persist_copy(root, &relative, Some(temporary), 0)
}

pub(super) fn persist_copy(
    root: &Path,
    relative: &Path,
    mut temporary: Option<tempfile::NamedTempFile>,
    first_number: usize,
) -> Result<PathBuf> {
    for number in first_number.. {
        let copy = copy_name(relative, number)?;
        let destination = project_files::destination(root, &copy)?;
        if project_files::is_glb(&copy) && !pair::free(&destination.with_extension("editdata"))? {
            continue;
        }
        if project_files::is_image(relative) && super::images::occupied(&destination) {
            continue;
        }
        let Some(file) = temporary.take() else {
            super::images::copy(root, &resolve_asset(root, relative)?, &copy)?;
            return Ok(copy);
        };
        match file.persist_noclobber(destination) {
            Ok(_) => return Ok(copy),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                temporary = Some(error.file);
            }
            Err(error) => return Err(error.error.into()),
        }
    }
    unreachable!()
}

pub(super) fn copy_name(relative: &Path, number: usize) -> Result<PathBuf> {
    let name = relative
        .file_name()
        .context("Отсутствует имя файла")?
        .to_string_lossy();
    let split = if SceneFormat::of_path(relative) == SceneFormat::Legacy {
        name.len() - LEGACY_SUFFIX.len()
    } else {
        relative
            .file_stem()
            .context("Отсутствует имя файла")?
            .to_string_lossy()
            .len()
    };
    let (stem, extension) = name.split_at(split);
    let parent = relative.parent().unwrap_or(Path::new(""));
    let suffix = match number {
        0 => String::new(),
        1 => " — копия".into(),
        _ => format!(" — копия {number}"),
    };
    Ok(parent.join(format!("{stem}{suffix}{extension}")))
}

fn stage_copy(
    original: &Path,
    relative: &Path,
    directory: &Path,
) -> Result<tempfile::NamedTempFile> {
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    if native::is_source(relative) && native::legacy_json(original)?.is_none() {
        let mut scene = native::read_source(original)?;
        scene.name = format!("{} — копия", scene.name);
        scene.id = Scene::new(&scene.name).id;
        temporary.write_all(&scene.to_source()?)?;
    } else {
        io::copy(&mut File::open(original)?, &mut temporary)?;
    }
    temporary.as_file().sync_all()?;
    Ok(temporary)
}

pub fn document_references(document: &Document, index: &Index, root: &Path, target: &Path) -> bool {
    document.nodes.iter().any(|node| {
        node.material.as_ref().is_some_and(|slots| {
            slots
                .references()
                .any(|(path, uid)| same_asset(index, root, target, path, uid.map(str::to_owned)))
        }) || node.mesh.as_deref().is_some_and(|path| {
            same_asset(
                index,
                root,
                target,
                &path.to_string_lossy(),
                node.mesh_uid.clone(),
            )
        })
    }) || document.environment.map.as_deref().is_some_and(|path| {
        same_asset(
            index,
            root,
            target,
            &path.to_string_lossy(),
            document.environment.map_uid.clone(),
        )
    }) || document.native.as_ref().is_some_and(|source| {
        source.has_reference(|path, uid| {
            same_asset(index, root, target, path, uid.map(str::to_owned))
        })
    })
}

pub fn references(root: &Path, target: &Path) -> Result<Vec<PathBuf>> {
    let index = registry::index(root)?;
    let targets = [target.to_owned()];
    Ok(references_many(root, &index, &targets, || Ok(()))?
        .into_iter()
        .map(|(_, source)| source)
        .collect())
}

/// A folder move checks the whole set of destinations in one pass. In particular,
/// decode a native scene only once, regardless of the number of models it uses.
pub(crate) fn references_many(
    root: &Path,
    index: &Index,
    targets: &[PathBuf],
    mut check: impl FnMut() -> Result<()>,
) -> Result<Vec<(PathBuf, PathBuf)>> {
    if targets.is_empty() {
        return Ok(vec![]);
    }
    let mut textures = std::collections::HashMap::new();
    for target in targets.iter().filter(|path| super::is_texture(path)) {
        textures.insert(resolve_asset(root, target)?, target);
    }
    let mut result = Vec::new();
    for entry in scan(root)?.into_iter().filter(|e| !e.directory) {
        check()?;
        if targets.len() == 1 && entry.path == targets[0] {
            continue;
        }
        let absolute = root.join(&entry.path);
        let mut visit = || -> Result<()> {
            let mut collect = |refers: &mut dyn FnMut(&Path) -> Result<bool>| -> Result<()> {
                for target in targets {
                    if target != &entry.path && refers(target)? {
                        result.push((target.clone(), entry.path.clone()));
                    }
                }
                Ok(())
            };
            match SceneFormat::of_path(&entry.path) {
                SceneFormat::Source | SceneFormat::Packed => {
                    let refs = native::external_references(&absolute)?;
                    collect(&mut |target| {
                        Ok(refs
                            .iter()
                            .any(|(path, uid)| same_asset(index, root, target, path, uid.clone())))
                    })?;
                }
                SceneFormat::Legacy => {
                    let doc = Document::read(&absolute)?;
                    collect(&mut |target| Ok(document_references(&doc, index, root, target)))?;
                }
                SceneFormat::Flat if project_files::is_material(&entry.path) => {
                    let material = super::material::read(root, &entry.path)?;
                    collect(&mut |target| {
                        Ok(material.references().any(|(path, uid)| {
                            same_asset(index, root, target, path, uid.map(str::to_owned))
                        }))
                    })?;
                }
                SceneFormat::Flat if project_files::is_json(&entry.path) => {
                    let bytes = fs::read(&absolute)?;
                    collect(&mut |target| {
                        Ok(super::legacy_references(
                            &bytes,
                            &entry.path,
                            target,
                            &Path::new("asset-reference-probe").join(target),
                        )?
                        .is_some())
                    })?;
                }
                SceneFormat::Flat if project_files::is_data_document(&entry.path) => {
                    let mut doc = crate::documents::Content::read(root, &entry.path)
                        .map_err(anyhow::Error::msg)?;
                    collect(&mut |target| Ok(doc.remap(target, target)))?;
                }
                SceneFormat::Flat if project_files::is_model(&entry.path) => {
                    if !textures.is_empty() {
                        let mut seen = std::collections::HashSet::new();
                        for path in astrae_assets::model::external_texture_paths(&absolute)? {
                            check()?;
                            if let Some(&target) = textures.get(&path)
                                && seen.insert(target)
                            {
                                result.push((target.clone(), entry.path.clone()));
                            }
                        }
                    }
                }
                SceneFormat::Flat => {}
            }
            Ok(())
        };
        visit().with_context(|| format!("Проверка ссылок в {}", entry.path.display()))?;
    }
    Ok(result)
}

fn same_asset(
    index: &Index,
    root: &Path,
    target: &Path,
    path: &str,
    mut uid: Option<String>,
) -> bool {
    let mut path = path.replace('\\', "/");
    index.read_ref(&mut path, &mut uid);
    let path = Path::new(&path);
    path == target
        || (cfg!(windows)
            && path
                .to_string_lossy()
                .eq_ignore_ascii_case(&target.to_string_lossy()))
        || resolve_asset(root, path)
            .ok()
            .zip(resolve_asset(root, target).ok())
            .is_some_and(|(path, target)| path == target)
}
