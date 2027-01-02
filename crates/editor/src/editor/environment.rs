//! Project lighting snapshots. Scene edits copy the values, while the model
//! viewer follows a source without creating edits in any scene.
use super::{Editor, Tab};
use crate::files::{paths, transfer};
use anyhow::{Context, Result, ensure};
use astrae_assets::{
    DirectionalLight,
    authoring::{Document, native, resolve_asset},
    files::portable_asset_path,
    lighting::Environment,
    registry,
};
use bevy_scene_format::{Revision, atomic_write, read_limited};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const DIRECTORY: &str = "environments";
pub(crate) const MAX_BYTES: usize = 16 * 1024;

pub(crate) fn is_preset(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.ends_with(".env.json"))
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    light: DirectionalLight,
    environment: Environment,
}

impl Settings {
    fn from_doc(doc: &Document) -> Self {
        Self {
            light: doc.light,
            environment: doc.environment.clone(),
        }
    }

    fn matches(&self, doc: &Document) -> bool {
        self.light == doc.light && self.environment == doc.environment
    }

    fn install(self, tab: &mut Tab) {
        if self.matches(&tab.document) {
            return;
        }
        let before = (!tab.is_model).then(|| tab.document.clone());
        tab.document.light = self.light;
        tab.document.environment = self.environment;
        if let Some(before) = before {
            tab.checkpoint(before);
        } else {
            tab.mark_scene_changed();
        }
    }

    fn validate(&self) -> Result<()> {
        self.light.validate()?;
        self.environment.validate()
    }

    // Keep the UID authoritative across moves. Missing panoramas must not
    // prevent applying the exposure, fog and the rest of the lighting.
    fn resolve(&mut self, root: &Path) -> Result<bool> {
        let env = &mut self.environment;
        let Some(path) = &env.map else {
            return Ok(false);
        };
        let mut hint = portable_asset_path(path).context("Некорректный путь HDRI")?;
        registry::index(root)?.read_ref(&mut hint, &mut env.map_uid);
        if resolve_asset(root, Path::new(&hint)).is_ok_and(|p| p.is_file()) {
            env.map = Some(hint.into());
            return Ok(false);
        }
        env.map = None;
        env.map_uid = None;
        env.background = false;
        Ok(true)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    version: u32,
    name: String,
    lighting: Settings,
}

fn read(root: &Path, path: &Path) -> Result<Preset> {
    ensure!(is_preset(path), "Выберите файл окружения");
    let file = resolve_asset(root, path)?;
    ensure!(file.is_file(), "Ожидался файл окружения");
    let bytes = read_limited(&file, MAX_BYTES)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    let preset = match value["version"].as_u64() {
        Some(2) => serde_json::from_value(value)?,
        Some(1) => {
            let lighting = &value["lighting"];
            let environment =
                native::import_environment(lighting).context("Нет настроек освещения")?;
            Preset {
                version: 1,
                name: value["name"]
                    .as_str()
                    .context("Нет имени окружения")?
                    .to_owned(),
                lighting: Settings {
                    light: Document::new(String::new()).light,
                    environment,
                },
            }
        }
        _ => anyhow::bail!("Неизвестная версия окружения"),
    };
    ensure!(
        !preset.name.trim().is_empty()
            && preset.name.chars().count() <= 160
            && !preset.name.chars().any(char::is_control),
        "Некорректное имя окружения"
    );
    preset.lighting.validate()?;
    Ok(preset)
}

fn directory(root: &Path) -> Result<PathBuf> {
    let path = root.join(DIRECTORY);
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && !paths::is_link(&meta),
        "Недопустимая папка окружений"
    );
    Ok(path)
}

/// Called only when opening the picker. Use paths, never mutable list indices.
pub(crate) fn choices(root: &Path) -> Result<Vec<(PathBuf, String)>> {
    if !root.join(DIRECTORY).try_exists()? {
        return Ok(Vec::new());
    }
    let mut entries = vec![];
    for file in fs::read_dir(directory(root)?)? {
        let file = file?;
        let path = Path::new(DIRECTORY).join(file.file_name());
        if is_preset(&path)
            && file.file_type()?.is_file()
            && let Ok(preset) = read(root, &path)
        {
            entries.push((path, preset.name));
        }
    }
    entries.sort_by_cached_key(|(path, name)| (name.to_lowercase(), path.clone()));
    Ok(entries)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Source {
    #[default]
    Preview,
    Scene,
    Preset(PathBuf),
}

pub(super) struct Applied {
    path: PathBuf,
    name: String,
    original: Settings,
    settings: Settings,
}

impl Tab {
    fn applied(&self) -> Option<&Applied> {
        self.applied_environment
            .as_ref()
            .filter(|a| a.settings.matches(&self.document))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ModelEnvironmentKey {
    model_tab: u64,
    browser_revision: u64,
    scene_tab_and_revision: Option<(u64, u64)>,
}

#[derive(Default)]
pub(crate) struct Library {
    pub(super) model: Source,
    pub(crate) previous: Option<Source>,
    model_name: String,
    synced: Option<ModelEnvironmentKey>,
    pub(crate) show_rendered: bool,
}

impl Editor {
    // The scene has already been indexed and the transfer lock is held.
    pub(super) fn publish_environment(&mut self, index: usize) -> Result<()> {
        let tab = &self.tabs[index];
        let path = tab.source_path().context("Сначала сохраните сцену")?;
        let key = portable_asset_path(path).context("Некорректный путь сцены")?;
        let registry = registry::index(&self.root)?;
        let id = registry
            .uid(&key)
            .map(str::to_owned)
            .unwrap_or_else(|| blake3::hash(key.as_bytes()).to_string());
        let relative = Path::new(DIRECTORY).join(format!("scene-{id}.env.json"));
        let mut lighting = Settings::from_doc(&tab.document);
        lighting.validate()?;
        if let Some(path) = &mut lighting.environment.map {
            let mut hint = portable_asset_path(path).context("Некорректный путь HDRI")?;
            registry.save_ref(&mut hint, &mut lighting.environment.map_uid);
            *path = hint.into();
        }
        let mut name: String = tab
            .document
            .name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect();
        if name.is_empty() {
            name = "Без названия".into();
        }
        let bytes = serde_json::to_vec_pretty(&Preset {
            version: 2,
            name: name.clone(),
            lighting,
        })?;
        ensure!(bytes.len() <= MAX_BYTES, "Слишком большой файл окружения");
        let dir = self.root.join(DIRECTORY);
        if !dir.try_exists()? {
            fs::create_dir(&dir)?;
        }
        let target = directory(&self.root)?.join(relative.file_name().unwrap());
        let expected = match target.symlink_metadata() {
            Ok(meta) => {
                ensure!(
                    meta.is_file() && !paths::is_link(&meta),
                    "Недопустимый файл окружения"
                );
                let old = read_limited(&target, MAX_BYTES)?;
                if old == bytes {
                    return Ok(());
                }
                let existing: Preset = serde_json::from_slice(&old)?;
                ensure!(existing.version == 2, "Неизвестная версия файла окружения");
                Revision::of(&old)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Revision::Missing,
            Err(e) => return Err(e.into()),
        };
        atomic_write(&target, &bytes, expected)?;
        self.browser.descriptions.insert(
            relative.clone(),
            super::browser::Description {
                name,
                ..Default::default()
            },
        );
        self.browser.update_file(relative, Some(bytes.len() as u64));
        Ok(())
    }

    pub(crate) fn save_environment(&mut self) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let tab = self.active_scene().context("Откройте сцену")?;
        if tab.source_path().is_none() {
            return self.begin_save(self.active, false);
        }
        let _lock = transfer::Lock::idle(&self.root)?;
        self.publish_environment(self.active)?;
        self.status = format!(
            "Окружение сохранено · {}",
            self.tabs[self.active].document.name
        );
        Ok(())
    }

    pub(crate) fn environment_label(&self) -> &str {
        if self.active_tab().is_some_and(|t| t.is_model) {
            if self.environments.model_name.is_empty() {
                "Настройки просмотра"
            } else {
                &self.environments.model_name
            }
        } else {
            self.active_scene()
                .and_then(Tab::applied)
                .map_or("Своё окружение", |a| &a.name)
        }
    }

    pub(crate) fn environment_source(&self) -> Source {
        if self.active_tab().is_some_and(|t| t.is_model) {
            self.environments.model.clone()
        } else {
            self.active_scene()
                .and_then(Tab::applied)
                .map_or(Source::Preview, |a| Source::Preset(a.path.clone()))
        }
    }

    pub(crate) fn choose_environment(&mut self, source: Source) -> Result<()> {
        let tab = self
            .active_tab()
            .filter(|t| !t.is_image())
            .context("Откройте сцену или модель")?;
        if tab.is_model {
            self.apply_model_environment(&source)?;
            if self.environments.model != source {
                self.environments.previous =
                    Some(std::mem::replace(&mut self.environments.model, source));
            }
        } else {
            crate::mcp::inspect::allow_write()?;
            match source {
                Source::Preview => {
                    let Some(current) = tab.applied() else {
                        return Ok(());
                    };
                    let settings = current.original.clone();
                    if current.settings == settings {
                        self.tab().applied_environment = None;
                    }
                    settings.install(self.tab());
                    self.status = "Своё окружение восстановлено".into();
                }
                Source::Preset(path) => {
                    let Preset {
                        name, mut lighting, ..
                    } = read(&self.root, &path)?;
                    let missing = lighting.resolve(&self.root)?;
                    let original = tab
                        .applied()
                        .map_or_else(|| Settings::from_doc(&tab.document), |a| a.original.clone());
                    self.tab().applied_environment = Some(Applied {
                        path,
                        name: name.clone(),
                        original,
                        settings: lighting.clone(),
                    });
                    lighting.install(self.tab());
                    self.environment_status(&name, missing);
                }
                Source::Scene => anyhow::bail!("Источник доступен в просмотре модели"),
            }
        }
        self.environments.show_rendered = true;
        Ok(())
    }

    fn environment_status(&mut self, name: &str, missing: bool) {
        self.status = if missing {
            format!("{name} · HDRI не найден, применено без панорамы")
        } else {
            format!("Окружение · {name}")
        };
    }

    fn model_key(&self) -> ModelEnvironmentKey {
        ModelEnvironmentKey {
            model_tab: self.tabs[self.active].id,
            browser_revision: self.browser.revision,
            scene_tab_and_revision: self
                .placement_scene()
                .map(|i| (self.tabs[i].id, self.tabs[i].draft_revision())),
        }
    }

    pub(crate) fn sync_model_environment(&mut self) {
        if !self.active_tab().is_some_and(|t| t.is_model)
            || self.environments.synced == Some(self.model_key())
        {
            return;
        }
        let source = self.environments.model.clone();
        if let Err(error) = self.apply_model_environment(&source) {
            self.apply_model_environment(&Source::Preview)
                .expect("built-in model lighting");
            self.environments.model = Source::Preview;
            self.status = format!("Настройки просмотра · {error:#}");
        }
    }

    fn apply_model_environment(&mut self, source: &Source) -> Result<()> {
        let (name, mut settings) = match source {
            Source::Preview => (
                "Настройки просмотра".into(),
                Settings::from_doc(&Document::new(String::new())),
            ),
            Source::Scene => {
                let i = self.placement_scene().context("Сцена недоступна")?;
                let doc = &self.tabs[i].document;
                (format!("Сцена · {}", doc.name), Settings::from_doc(doc))
            }
            Source::Preset(path) => {
                let preset = read(&self.root, path)?;
                (preset.name, preset.lighting)
            }
        };
        let missing = settings.resolve(&self.root)?;
        settings.install(self.tab());
        if missing || self.environments.model != *source {
            self.environment_status(&name, missing);
        }
        self.environments.model_name = name;
        self.environments.synced = Some(self.model_key());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_scene_save_rename_copy_restore_and_undo() {
        let (project, root) = crate::checks::project();
        let mut e = Editor::new(project.path(), "astrae".into()).unwrap();
        e.tab().document.name = "День".into();
        e.tab().document.environment.exposure = 1.;
        e.tab().document.environment.fog.enabled = true;
        e.tab().document.light.direction = [0., -1., 0.];
        e.save(0, "day.scene".into()).unwrap();
        let list = choices(&root).unwrap();
        assert_eq!(list.len(), 1, "{}", e.status);
        assert_eq!(list[0].1, "День");
        e.move_file(Path::new("day.scene"), Path::new("renamed.scene"))
            .unwrap();
        e.tab().document.environment.exposure = 2.;
        e.save_environment().unwrap();
        assert_eq!(choices(&root).unwrap(), list);
        let source = Source::Preset(list[0].0.clone());
        let original = e.tab().document.clone();
        e.create();
        let before = e.tab().document.clone();
        e.choose_environment(source.clone()).unwrap();
        assert_eq!(e.tab().document.environment, original.environment);
        assert_eq!(e.tab().document.light, original.light);
        assert_eq!(e.tab().document.name, before.name);
        assert_eq!(e.tab().undo_len(), 1);
        e.tab().undo();
        assert_eq!(e.tab().document, before);
        e.tab().redo();
        e.choose_environment(Source::Preview).unwrap();
        assert_eq!(e.tab().document, before);
        e.choose_environment(source).unwrap();
        e.save(1, "copy.scene".into()).unwrap();
        assert_eq!(choices(&root).unwrap().len(), 2);
        fs::remove_file(root.join(&list[0].0)).unwrap();
        let copy = Document::open(&root.join("copy.scene"), &root).unwrap();
        assert_eq!(copy.environment, original.environment);
        assert_eq!(copy.light, original.light);
    }

    #[test]
    fn environment_model_switching_preserves_scene_model_and_history() {
        let (project, root) = crate::checks::project();
        let mut e = Editor::new(project.path(), "astrae".into()).unwrap();
        e.tab().document.environment.ambient = 0.13;
        e.save(0, "test.scene".into()).unwrap();
        let path = choices(&root).unwrap()[0].0.clone();
        e.tab().document.environment.ambient = 1.3;
        let scene = e.tab().document.clone();
        e.open_model("models/crate.glb".into()).unwrap();
        let model = e.tab().document.clone();
        e.choose_environment(Source::Scene).unwrap();
        assert_eq!(e.tab().document.environment, scene.environment);
        e.choose_environment(Source::Preset(path.clone())).unwrap();
        assert_eq!(e.tab().document.environment.ambient, 0.13);
        assert!(e.environments.show_rendered);
        let previous = e.environments.previous.clone().unwrap();
        e.choose_environment(previous).unwrap();
        assert_eq!(e.tab().document.environment.ambient, 1.3);
        e.activate(0);
        assert_eq!(e.tab().document, scene);
        e.tab().document.environment.ambient = 2.;
        e.tab().mark_scene_changed();
        e.activate(1);
        assert_eq!(e.tab().document.environment.ambient, 2.);
        e.choose_environment(Source::Preset(path.clone())).unwrap();
        fs::remove_file(root.join(path)).unwrap();
        e.refresh().unwrap();
        e.sync_model_environment();
        assert_eq!(e.tab().document, model);
        assert_eq!(e.tab().undo_len(), 0);
        assert!(!e.tab().dirty());
    }

    #[test]
    fn environment_legacy_missing_panorama_and_invalid_files() {
        let (project, root) = crate::checks::project();
        let mut e = Editor::new(project.path(), "astrae".into()).unwrap();
        fs::create_dir(root.join(DIRECTORY)).unwrap();
        let path = PathBuf::from("environments/office.env.json");
        fs::write(root.join(&path),r#"{"name":"Кабинет","version":1,"lighting":{"ambient_brightness":58,"exposure_ev100":5.65,"hdri":"warehouse","hdri_background":true,"fog":{"color":[1,0,0],"start":10,"end":30}}}"#).unwrap();
        let bad = PathBuf::from("environments/bad.env.json");
        fs::write(root.join(&bad), vec![0; MAX_BYTES + 1]).unwrap();
        assert_eq!(
            choices(&root).unwrap(),
            vec![(path.clone(), "Кабинет".into())]
        );
        e.choose_environment(Source::Preset(path)).unwrap();
        let doc = e.tab().document.clone();
        assert!((doc.environment.exposure - 0.35).abs() < 0.001);
        assert!((doc.environment.ambient - 0.232).abs() < 0.001);
        assert!(doc.environment.map.is_none() && !doc.environment.background);
        assert!(e.status.contains("HDRI"));
        assert!(doc.environment.fog.enabled);
        assert_eq!(doc.environment.fog.start, 10.);
        assert!((doc.environment.fog.density - 0.06931).abs() < 0.001);
        for input in [
            r#"{"version":3}"#,
            r#"{"version":2,"name":"Bad","lighting":{"light":{"direction":[0,0,0],"color":[1,1,1]},"environment":{}}}"#,
        ] {
            fs::write(root.join(&bad), input).unwrap();
            assert!(e.choose_environment(Source::Preset(bad.clone())).is_err());
            assert_eq!(e.tab().document, doc);
        }
    }

    #[test]
    fn environment_save_failure_keeps_saved_scene_and_existing_data() {
        let (project, root) = crate::checks::project();
        let mut e = Editor::new(project.path(), "astrae".into()).unwrap();
        fs::write(root.join(DIRECTORY), b"keep").unwrap();
        e.save(0, "test.scene".into()).unwrap();
        assert!(root.join("test.scene").is_file());
        assert!(!e.tab().dirty());
        assert!(e.status.contains("Окружение не сохранено"));
        assert_eq!(fs::read(root.join(DIRECTORY)).unwrap(), b"keep");
    }
}
