use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::Result;
use astrae_assets::{files::portable_asset_path, registry};
use serde::{Deserialize, Serialize};

use super::Editor;
use crate::{files, project_manager::Store, project_manifest::settings::Shading};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ShadingChoices {
    pub scene: Option<Shading>,
    pub model: Option<Shading>,
}

#[derive(Serialize, Deserialize)]
struct Document {
    path: PathBuf,
    uid: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Tabs {
    open: Vec<Document>,
    active: Option<usize>,
    #[serde(default)]
    shading: ShadingChoices,
    #[serde(default)]
    model_environment: super::environment::Source,
}

impl Tabs {
    fn read(path: &Path) -> Result<Option<Self>> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn write(&self, path: &Path) -> Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        files::atomic_write(path, &serde_json::to_vec(self)?)
    }

    fn restore(self, editor: &mut Editor, restore_tabs: bool) {
        editor.shading = self.shading;
        editor.environments.model = self.model_environment;
        if !restore_tabs {
            return;
        }
        let index = registry::index(&editor.root).ok();
        let mut active = None;
        let mut skipped = 0;
        for (i, doc) in self.open.into_iter().enumerate() {
            let path = match (&index, portable_asset_path(&doc.path)) {
                (Some(index), Some(path)) => {
                    PathBuf::from(index.resolve(&path, doc.uid.as_deref()))
                }
                _ => doc.path,
            };
            if editor.open(path).is_err() {
                skipped += 1;
            } else if self.active == Some(i) {
                active = editor
                    .stories
                    .active
                    .or_else(|| editor.active_tab().map(|tab| tab.id));
            }
        }
        if let Some(id) = active {
            if let Some(index) = editor.tab_index(id) {
                editor.activate(index);
            } else {
                editor.stories.active = Some(id);
            }
        }
        if skipped > 0 {
            editor.status = format!("Не удалось восстановить вкладок: {skipped}");
        }
    }
}

impl Editor {
    /// View choices also apply to explicit opens. An empty restored tab list
    /// is intentional and must suppress the startup scene.
    pub(crate) fn restore_session(&mut self, restore_tabs: bool) -> bool {
        match Store::local().and_then(|store| Tabs::read(&store.tabs_path(&self.manifest_path))) {
            Ok(Some(tabs)) => {
                tabs.restore(self, restore_tabs);
                restore_tabs
            }
            Ok(None) => false,
            Err(error) => {
                self.status = format!("Не удалось прочитать список вкладок: {error}");
                false
            }
        }
    }

    fn open_documents(&self) -> impl Iterator<Item = (u64, &Path)> {
        self.tabs
            .iter()
            .filter_map(|tab| Some((tab.id, tab.source_path()?)))
            .chain(
                self.stories
                    .tabs
                    .iter()
                    .map(|tab| (tab.id, tab.path.as_path())),
            )
    }

    fn changed_tabs(&self) -> Option<Tabs> {
        let selected = self
            .exit_active
            .or(self.stories.active)
            .or_else(|| self.active_tab().map(|t| t.id));
        let active = self
            .open_documents()
            .position(|(id, _)| Some(id) == selected);
        if let Some(saved) = &self.saved_tabs
            && saved.shading == self.shading
            && saved.model_environment == self.environments.model
            && saved.active == active
            && saved
                .open
                .iter()
                .map(|doc| doc.path.as_path())
                .eq(self.open_documents().map(|(_, path)| path))
        {
            return None;
        }
        let index = registry::index(&self.root).ok();
        let open = self
            .open_documents()
            .map(|(_, path)| {
                let uid = index
                    .as_ref()
                    .and_then(|index| index.uid(&portable_asset_path(path)?))
                    .map(str::to_owned);
                Document {
                    path: path.to_owned(),
                    uid,
                }
            })
            .collect();
        Some(Tabs {
            open,
            active,
            shading: self.shading,
            model_environment: self.environments.model.clone(),
        })
    }

    pub(crate) fn save_tabs(&mut self) {
        let Some(tabs) = self.changed_tabs() else {
            return;
        };
        if let Err(error) =
            Store::local().and_then(|store| tabs.write(&store.tabs_path(&self.manifest_path)))
        {
            self.status = format!("Не удалось сохранить список вкладок: {error}");
        }
        self.saved_tabs = Some(tabs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_manager::Project;

    #[test]
    fn shading_survives_reopening_without_restoring_documents() {
        let (dir, _) = crate::checks::project();
        let path = dir.path().join("tabs.json");
        let project = Project::open(dir.path()).unwrap();
        let mut editor = Editor::for_project(&project, None).unwrap();
        editor.open("models/crate.glb".into()).unwrap();
        let before = fs::read(&project.manifest_path).unwrap();
        editor.saved_tabs = editor.changed_tabs();
        editor.shading.scene = Some(Shading::Lit);
        editor.shading.model = Some(Shading::Wire);
        let changed = editor.changed_tabs().unwrap();
        changed.write(&path).unwrap();
        editor.saved_tabs = Some(changed);
        assert!(editor.changed_tabs().is_none());
        drop(editor);

        let mut reopened = Editor::for_project(&project, None).unwrap();
        Tabs::read(&path)
            .unwrap()
            .unwrap()
            .restore(&mut reopened, false);
        assert!(reopened.tabs.is_empty());
        assert_eq!(reopened.shading.scene, Some(Shading::Lit));
        assert_eq!(reopened.shading.model, Some(Shading::Wire));
        assert_eq!(fs::read(&project.manifest_path).unwrap(), before);

        let mut draft = crate::editor::settings::ProjectDialog::load(&reopened).unwrap();
        draft.settings.viewport.shading = Shading::Material;
        reopened.save_settings(&draft).unwrap();
        assert_eq!(reopened.shading.scene, None);
        assert_eq!(reopened.shading.model, Some(Shading::Wire));
    }

    #[test]
    fn model_environment_restores_without_reopening_the_source_scene() {
        let (dir, root) = crate::checks::project();
        let path = dir.path().join("tabs.json");
        let project = Project::open(dir.path()).unwrap();
        let mut editor = Editor::for_project(&project, None).unwrap();
        editor.create();
        editor.tab().document.environment.exposure = -1.5;
        editor.save(0, "night.scene".into()).unwrap();
        let preset = super::super::environment::choices(&root).unwrap()[0]
            .0
            .clone();
        editor.open_model("models/crate.glb".into()).unwrap();
        editor.saved_tabs = editor.changed_tabs();
        let source = super::super::environment::Source::Preset(preset);
        editor.choose_environment(source.clone()).unwrap();
        editor.changed_tabs().unwrap().write(&path).unwrap();
        let mut reopened = Editor::for_project(&project, None).unwrap();
        Tabs::read(&path)
            .unwrap()
            .unwrap()
            .restore(&mut reopened, false);
        reopened.open_model("models/crate.glb".into()).unwrap();
        assert_eq!(reopened.environment_source(), source);
        assert_eq!(reopened.tab().document.environment.exposure, -1.5);
    }

    #[test]
    fn older_sessions_use_project_defaults() {
        let tabs: Tabs = serde_json::from_str(r#"{"open":[],"active":null}"#).unwrap();
        assert_eq!(tabs.shading.scene, None);
        assert_eq!(tabs.shading.model, None);
    }

    #[test]
    fn closing_everything_persists_an_explicit_empty_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tabs.json");
        fs::create_dir(dir.path().join("assets")).unwrap();
        let project = Project::open(dir.path()).unwrap();
        assert!(Tabs::read(&path).unwrap().is_none());
        let mut editor = Editor::for_project(&project, None).unwrap();
        editor.create();
        editor.save(0, "main.scene".into()).unwrap();
        editor.saved_tabs = editor.changed_tabs();
        assert!(editor.changed_tabs().is_none());
        editor.close(0);
        editor.changed_tabs().unwrap().write(&path).unwrap();
        let mut reopened = Editor::for_project(&project, None).unwrap();
        Tabs::read(&path)
            .unwrap()
            .unwrap()
            .restore(&mut reopened, true);
        assert!(reopened.tabs.is_empty() && reopened.stories.tabs.is_empty());
    }

    #[test]
    fn browser_preview_tabs_restore_as_read_only_with_the_same_selection() {
        let (dir, root) = crate::checks::project();
        image::RgbaImage::new(4, 4)
            .save(root.join("alpha.png"))
            .unwrap();
        let project = Project::open(dir.path()).unwrap();
        let mut first = Editor::for_project(&project, None).unwrap();
        first.open("models/crate.glb".into()).unwrap();
        first.open("alpha.png".into()).unwrap();
        let saved = first.changed_tabs().unwrap();
        let mut reopened = Editor::for_project(&project, None).unwrap();
        saved.restore(&mut reopened, true);
        assert_eq!(reopened.tabs.len(), 2);
        assert!(reopened.tabs[0].is_model);
        assert!(reopened.active_tab().unwrap().is_image());
        assert!(reopened.active_scene().is_none());
        assert!(reopened.tabs.iter().all(|tab| !tab.dirty()));
    }

    #[test]
    fn mixed_tabs_keep_order_selection_and_survive_missing_and_renamed_files() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        fs::create_dir(&assets).unwrap();
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/crate.glb"),
            assets.join("cube.glb"),
        )
        .unwrap();
        let project = Project::open(dir.path()).unwrap();
        let mut editor = Editor::for_project(&project, None).unwrap();
        editor.create();
        editor.save(0, "main.scene".into()).unwrap();
        editor.open("cube.glb".into()).unwrap();
        editor.create_story(true).unwrap();
        let character = editor.stories.current().unwrap().path.clone();
        editor.create_story(false).unwrap();
        editor.open(character.clone()).unwrap();
        let path = dir.path().join("tabs.json");
        editor.changed_tabs().unwrap().write(&path).unwrap();
        let mut reopened = Editor::for_project(&project, None).unwrap();
        Tabs::read(&path)
            .unwrap()
            .unwrap()
            .restore(&mut reopened, true);
        assert!(
            editor
                .open_documents()
                .map(|(_, p)| p)
                .eq(reopened.open_documents().map(|(_, p)| p))
        );
        assert_eq!(reopened.stories.current().unwrap().path, character);

        reopened.saved_tabs = reopened.changed_tabs();
        reopened.activate(0);
        reopened.changed_tabs().unwrap().write(&path).unwrap();
        fs::rename(assets.join("main.scene"), assets.join("renamed.scene")).unwrap();
        fs::remove_file(assets.join("cube.glb")).unwrap();
        let mut restored = Editor::for_project(&project, None).unwrap();
        Tabs::read(&path)
            .unwrap()
            .unwrap()
            .restore(&mut restored, true);
        assert_eq!(restored.tabs.len(), 1);
        assert_eq!(restored.stories.tabs.len(), 2);
        assert_eq!(
            restored.active_scene().unwrap().source_path(),
            Some(Path::new("renamed.scene"))
        );
    }

    #[test]
    fn save_prompts_do_not_change_the_restored_selection() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("assets")).unwrap();
        let mut editor = Editor::new(dir.path(), PathBuf::new()).unwrap();
        editor.save(0, "first.scene".into()).unwrap();
        editor.create();
        editor.save(1, "second.scene".into()).unwrap();
        editor.tabs[0].document.name = "Changed".into();
        editor.request_exit();
        assert_eq!(editor.active, 0);
        assert_eq!(editor.changed_tabs().unwrap().active, Some(1));
        editor.cancel_close();
        assert_eq!(editor.changed_tabs().unwrap().active, Some(0));
    }
}
