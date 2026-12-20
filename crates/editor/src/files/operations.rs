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

use super::scan;

pub fn duplicate(root: &Path, relative: &Path) -> Result<PathBuf> {
    let original = resolve_asset(root, relative)?;
    ensure!(original.is_file(), "Выберите файл для дублирования");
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
    let directory = original.parent().context("Отсутствует папка файла")?;
    let image = project_files::is_image(relative);
    let paired = image
        && !astrae_assets::images::is_document(relative)
        && astrae_assets::images::companion(&original).try_exists()?;
    let mut temporary = if paired {
        None
    } else {
        Some(stage_copy(&original, relative, directory)?)
    };
    for number in 1.. {
        let suffix = if number == 1 {
            " — копия".into()
        } else {
            format!(" — копия {number}")
        };
        let copy = parent.join(format!("{stem}{suffix}{extension}"));
        let destination = project_files::destination(root, &copy)?;
        if image && super::images::occupied(&destination) {
            continue;
        }
        let Some(file) = temporary.take() else {
            super::images::copy(root, &original, &copy)?;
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
        node.mesh.as_deref().is_some_and(|path| {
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
    let absolute_target = resolve_asset(root, target)?;
    let texture = target
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png"
                    | "jpeg"
                    | "jpg"
                    | "webp"
                    | "gif"
                    | "bmp"
                    | "tga"
                    | "tif"
                    | "tiff"
                    | "ico"
                    | "exr"
                    | "hdr"
            )
        });
    let mut result = Vec::new();
    for entry in scan(root)? {
        if entry.directory || entry.path == target {
            continue;
        }
        let absolute = root.join(&entry.path);
        let references = match SceneFormat::of_path(&entry.path) {
            SceneFormat::Source | SceneFormat::Packed => native::external_references(&absolute)?
                .into_iter()
                .any(|(path, uid)| same_asset(&index, root, target, &path, uid)),
            SceneFormat::Legacy => {
                document_references(&Document::read(&absolute)?, &index, root, target)
            }
            SceneFormat::Flat if project_files::is_json(&entry.path) => super::legacy_references(
                &fs::read(&absolute)?,
                &entry.path,
                target,
                Path::new("asset-reference-probe").join(target).as_path(),
            )?
            .is_some(),
            SceneFormat::Flat if texture && project_files::is_model(&entry.path) => {
                astrae_assets::model::references_external_texture(&absolute, &absolute_target)?
            }
            SceneFormat::Flat if project_files::is_narrative(&entry.path) => {
                let mut content = astrae_dialogue::Content::read(root, &entry.path)
                    .map_err(anyhow::Error::msg)?;
                content.remap(target, target)
            }
            SceneFormat::Flat => false,
        };
        if references {
            result.push(entry.path);
        }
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
