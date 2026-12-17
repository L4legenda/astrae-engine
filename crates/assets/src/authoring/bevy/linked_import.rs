use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use bevy_scene_format::Scene;

use crate::{
    authoring::{Document, native, path_string, resolve_asset, resolve_asset_ref},
    files::is_model,
    lighting::Environment,
    model::external_texture_paths,
};

pub(super) fn copy(
    mut scene: Scene,
    file: &Path,
    source: &Path,
    target: &Path,
) -> Result<(Document, Vec<String>)> {
    let source = source.canonicalize()?;
    let target = target.canonicalize()?;
    let relative = PathBuf::from("imported").join(format!("scene-{}", Scene::new(&scene.name).id));
    fs::create_dir_all(target.join("imported"))?;
    let package =
        resolve_asset(&target, Path::new("imported"))?.join(relative.file_name().unwrap());
    fs::create_dir(&package)?;
    let mut job = Import {
        source,
        package,
        relative,
        copied: HashSet::new(),
        scenes: HashMap::new(),
        warnings: Vec::new(),
        keep: false,
    };
    job.scenes.insert(file.to_owned(), job.relative_path(file)?);
    job.rewrite(&mut scene, 0)?;
    let document = native::project_imported(scene, &target)?;
    job.keep = true;
    Ok((document, std::mem::take(&mut job.warnings)))
}

struct Import {
    source: PathBuf,
    package: PathBuf,
    relative: PathBuf,
    copied: HashSet<PathBuf>,
    scenes: HashMap<PathBuf, PathBuf>,
    warnings: Vec<String>,
    keep: bool,
}

impl Import {
    fn within_source<'a>(&self, file: &'a Path) -> Result<&'a Path> {
        file.strip_prefix(&self.source)
            .with_context(|| format!("Ресурс вне исходного проекта: {}", file.display()))
    }

    fn relative_path(&self, file: &Path) -> Result<PathBuf> {
        Ok(self.relative.join(self.within_source(file)?))
    }

    fn destination(&self, file: &Path) -> Result<PathBuf> {
        let destination = self.package.join(self.within_source(file)?);
        fs::create_dir_all(
            destination
                .parent()
                .context("У ресурса нет родительской папки")?,
        )?;
        Ok(destination)
    }

    fn copy_file(&mut self, file: &Path) -> Result<()> {
        if self.copied.insert(file.to_owned()) {
            fs::copy(file, self.destination(file)?)?;
        }
        Ok(())
    }

    fn import_asset(&mut self, file: &Path) -> Result<PathBuf> {
        if is_model(file) && !self.copied.contains(file) {
            for texture in external_texture_paths(file)? {
                if texture.starts_with(&self.source) {
                    self.copy_file(&texture)?;
                }
            }
        }
        self.copy_file(file)?;
        self.relative_path(file)
    }

    fn import_scene(&mut self, file: &Path, depth: usize) -> Result<PathBuf> {
        if let Some(path) = self.scenes.get(file) {
            return Ok(path.clone());
        }
        ensure!(
            native::is_source(file),
            "Вложенная сцена должна быть исходным файлом .scene"
        );
        let path = self.relative_path(file)?;
        self.scenes.insert(file.to_owned(), path.clone());
        let mut scene = native::read_source(file)?;
        self.rewrite(&mut scene, depth)?;
        fs::write(self.destination(file)?, scene.to_source()?)?;
        Ok(path)
    }

    fn rewrite(&mut self, scene: &mut Scene, depth: usize) -> Result<()> {
        ensure!(
            depth < bevy_scene_format::MAX_INSTANCE_DEPTH,
            "Превышена глубина вложенных сцен"
        );
        scene.id = Scene::new(&scene.name).id;
        for resource in scene.resources.values_mut() {
            let Some(path) = &mut resource.path else {
                continue;
            };
            let file = resolve_asset_ref(&self.source, Path::new(path), resource.uid.as_deref())
                .with_context(|| format!("Ресурс {path} в сцене «{}»", scene.name))?;
            let imported = if resource.kind == "scene" {
                self.import_scene(&file, depth + 1)?
            } else {
                self.import_asset(&file)?
            };
            *path = path_string(&imported);
            resource.uid = None;
        }
        let environment = if let Some(value) = scene.settings.get(native::ENVIRONMENT) {
            Some(serde_json::from_value::<Environment>(value.clone())?)
        } else {
            scene
                .settings
                .get("environment")
                .and_then(native::import_environment)
        };
        if let Some(mut environment) = environment {
            if let Some(path) = environment.map.take() {
                match resolve_asset_ref(&self.source, &path, environment.map_uid.as_deref()) {
                    Ok(file) => environment.map = Some(self.import_asset(&file)?),
                    Err(error) => self
                        .warnings
                        .push(format!("HDRI {}: {error:#}", path.display())),
                }
                environment.map_uid = None;
            }
            scene.settings.insert(
                native::ENVIRONMENT.into(),
                serde_json::to_value(environment)?,
            );
        }
        Ok(())
    }
}

impl Drop for Import {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.package);
        }
    }
}
