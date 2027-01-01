//! Project editing is independent of scene, model and story document history.
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use astrae_assets::{authoring::resolve_asset, project::valid_game_id};
use bevy_scene_format::Revision;

use super::{Dialog, Editor};
use crate::{
    files::transfer,
    project_manager::Store,
    project_manifest::{Manifest, settings::Settings},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    General,
    Startup,
    Window,
    Viewport,
    Translations,
}

pub struct ProjectDialog {
    pub original: Manifest,
    revision: Revision,
    pub title: String,
    pub game: String,
    pub startup: Option<PathBuf>,
    pub settings: Settings,
    pub section: Section,
    pub error: Option<String>,
    pub scene_filter: String,
    pub translations: Option<Box<super::translations::Workspace>>,
}

impl ProjectDialog {
    pub fn load(editor: &Editor) -> Result<Self> {
        let path = &editor.manifest_path;
        ensure!(path.symlink_metadata()?.is_file(), "Проверьте файл проекта");
        let (manifest, revision) = Manifest::read_current(path)?;
        ensure!(
            path.parent()
                .unwrap()
                .join(&manifest.asset_root)
                .canonicalize()?
                == editor.root,
            "Папка ресурсов изменилась. Откройте проект заново"
        );
        let startup = manifest.scene_paths().next().map(Path::to_owned);
        Ok(Self {
            title: manifest.title.clone(),
            game: manifest.game.clone().unwrap_or_default(),
            startup,
            settings: manifest.settings,
            original: manifest,
            revision,
            section: Section::General,
            error: None,
            scene_filter: String::new(),
            translations: None,
        })
    }

    pub fn open_translations(&mut self, editor: &Editor, direct: bool) -> Result<()> {
        let extension = self.original.game.as_deref().unwrap_or("runtime");
        let workspace = super::translations::Workspace::load(editor, extension, direct)?;
        self.translations = Some(Box::new(workspace));
        self.section = Section::Translations;
        self.error = None;
        Ok(())
    }

    pub fn changed(&self) -> bool {
        self.title != self.original.title
            || self.game != self.original.game.as_deref().unwrap_or_default()
            || self.startup.as_deref() != self.original.scene_paths().next()
            || self.settings != self.original.settings
    }

    pub fn problem(&self) -> Option<(Section, &'static str)> {
        if self.title.trim().is_empty() || self.title.chars().any(char::is_control) {
            return Some((Section::General, "Введите название проекта в одну строку"));
        }
        let game = self.game.trim();
        if !game.is_empty() && !valid_game_id(game) {
            return Some((
                Section::Startup,
                "ID игры может содержать до 64 латинских букв, цифр, дефисов и подчёркиваний",
            ));
        }
        None
    }

    fn prepare(&self, root: &Path) -> Result<Manifest> {
        if let Some((_, message)) = self.problem() {
            anyhow::bail!(message);
        }
        let mut manifest = self.original.clone();
        manifest.title = self.title.trim().to_owned();
        manifest.game = (!self.game.trim().is_empty()).then(|| self.game.trim().to_owned());
        manifest.settings = self.settings;
        if self.startup.as_deref() != self.original.scene_paths().next() {
            let file = self
                .startup
                .as_deref()
                .context("Выберите стартовую сцену")?;
            manifest.set_startup_scene(file)?;
            ensure!(
                resolve_asset(root, file)?.is_file(),
                "Стартовая сцена недоступна. Обновите список файлов"
            );
        }
        Ok(manifest)
    }
}

impl Editor {
    pub fn open_settings(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        match ProjectDialog::load(self) {
            Ok(draft) => self.dialog = Some(Dialog::Project(Box::new(draft))),
            Err(error) => {
                self.dialog = Some(Dialog::ProjectError(format!(
                    "Не удалось открыть настройки проекта. {error:#}"
                )))
            }
        }
    }

    pub fn save_settings(&mut self, draft: &ProjectDialog) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let manifest = {
            let _lock = transfer::Lock::idle(&self.root)?;
            let path = &self.manifest_path;
            ensure!(
                path.symlink_metadata()?.is_file() && Revision::read(path)? == draft.revision,
                "Файл проекта изменён. Откройте настройки заново"
            );
            ensure!(
                path.parent()
                    .unwrap()
                    .join(&draft.original.asset_root)
                    .canonicalize()?
                    == self.root,
                "Папка ресурсов изменилась. Откройте проект заново"
            );
            let manifest = draft.prepare(&self.root)?;
            if manifest != draft.original {
                bevy_scene_format::atomic_write(path, &manifest.bytes()?, draft.revision)
                    .context("Не удалось сохранить настройки проекта")?;
            }
            manifest
        };
        if draft.original.settings.viewport.shading != manifest.settings.viewport.shading {
            self.shading.scene = None;
        }
        let renamed = self.project != manifest.title;
        self.project = manifest.title;
        self.status = "Настройки проекта сохранены".to_owned();
        if renamed
            && !crate::mcp::inspect::synthetic()
            && let Err(error) = Store::local().and_then(|store| {
                store.rename_recent(self.manifest_path.parent().unwrap(), &self.project)
            })
        {
            self.status =
                format!("Настройки сохранены. Не удалось обновить недавние проекты. {error:#}");
        }
        Ok(())
    }

    pub fn player_override(&self) -> bool {
        self.player.is_some()
    }
}
