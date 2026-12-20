use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::{authoring::resolve_asset_ref, files as asset_files, registry::Index};
use bevy_scene_format::Revision;
use serde::{Deserialize, Serialize};

use crate::files::{self, Entry};

pub mod settings;
use settings::Settings;

pub use astrae_assets::project::MANIFEST as FILE_NAME;
const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    version: u32,
    pub title: String,
    pub asset_root: PathBuf,
    /// Optional game logic that the engine player runs for this project
    /// by a validated executable id. F5 and `astrae --scene`
    /// launch that game instead of the generic static scene viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
    #[serde(default, skip_serializing_if = "Settings::is_default")]
    pub settings: Settings,
    #[serde(default)]
    scenes: Vec<Scene>,
    #[serde(default)]
    pub catalog: Vec<CatalogItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Scene {
    file: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uid: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogItem {
    pub asset: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
}

impl Manifest {
    pub fn new(title: String) -> Self {
        Self {
            version: VERSION,
            title,
            asset_root: "assets".into(),
            game: None,
            settings: Settings::default(),
            scenes: Vec::new(),
            catalog: Vec::new(),
        }
    }

    pub fn read(path: &Path) -> Result<Self> {
        Self::read_current(path).map(|(manifest, _)| manifest)
    }

    pub(crate) fn read_current(path: &Path) -> Result<(Self, Revision)> {
        let bytes = fs::read(path).with_context(|| format!("Чтение {}", path.display()))?;
        let mut manifest: Self =
            serde_json::from_slice(&bytes).with_context(|| format!("Разбор {}", path.display()))?;
        manifest
            .validate()
            .with_context(|| path.display().to_string())?;
        // Old manifests may list an import. Only saved scenes can be startup targets.
        manifest
            .scenes
            .retain(|scene| asset_files::is_native_scene(&scene.file));
        Ok((manifest, Revision::of(&bytes)))
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == VERSION,
            "Неподдерживаемая версия проекта {}",
            self.version
        );
        ensure!(!self.title.trim().is_empty(), "Название проекта пустое");
        self.settings.validate()?;
        ensure!(
            portable_path(&self.asset_root),
            "Папка ресурсов должна задаваться путём внутри проекта"
        );
        if let Some(game) = &self.game {
            ensure!(
                astrae_assets::project::valid_game_id(game),
                "Некорректный идентификатор игры {game}"
            );
        }
        let mut scenes = HashSet::new();
        for scene in &self.scenes {
            ensure!(
                portable_path(&scene.file)
                    && asset_files::is_scene_path(&scene.file)
                    && scenes.insert(&scene.file),
                "Некорректный путь или повтор сцены {}",
                scene.file.display()
            );
        }
        let mut models = HashSet::new();
        for item in &self.catalog {
            ensure!(
                portable_path(&item.asset)
                    && asset_files::is_model(&item.asset)
                    && !item.label.trim().is_empty()
                    && models.insert(&item.asset),
                "Некорректная запись каталога {}",
                item.asset.display()
            );
        }
        Ok(())
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn register_scene(&mut self, file: PathBuf) {
        if !self.scenes.iter().any(|scene| scene.file == file) {
            self.scenes.push(Scene { file, uid: None });
        }
    }

    pub fn scene_paths(&self) -> impl Iterator<Item = &Path> {
        self.scenes.iter().map(|scene| scene.file.as_path())
    }

    /// Keep the existing UUID and the relative order of all other scenes.
    pub fn set_startup_scene(&mut self, file: &Path) -> Result<()> {
        let index = self
            .scenes
            .iter()
            .position(|s| s.file == file)
            .context("Выберите сцену из списка проекта")?;
        self.scenes[..=index].rotate_right(1);
        Ok(())
    }

    pub fn startup_scene(&self, asset_root: &Path) -> Option<PathBuf> {
        self.scenes.iter().find_map(|scene| {
            let path = resolve_asset_ref(asset_root, &scene.file, scene.uid.as_deref()).ok()?;
            if !path.is_file() {
                return None;
            }
            Some(path.strip_prefix(asset_root).ok()?.to_owned())
        })
    }

    pub fn collect_scenes(&mut self, entries: &[Entry]) {
        let mut paths: Vec<_> = entries
            .iter()
            .filter(|entry| !entry.directory && asset_files::is_native_scene(&entry.path))
            .filter_map(|entry| asset_files::portable_asset_path(&entry.path).map(PathBuf::from))
            .collect();
        paths.sort_by(|a, b| {
            (b == Path::new("main.scene"))
                .cmp(&(a == Path::new("main.scene")))
                .then_with(|| a.cmp(b))
        });
        // Keep the order already authored in the manifest and drop absent files.
        let present: HashSet<_> = paths.iter().collect();
        self.scenes.retain(|scene| present.contains(&scene.file));
        let existing: HashSet<_> = self.scenes.iter().map(|scene| scene.file.clone()).collect();
        self.scenes.extend(
            paths
                .into_iter()
                .filter(|file| !existing.contains(file))
                .map(|file| Scene { file, uid: None }),
        );
    }

    pub fn sync(
        path: &Path,
        asset_root: &Path,
        entries: &[Entry],
        moved: Option<(&Path, &Path)>,
        index: Option<&Index>,
    ) -> Result<Self> {
        let (mut manifest, revision) = Self::read_current(path)?;
        let directory = path.parent().context("У проекта нет родительской папки")?;
        ensure!(
            directory.join(&manifest.asset_root).canonicalize()? == asset_root,
            "Папка ресурсов в файле проекта изменилась. Откройте проект заново"
        );
        let previous = manifest.clone();
        let update = |path: &mut PathBuf, uid: &mut Option<String>| {
            if let Some((old, new)) = moved
                && let Some(mapped) =
                    asset_files::portable_asset_path(&files::mapped(path, old, new))
            {
                *path = mapped.into();
            }
            if let Some(index) = index {
                bind(index, path, uid);
            }
        };
        let mut scene_paths = HashSet::new();
        manifest.scenes.retain_mut(|scene| {
            update(&mut scene.file, &mut scene.uid);
            asset_files::is_native_scene(&scene.file) && scene_paths.insert(scene.file.clone())
        });
        let mut catalog_paths = HashSet::new();
        manifest.catalog.retain_mut(|item| {
            update(&mut item.asset, &mut item.uid);
            asset_files::is_model(&item.asset) && catalog_paths.insert(item.asset.clone())
        });
        manifest.collect_scenes(entries);
        if let Some(index) = index {
            for scene in &mut manifest.scenes {
                bind(index, &mut scene.file, &mut scene.uid);
            }
        }
        if manifest != previous {
            bevy_scene_format::atomic_write(path, &manifest.bytes()?, revision)
                .with_context(|| format!("Обновление {}", path.display()))?;
        }
        Ok(manifest)
    }

    pub fn available_catalog(&self, index: Option<&Index>, entries: &[Entry]) -> Vec<CatalogItem> {
        let files: HashSet<_> = entries
            .iter()
            .filter(|entry| !entry.directory)
            .map(|entry| entry.path.as_path())
            .collect();
        self.catalog
            .iter()
            .filter_map(|item| {
                let mut item = item.clone();
                if let Some(index) = index {
                    item.asset = index
                        .resolve(item.asset.to_str()?, item.uid.as_deref())
                        .into();
                }
                files.contains(item.asset.as_path()).then_some(item)
            })
            .collect()
    }
}

fn portable_path(path: &Path) -> bool {
    path.to_str()
        .is_some_and(asset_files::is_portable_asset_path)
}

fn bind(index: &Index, path: &mut PathBuf, uid: &mut Option<String>) {
    if let Some(mut portable) = asset_files::portable_asset_path(path) {
        index.save_ref(&mut portable, uid);
        *path = portable.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_field_is_optional_and_validated() {
        let mut manifest = Manifest::new("Sample".into());
        let bytes = manifest.bytes().unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("\"game\""));
        manifest.game = Some("sample".into());
        let bytes = manifest.bytes().unwrap();
        let parsed: Manifest = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed.game.as_deref(), Some("sample"));
        for invalid in ["", "../escape", "sample/game", "sample game"] {
            manifest.game = Some(invalid.into());
            assert!(manifest.bytes().is_err(), "{invalid:?} must be rejected");
        }
    }
}
