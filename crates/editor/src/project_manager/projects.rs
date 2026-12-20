use std::{
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::authoring::native;
use serde::{Deserialize, Serialize};

use crate::{
    files,
    project_manifest::{CatalogItem, FILE_NAME, Manifest},
};

use super::starter;

const GUIDE_NAME: &str = "AGENTS.md";
const PROJECT_GUIDE: &[u8] = include_bytes!("../../templates/project-agents.md");

pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub asset_root: PathBuf,
    pub manifest_path: PathBuf,
    pub manifest: Manifest,
}

impl Project {
    pub fn available(path: &Path) -> bool {
        path.is_dir() && (path.join(FILE_NAME).exists() || path.join("assets").is_dir())
    }

    pub fn open(path: &Path) -> Result<Self> {
        let target = path
            .canonicalize()
            .with_context(|| format!("Открытие {}", path.display()))?;
        let root = if target.is_dir() {
            target
        } else {
            ensure!(
                target.file_name().is_some_and(|name| name == FILE_NAME),
                "Выберите папку проекта или {FILE_NAME}"
            );
            target
                .parent()
                .context("У файла проекта нет папки")?
                .to_owned()
        };
        let manifest_path = root.join(FILE_NAME);
        let manifest = match fs::symlink_metadata(&manifest_path) {
            Ok(metadata) => {
                ensure!(
                    metadata.is_file(),
                    "{} должен быть обычным файлом",
                    manifest_path.display()
                );
                Manifest::read(&manifest_path)?
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let asset_root = Self::resolve_assets(&root, Path::new("assets"))?;
                let title = root
                    .file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let mut manifest = Manifest::new(title);
                manifest.collect_scenes(&files::scan(&asset_root)?);
                match bevy_scene_format::atomic_write(
                    &manifest_path,
                    &manifest.bytes()?,
                    bevy_scene_format::Revision::Missing,
                ) {
                    Ok(_) => manifest,
                    Err(_) if manifest_path.is_file() => Manifest::read(&manifest_path)?,
                    Err(error) => {
                        return Err(error)
                            .with_context(|| format!("Создание {}", manifest_path.display()));
                    }
                }
            }
            Err(error) => {
                return Err(error).with_context(|| format!("Проверка {}", manifest_path.display()));
            }
        };
        let asset_root = Self::resolve_assets(&root, &manifest.asset_root)?;
        // Older projects can be read-only or already have their own instructions.
        let guide = root.join(GUIDE_NAME);
        if fs::symlink_metadata(&guide).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            let _ = files::atomic_create(&guide, PROJECT_GUIDE);
        }
        Ok(Self {
            root,
            name: manifest.title.clone(),
            asset_root,
            manifest_path,
            manifest,
        })
    }

    fn resolve_assets(root: &Path, relative: &Path) -> Result<PathBuf> {
        let path = root.join(relative);
        let assets = path
            .canonicalize()
            .with_context(|| format!("Открытие папки ресурсов {}", path.display()))?;
        ensure!(
            assets != root && assets.starts_with(root) && assets.is_dir(),
            "Папка ресурсов должна находиться внутри проекта"
        );
        Ok(assets)
    }

    pub(super) fn destination(parent: &Path, name: &str) -> Result<PathBuf> {
        let name = name.trim();
        let path = Path::new(name);
        ensure!(
            matches!(path.components().next(), Some(Component::Normal(_)))
                && path.file_name() == Some(path.as_os_str())
                && !name.contains(['\\', '/', ':', '<', '>', '"', '|', '?', '*'])
                && !name.ends_with('.')
                && !name.chars().any(char::is_control),
            "Укажите имя одной папки проекта"
        );
        Ok(parent.join(name))
    }

    pub(super) fn create(
        parent: &Path,
        name: &str,
        subfolder: bool,
        starter: bool,
    ) -> Result<Self> {
        let parent = parent.canonicalize().context("Открытие папки проекта")?;
        let mut root = Self::destination(&parent, name)?;
        if !subfolder {
            ensure!(
                parent.read_dir()?.next().is_none(),
                "Выберите пустую папку или включите создание подпапки"
            );
            root = parent;
        }
        let models = starter::models(starter);
        let document = starter::document(models);
        let (scene, _) = native::save(&document, false)?;
        let mut manifest = Manifest::new(name.trim().to_owned());
        manifest.register_scene(starter::STARTER.into());
        manifest
            .catalog
            .extend(models.iter().map(|model| CatalogItem {
                asset: model.file.into(),
                uid: None,
                label: model.label.into(),
                category: model.category.into(),
            }));
        let manifest_bytes = manifest.bytes()?;
        let manifest_path = root.join(FILE_NAME);
        if subfolder {
            fs::create_dir(&root)
                .with_context(|| format!("Создание новой папки {}", root.display()))?;
        }
        let assets = root.join("assets");
        if let Err(error) = fs::create_dir(&assets) {
            if subfolder {
                let _ = fs::remove_dir(&root);
            }
            return Err(error).context("Создание папки assets");
        }
        let mut created = Vec::new();
        for (file, bytes) in models
            .iter()
            .map(|model| (assets.join(model.file), model.bytes))
            .chain([
                (assets.join(starter::STARTER), scene.as_slice()),
                (root.join(GUIDE_NAME), PROJECT_GUIDE),
                (manifest_path.clone(), manifest_bytes.as_slice()),
            ])
        {
            if let Err(error) = files::atomic_create(&file, bytes) {
                for path in created {
                    let _ = fs::remove_file(path);
                }
                let _ = fs::remove_dir(&assets);
                if subfolder {
                    let _ = fs::remove_dir(&root);
                }
                return Err(error).with_context(|| format!("Создание {}", file.display()));
            }
            created.push(file);
        }
        Ok(Self {
            root,
            name: manifest.title.clone(),
            asset_root: assets,
            manifest_path,
            manifest,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RecentProject {
    pub path: PathBuf,
    pub name: String,
    pub opened: u64,
    pub favorite: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Recent,
    Name,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Recents {
    pub entries: Vec<RecentProject>,
    pub sort: Sort,
}

impl Recents {
    pub fn remember(&mut self, project: &Project) {
        let opened = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let opened = u64::try_from(opened.as_millis()).unwrap_or(u64::MAX);
        let favorite = self
            .entries
            .iter()
            .any(|entry| entry.path == project.root && entry.favorite);
        self.entries.retain(|entry| entry.path != project.root);
        self.entries.push(RecentProject {
            path: project.root.clone(),
            name: project.name.clone(),
            opened,
            favorite,
        });
    }

    pub fn visible(&self, query: &str) -> Vec<&RecentProject> {
        let query = query.trim().to_lowercase();
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| {
                entry.name.to_lowercase().contains(&query)
                    || entry.path.to_string_lossy().to_lowercase().contains(&query)
            })
            .collect();
        entries.sort_by(|a, b| {
            let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
            b.favorite
                .cmp(&a.favorite)
                .then_with(|| match self.sort {
                    Sort::Recent => b.opened.cmp(&a.opened).then_with(by_name),
                    Sort::Name => by_name(),
                })
                .then_with(|| a.path.cmp(&b.path))
        });
        entries
    }
}

pub struct Store(PathBuf);

impl Store {
    pub fn local() -> Result<Self> {
        Ok(Self(
            Self::settings_dir()?.join("recent-projects.astraedata"),
        ))
    }

    pub(crate) fn settings_dir() -> Result<PathBuf> {
        let home = || {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .context("Не найдена домашняя папка")
        };
        let env_path = |name| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let base = if cfg!(target_os = "macos") {
            home()?.join("Library/Application Support")
        } else if cfg!(windows) {
            match env_path("APPDATA") {
                Some(path) => path,
                None => home()?.join("AppData/Roaming"),
            }
        } else {
            match env_path("XDG_CONFIG_HOME") {
                Some(path) if path.is_absolute() => path,
                _ => home()?.join(".config"),
            }
        };
        Ok(base.join("AstraeEditor"))
    }

    pub(crate) fn tabs_path(&self, manifest: &Path) -> PathBuf {
        let key = blake3::hash(manifest.as_os_str().as_encoded_bytes());
        self.0.with_file_name("tabs").join(format!("{key}.json"))
    }

    pub(super) fn read(&self) -> Result<Recents> {
        match fs::read(&self.0) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("Чтение списка {}", self.0.display())),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Recents::default()),
            Err(error) => Err(error).with_context(|| format!("Чтение {}", self.0.display())),
        }
    }

    pub(super) fn update(&self, edit: impl FnOnce(&mut Recents)) -> Result<Recents> {
        let parent = self.0.parent().context("Нет папки настроек")?;
        fs::create_dir_all(parent)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.0.with_extension("lock"))?;
        lock.lock()?;
        let mut current = self.read()?;
        edit(&mut current);
        files::atomic_write(&self.0, &serde_json::to_vec_pretty(&current)?)?;
        Ok(current)
    }

    pub fn remember(&self, project: &Project) -> Result<()> {
        self.update(|entries| entries.remember(project))?;
        Ok(())
    }

    pub(crate) fn rename_recent(&self, root: &Path, name: &str) -> Result<()> {
        if self
            .read()?
            .entries
            .iter()
            .any(|entry| entry.path == root && entry.name != name)
        {
            self.update(|list| {
                if let Some(entry) = list.entries.iter_mut().find(|e| e.path == root) {
                    entry.name = name.into();
                }
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use astrae_assets::authoring::Document;

    use super::super::starter::STARTER;
    use super::*;

    #[test]
    fn creates_a_native_starter_and_preserves_an_existing_project() {
        let temp = tempfile::tempdir().unwrap();
        let project = Project::create(temp.path(), "Orbit", true, false).unwrap();
        assert_eq!(
            fs::read(project.root.join("AGENTS.md")).unwrap(),
            PROJECT_GUIDE
        );
        assert_eq!(Project::open(&project.root).unwrap().name, "Orbit");
        let reopened = Project::open(&project.manifest_path).unwrap();
        assert_eq!(reopened.root, project.root);
        assert_eq!(
            reopened.manifest.startup_scene(&reopened.asset_root),
            Some(STARTER.into())
        );
        let manifest_before = fs::read(&project.manifest_path).unwrap();
        let scene = project.root.join("assets").join(STARTER);
        let before = fs::read(&scene).unwrap();
        assert_eq!(native::read_source(&scene).unwrap().name, "Main");
        assert!(Project::create(temp.path(), "Orbit", true, false).is_err());
        assert!(Project::create(temp.path(), "../outside", true, false).is_err());
        assert_eq!(fs::read(&scene).unwrap(), before);
        assert_eq!(fs::read(&project.manifest_path).unwrap(), manifest_before);
    }

    #[test]
    fn starter_loads_all_meshes_without_overwriting_the_selected_folder() {
        let temp = tempfile::tempdir().unwrap();
        let project = Project::create(temp.path(), "Orbit", false, true).unwrap();
        assert_eq!(
            fs::read(project.root.join("AGENTS.md")).unwrap(),
            PROJECT_GUIDE
        );
        let assets = project.root.join("assets");
        let doc = Document::read(&assets.join(STARTER)).unwrap();
        assert_eq!(doc.nodes.len(), 3);
        let reopened = Project::open(&project.root).unwrap();
        assert_eq!(reopened.name, "Orbit");
        assert_eq!(reopened.manifest.catalog.len(), 3);
        doc.load(&assets, &mut astrae_assets::Assets::default())
            .unwrap();
        assert!(Project::create(temp.path(), "Other", false, false).is_err());
        assert!(assets.join(STARTER).is_file());
    }

    #[test]
    fn opening_an_existing_project_only_adds_missing_instructions() {
        let temp = tempfile::tempdir().unwrap();
        let project = Project::create(temp.path(), "Orbit", true, false).unwrap();
        let guide = project.root.join("AGENTS.md");
        fs::remove_file(&guide).unwrap();
        assert!(Project::available(&project.root));
        assert!(!guide.exists());
        Project::open(&project.manifest_path).unwrap();
        assert_eq!(fs::read(&guide).unwrap(), PROJECT_GUIDE);

        let custom = "Инструкции команды\r\n";
        fs::write(&guide, custom).unwrap();
        Project::open(&project.root).unwrap();
        assert_eq!(fs::read_to_string(&guide).unwrap(), custom);

        fs::remove_file(&guide).unwrap();
        fs::create_dir(&guide).unwrap();
        Project::open(&project.root).unwrap();
        assert!(guide.is_dir());
    }

    #[test]
    fn flat_json_is_an_import_only_even_in_an_old_project() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        fs::create_dir(&assets).unwrap();
        let doc = Document::new("Legacy".into());
        let original = serde_json::json!({
            "version": 1, "camera": doc.camera, "light": doc.light, "objects": []
        })
        .to_string();
        let source = assets.join("scene.json");
        fs::write(&source, &original).unwrap();
        let registry = serde_json::json!({
            "version": 1,
            "assets": {
                "fd19a784-5997-408d-83c1-b5bb9ab3e958": {
                    "path": "scene.json", "size": original.len(), "hash": "0".repeat(64)
                }
            }
        });
        fs::write(
            assets.join(astrae_assets::registry::FILE),
            registry.to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join(FILE_NAME),
            r#"{"version":1,"title":"Old","asset_root":"assets","scenes":[{"file":"scene.json"}]}"#,
        )
        .unwrap();
        let project = Project::open(dir.path()).unwrap();
        assert!(
            project
                .manifest
                .startup_scene(&project.asset_root)
                .is_none()
        );
        assert!(
            astrae_assets::Assets::default()
                .load_scene(&source)
                .is_err()
        );
        let mut workspace =
            crate::app::Workspace::open(&project, None, Some("scene.json".into())).unwrap();
        let editor = &mut workspace.editor;
        assert!(editor.active_scene().unwrap().path.is_none());
        editor.save(editor.active, "main.scene".into()).unwrap();
        native::read_source(&assets.join("main.scene")).unwrap();
        assert_eq!(fs::read_to_string(source).unwrap(), original);
        let saved = Manifest::read(&project.manifest_path).unwrap();
        assert_eq!(
            saved.scene_paths().collect::<Vec<_>>(),
            [Path::new("main.scene")]
        );
    }

    #[test]
    fn legacy_project_gets_a_manifest_and_opens_the_first_registered_scene() {
        let temp = tempfile::tempdir().unwrap();
        let assets = temp.path().join("assets");
        fs::create_dir(&assets).unwrap();
        for (file, title) in [("aaa.scene", "Other Scene"), ("main.scene", "Entry Scene")] {
            let (bytes, _) = native::save(&Document::new(title.into()), false).unwrap();
            fs::write(assets.join(file), bytes).unwrap();
        }
        let project = Project::open(temp.path()).unwrap();
        assert!(project.manifest_path.is_file());
        assert_eq!(
            fs::read(temp.path().join("AGENTS.md")).unwrap(),
            PROJECT_GUIDE
        );
        assert_eq!(
            project.manifest.startup_scene(&project.asset_root),
            Some("main.scene".into())
        );
        let workspace = crate::app::Workspace::open(&project, None, None).unwrap();
        assert_eq!(
            workspace.editor.active_scene().unwrap().document.name,
            "Entry Scene"
        );
        let workspace =
            crate::app::Workspace::open(&project, None, Some("aaa.scene".into())).unwrap();
        assert_eq!(
            workspace.editor.active_scene().unwrap().document.name,
            "Other Scene"
        );
    }

    #[test]
    fn opening_honors_title_and_asset_root_and_tracks_saved_and_moved_files() {
        let temp = tempfile::tempdir().unwrap();
        let project = Project::create(temp.path(), "Orbit", true, true).unwrap();
        fs::rename(&project.asset_root, project.root.join("content")).unwrap();
        let mut manifest = project.manifest;
        manifest.title = "Orbit Remastered".into();
        manifest.asset_root = "content".into();
        fs::write(&project.manifest_path, manifest.bytes().unwrap()).unwrap();

        let project = Project::open(&project.manifest_path).unwrap();
        let mut editor = crate::app::Workspace::open(&project, None, None)
            .unwrap()
            .editor;
        assert_eq!(editor.project, "Orbit Remastered");
        assert_eq!(editor.root, project.asset_root);
        editor.create_folder(Path::new("levels")).unwrap();
        editor
            .move_file(Path::new(STARTER), Path::new("levels/main.scene"))
            .unwrap();
        editor
            .move_file(Path::new("cube.glb"), Path::new("levels/cube.glb"))
            .unwrap();
        editor.create();
        editor.save(editor.active, "another.scene".into()).unwrap();
        let saved = Project::open(&project.root).unwrap();
        let settings: serde_json::Value =
            serde_json::from_slice(&fs::read(saved.manifest_path).unwrap()).unwrap();
        let scenes = settings["scenes"].as_array().unwrap();
        assert_eq!(scenes.len(), 2);
        assert_eq!(scenes[0]["file"], "levels/main.scene");
        assert_eq!(scenes[1]["file"], "another.scene");
        assert!(scenes.iter().all(|scene| scene["uid"].is_string()));
        assert!(
            saved
                .manifest
                .catalog
                .iter()
                .any(|item| item.asset == Path::new("levels/cube.glb"))
        );
        assert_eq!(
            saved.manifest.startup_scene(&saved.asset_root),
            Some("levels/main.scene".into())
        );
    }

    #[test]
    fn external_renames_keep_the_startup_scene_and_catalog_model_bound() {
        let temp = tempfile::tempdir().unwrap();
        let project = Project::create(temp.path(), "Orbit", true, true).unwrap();
        let mut workspace = crate::app::Workspace::open(&project, None, None).unwrap();
        workspace.editor.create();
        let tab = workspace.editor.active;
        workspace.editor.save(tab, "aaa.scene".into()).unwrap();
        drop(workspace);

        let index = astrae_assets::registry::index(&project.asset_root).unwrap();
        let scene_uid = index.uid("main.scene").unwrap();
        let model_uid = index.uid("cube.glb").unwrap();
        fs::rename(
            project.asset_root.join("main.scene"),
            project.asset_root.join("z-renamed.scene"),
        )
        .unwrap();
        fs::rename(
            project.asset_root.join("cube.glb"),
            project.asset_root.join("renamed-cube.glb"),
        )
        .unwrap();

        let opened = Project::open(&project.root).unwrap();
        let workspace = crate::app::Workspace::open(&opened, None, None).unwrap();
        let scene = workspace.editor.active_scene().unwrap();
        assert_eq!(scene.path.as_deref(), Some(Path::new("z-renamed.scene")));
        let card = workspace
            .editor
            .browser
            .catalog_item(Path::new("renamed-cube.glb"))
            .unwrap();
        assert_eq!(card.label, "Cube");
        assert_eq!(card.uid.as_deref(), Some(model_uid));
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(&project.manifest_path).unwrap()).unwrap();
        assert_eq!(json["scenes"][0]["file"], "z-renamed.scene");
        assert_eq!(json["scenes"][0]["uid"], scene_uid);
    }

    #[test]
    fn invalid_manifest_is_reported_and_preserved() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("assets")).unwrap();
        let path = temp.path().join(FILE_NAME);
        for text in [
            r#"{"version":2,"title":"New version","asset_root":"assets"}"#,
            r#"{"version":1,"title":"Invalid path","asset_root":"../assets"}"#,
            r#"{"version":1,"title":"No assets","asset_root":"missing"}"#,
            r#"{"version":1,"title":"Invalid scene","asset_root":"assets","scenes":[{"file":"../escape.scene"}]}"#,
        ] {
            fs::write(&path, text).unwrap();
            assert!(Project::open(temp.path()).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            assert!(!temp.path().join("AGENTS.md").exists());
        }
    }

    #[test]
    fn renaming_a_project_preserves_recent_order_and_favourites() {
        let tmp = tempfile::tempdir().unwrap();
        let first = Project::create(tmp.path(), "Mercury", true, false).unwrap();
        let second = Project::create(tmp.path(), "Terra", true, false).unwrap();
        let store = Store(tmp.path().join("settings/recent.json"));
        store.remember(&first).unwrap();
        store.remember(&second).unwrap();
        let before = store
            .update(|list| {
                list.entries
                    .iter_mut()
                    .find(|e| e.path == first.root)
                    .unwrap()
                    .favorite = true;
            })
            .unwrap();
        store.rename_recent(&first.root, "Меркурий").unwrap();
        store
            .rename_recent(&tmp.path().join("unknown"), "Unknown")
            .unwrap();
        let after = store.read().unwrap();
        assert_eq!(after.entries.len(), 2);
        for (old, new) in before.entries.iter().zip(&after.entries) {
            assert_eq!(old.path, new.path);
            assert_eq!(old.favorite, new.favorite);
            assert_eq!(old.opened, new.opened);
            assert_eq!(
                new.name,
                if new.path == first.root {
                    "Меркурий"
                } else {
                    "Terra"
                }
            );
        }
    }

    #[test]
    fn concurrent_stores_merge_changes_and_forget_only_the_entry() {
        let temp = tempfile::tempdir().unwrap();
        let mars = Project::create(temp.path(), "Mars", true, false).unwrap();
        let terra = Project::create(temp.path(), "Terra", true, false).unwrap();
        let path = temp.path().join("settings/recent.json");
        let first = Store(path.clone());
        let second = Store(path);
        std::thread::scope(|scope| {
            scope.spawn(|| first.remember(&mars).unwrap());
            scope.spawn(|| second.remember(&terra).unwrap());
        });
        let root = &terra.root;
        first
            .update(|list| {
                list.entries
                    .iter_mut()
                    .find(|e| &e.path == root)
                    .unwrap()
                    .favorite = true
            })
            .unwrap();
        second
            .remember(&Project::open(&root.join(".")).unwrap())
            .unwrap();
        let list = first.update(|list| list.sort = Sort::Name).unwrap();
        assert_eq!(list.entries.len(), 2);
        assert_eq!(list.visible("")[0].name, "Terra");
        assert_eq!(list.visible("MARS")[0].name, "Mars");
        assert_eq!(list.visible(&root.display().to_string()).len(), 1);
        let list = second
            .update(|list| list.entries.retain(|e| &e.path != root))
            .unwrap();
        assert_eq!(list.entries.len(), 1);
        assert!(root.join("assets").join(STARTER).is_file());
    }
}
