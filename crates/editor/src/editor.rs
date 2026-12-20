mod browser;
pub(crate) mod creation;
pub(crate) mod deletion;
pub mod images;
mod imports;
mod lifecycle;
mod monitor;
pub mod narrative;
mod player;
mod session;
pub(crate) mod settings;
mod tab;

use std::{
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::{
    Assets,
    authoring::{Document, Node, SUFFIX, bevy, native, resolve_asset},
    files as project_files,
    registry::{self, Scanner},
};
use bevy_scene_format::Revision;
use glam::Vec3;

use crate::{
    files::{self, SaveMode, operations, transfer},
    project_manager::Project,
    project_manifest::Manifest,
};
use deletion::BrowserDeletion;
use player::PreviewProcess;

pub use browser::Browser;
pub use tab::Tab;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseRequest {
    Tab(u64),
    Exit(u64),
}

impl CloseRequest {
    pub fn tab(self) -> u64 {
        match self {
            Self::Tab(tab) | Self::Exit(tab) => tab,
        }
    }
}

pub enum Dialog {
    Project(Box<settings::ProjectDialog>),
    ProjectError(String),
    Save {
        tab: u64,
        path: String,
        after: Option<CloseRequest>,
        focus: bool,
        error: Option<String>,
    },
    ConfirmClose {
        request: CloseRequest,
        focus: bool,
        error: Option<String>,
    },
    Rename {
        tab: u64,
        node: u64,
        name: String,
        focus: bool,
    },
    Create(Box<creation::Form>),
    Folder {
        folder: PathBuf,
        name: String,
        focus: bool,
        error: Option<String>,
    },
    Move {
        old: PathBuf,
        path: String,
        focus: bool,
        error: Option<String>,
    },
    DeleteFile(Box<deletion::DeleteCheck>, bool),
    Relink {
        uid: String,
        old: PathBuf,
        query: String,
        error: Option<String>,
    },
    Image(images::NewImage),
    ImageCopy(images::ImageCopy),
    Import(String),
    Report(Vec<String>),
}

pub struct Editor {
    pub root: PathBuf,
    pub project: String,
    pub(crate) manifest_path: PathBuf,
    pub tabs: Vec<Tab>,
    pub stories: narrative::Workspace,
    pub images: images::Workspace,
    pub active: usize,
    model_return: Option<usize>,
    next_tab: u64,
    exit_queue: VecDeque<u64>,
    exit_active: Option<u64>,
    saved_tabs: Option<session::Tabs>,
    pub browser: Browser,
    monitor: monitor::Monitor,
    pub(crate) imports: imports::Queue,
    pub dialog: Option<Dialog>,
    pub status: String,
    pub exit: bool,
    pub assets_changed: bool,
    pub(crate) index_issue: Option<String>,
    pub changed_files: BTreeSet<PathBuf>,
    pub dragged_model: Option<PathBuf>,
    play: Option<PreviewProcess>,
    player: Option<PathBuf>,
    scanner: Arc<Mutex<Scanner>>,
    pub(crate) deletion: BrowserDeletion,
}

impl Editor {
    #[cfg(test)]
    pub fn new(path: &Path, player: PathBuf) -> Result<Self> {
        let mut editor = Self::for_project(&Project::open(path)?, Some(player))?;
        editor.create();
        Ok(editor)
    }

    pub fn for_project(project: &Project, player: Option<PathBuf>) -> Result<Self> {
        let root = project.asset_root.clone();
        let lock = transfer::Lock::acquire(&root)?;
        let recovery = lock.recover()?;
        let mut scanner = Scanner::new(&root)?;
        let scan = match recovery.as_ref() {
            Some(paths) => scan_transfer(&mut scanner, &paths.old, &paths.new),
            None => scanner.run(None).map(drop),
        };
        let mut browser = Browser::new(&root)?;
        let opened = (|| {
            scan?;
            let index = registry::index(&root)?;
            Manifest::sync(
                &project.manifest_path,
                &root,
                &browser.entries,
                recovery
                    .as_ref()
                    .map(|paths| (paths.old.as_path(), paths.new.as_path())),
                Some(&index),
            )
            .map(|manifest| manifest.available_catalog(Some(&index), &browser.entries))
        })();
        let opened = if recovery.is_some() {
            let catalog = opened.context("Не удалось завершить восстановление переноса")?;
            lock.finish()?;
            Ok(catalog)
        } else {
            opened
        };
        let status = match opened {
            Ok(catalog) => {
                browser.replace_catalog(catalog);
                String::new()
            }
            Err(error) => {
                browser.replace_catalog(project.manifest.available_catalog(None, &browser.entries));
                format!("Не удалось обновить сведения о ресурсах проекта: {error:#}")
            }
        };
        Ok(Self {
            root,
            project: project.name.clone(),
            manifest_path: project.manifest_path.clone(),
            tabs: Vec::new(),
            stories: Default::default(),
            images: Default::default(),
            active: 0,
            model_return: None,
            next_tab: 0,
            exit_queue: VecDeque::new(),
            exit_active: None,
            saved_tabs: None,
            browser,
            monitor: Default::default(),
            imports: Default::default(),
            dialog: None,
            status,
            exit: false,
            assets_changed: false,
            index_issue: None,
            changed_files: BTreeSet::new(),
            dragged_model: None,
            play: None,
            player,
            scanner: Arc::new(Mutex::new(scanner)),
            deletion: BrowserDeletion::default(),
        })
    }

    pub fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        if self.stories.active.is_some() || self.images.active.is_some() {
            return None;
        }
        self.tabs.get(self.active)
    }

    pub fn active_scene(&self) -> Option<&Tab> {
        self.active_tab().filter(|tab| !tab.is_preview())
    }

    pub fn activate(&mut self, index: usize) {
        if self.tabs[index].is_preview() && self.active_scene().is_some() {
            self.model_return = Some(self.active);
        }
        self.stories.active = None;
        self.images.active = None;
        self.active = index;
    }

    pub fn create(&mut self) {
        if !crate::mcp::inspect::allow_tab_change() {
            return;
        }
        let name = if self.tabs.is_empty() {
            "Главная сцена".into()
        } else {
            format!("Сцена {}", self.tabs.len() + 1)
        };
        self.push(Document::new(name), None, None);
    }

    pub fn request_new_folder(&mut self) {
        self.request_new_folder_in(self.browser.folder.clone());
    }

    pub(crate) fn request_new_folder_in(&mut self, folder: PathBuf) {
        let parent = self.root.join(&folder);
        let name = (1..)
            .map(|index| match index {
                1 => "Новая папка".to_owned(),
                _ => format!("Новая папка ({index})"),
            })
            .find(|name| !parent.join(name).exists())
            .expect("one of the suggested folder names must be available");
        self.dialog = Some(Dialog::Folder {
            folder,
            name,
            focus: true,
            error: None,
        });
    }

    fn push(&mut self, document: Document, path: Option<PathBuf>, revision: Option<Revision>) {
        self.stories.active = None;
        self.images.active = None;
        self.active = self.tabs.len();
        self.tabs
            .push(Tab::new(self.next_tab, document, path, revision));
        self.next_tab += 1;
    }

    pub fn open(&mut self, path: PathBuf) -> Result<()> {
        ensure!(
            crate::mcp::inspect::allow_tab_change(),
            "Используйте tab_open"
        );
        if astrae_assets::images::is_document(&path)
            || (self.images.active.is_some() && project_files::is_image(&path))
        {
            return self.open_image(path, false);
        }
        if project_files::is_narrative(&path) {
            return self.open_story(path);
        }
        if project_files::is_model(&path) {
            return self.open_model(path);
        }
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.path.as_ref() == Some(&path))
        {
            self.activate(index);
        } else {
            let absolute = resolve_asset(&self.root, &path)?;
            if project_files::is_image(&path) {
                ensure!(absolute.is_file(), "Ожидалось изображение");
                if self.active_scene().is_some() {
                    self.model_return = Some(self.active);
                }
                self.push(
                    Document::new(
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    ),
                    Some(path),
                    None,
                );
                return Ok(());
            }
            let native_path = native::is_source(&path) || native::is_packed(&path);
            let mut document = Document::open(&absolute, &self.root)?;
            document.bind_assets(&self.root)?;
            if native_path && document.native.is_none() {
                self.status =
                    "Сцена открыта для просмотра. Правки можно сохранить в отдельный файл.".into();
            }
            let imported = !project_files::is_native_scene(&path);
            let tab_path = (!imported).then(|| path.clone());
            let revision = if tab_path.is_some() {
                Some(Revision::read(&absolute)?)
            } else {
                None
            };
            self.push(document, tab_path, revision);
            if imported {
                self.tab().imported_from = Some(path);
            }
        }
        Ok(())
    }

    pub(crate) fn browse_image(&mut self, path: PathBuf) -> Result<()> {
        ensure!(
            crate::mcp::inspect::allow_tab_change(),
            "Смена вкладок недоступна"
        );
        ensure!(
            self.active_tab().is_some_and(Tab::is_image) && project_files::is_image(&path),
            "Откройте изображение"
        );
        ensure!(
            resolve_asset(&self.root, &path)?.is_file(),
            "Файл изображения не найден"
        );
        if let Some(i) = self
            .tabs
            .iter()
            .position(|tab| tab.path.as_ref() == Some(&path))
        {
            self.activate(i);
        } else {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let id = self.tabs[self.active].id;
            self.tabs[self.active] = Tab::new(id, Document::new(name), Some(path.clone()), None);
        }
        self.browser.selected = Some(path);
        Ok(())
    }

    pub fn open_model(&mut self, path: PathBuf) -> Result<()> {
        ensure!(
            crate::mcp::inspect::allow_tab_change(),
            "Используйте tab_open"
        );
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.is_model && tab.path.as_ref() == Some(&path))
        {
            self.activate(index);
            return Ok(());
        }
        let absolute = resolve_asset(&self.root, &path)?;
        let mut assets = Assets::default();
        let (mesh, color) = assets.load_mesh_preview(&absolute)?;
        let bounds = assets
            .mesh(mesh)
            .vertices
            .iter()
            .map(|vertex| Vec3::from(vertex.position))
            .fold(
                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(min, max), point| (min.min(point), max.max(point)),
            );
        let center = (bounds.0 + bounds.1) * 0.5;
        let diameter = (bounds.1 - bounds.0).length().max(0.001);
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut doc = Document::new(name.clone());
        let mut model = Node::new(1, name, Some(path.clone()));
        model.color = color.map_or([0.7, 0.7, 0.7], |color| {
            color.clamp(Vec3::ZERO, Vec3::ONE).to_array()
        });
        model.transform.scale = 2. / diameter;
        model.transform.translation = (-center * model.transform.scale).into();
        doc.nodes.push(model);
        doc.bind_assets(&self.root)?;
        if self.active_scene().is_some() {
            self.model_return = Some(self.active);
        }
        self.push(doc, Some(path), None);
        self.tab().is_model = true;
        if let Err(error) = files::pair::read(&absolute) {
            self.status =
                format!("Модель открыта для просмотра. Файл правок не подходит · {error:#}");
        }
        Ok(())
    }

    pub(crate) fn placement_scene(&self) -> Option<usize> {
        let tab = self.active_tab()?;
        if !tab.is_preview() {
            return Some(self.active);
        }
        self.model_return
            .filter(|&i| self.tabs.get(i).is_some_and(|t| !t.is_preview()))
    }

    /// Only an explicit placement action can leave a read-only preview and edit
    /// its originating scene. Keep the preview active if loading fails.
    pub(crate) fn place_asset(&mut self, path: PathBuf, point: Vec3) -> Result<()> {
        let target = self
            .placement_scene()
            .context("Откройте сцену для размещения")?;
        let previous = self.active;
        let mut point = point;
        if target != previous {
            ensure!(
                crate::mcp::inspect::allow_tab_change(),
                "Смена вкладок недоступна"
            );
            if let Some(camera) = self.tabs[target].free_view {
                point = camera.pivot;
            }
            self.activate(target);
        }
        let result = if project_files::is_image(&path) {
            files::model::reference::Reference::prepare(&self.root, &path)
                .and_then(|reference| self.add_reference(reference, point))
        } else if project_files::is_model(&path) {
            self.add_model(path, point)
        } else {
            self.add_scene_instance(&path, point)
        };
        if result.is_err() && previous != target {
            self.activate(previous);
        }
        result
    }

    pub fn add_model(&mut self, path: PathBuf, point: Vec3) -> Result<()> {
        ensure!(
            self.active_scene().is_some(),
            "Откройте сцену для добавления модели"
        );
        ensure!(project_files::is_model(&path), "поддерживаются GLB и FBX");
        Assets::default().load_mesh(&resolve_asset(&self.root, &path)?)?;
        self.add_loaded_model(path, point)
    }

    pub(crate) fn add_reference(
        &mut self,
        reference: files::model::reference::Reference,
        point: Vec3,
    ) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        ensure!(
            self.active_scene().is_some(),
            "Откройте сцену для размещения референса"
        );
        let _lock = transfer::Lock::idle(&self.root)?;
        let path = reference.publish(&self.root)?;
        self.tab().insert(reference.name, Some(path), point);
        self.status = "Добавлен референс изображения".into();
        Ok(())
    }

    pub(crate) fn add_loaded_model(&mut self, path: PathBuf, point: Vec3) -> Result<()> {
        ensure!(
            self.active_scene().is_some(),
            "Откройте сцену для размещения"
        );
        resolve_asset(&self.root, &path)?;
        self.tabs[self.active].insert_model(&self.root, path, point)
    }

    pub fn add_scene_instance(&mut self, path: &Path, point: Vec3) -> Result<()> {
        let tab = self
            .active_scene()
            .context("Откройте сцену для добавления экземпляра")?;
        let (document, id) = native::instantiate(&tab.document, &self.root, path, point)?;
        self.tab().replace_scene(document, id);
        Ok(())
    }

    pub fn reset_scene_override(&mut self, id: u64) -> Result<()> {
        let tab = self.active_scene().context("Сцена не открыта")?;
        let document = native::reset_override(&tab.document, &self.root, id)?;
        self.tab().replace_scene(document, id);
        Ok(())
    }

    pub fn duplicate_selection(&mut self) -> Result<()> {
        let tab = self.active_scene().context("Сцена не открыта")?;
        if tab.document.native.is_none() {
            self.tab().clone_selected();
            return Ok(());
        }
        let roots = tab.selection.roots(&tab.document);
        if roots.is_empty() {
            return Ok(());
        }
        let (document, copies) = native::duplicate_branches(&tab.document, &self.root, &roots)?;
        self.tab().replace_with_copies(document, &copies);
        Ok(())
    }

    pub fn unpack_scene_instance(&mut self, id: u64) -> Result<()> {
        let tab = self.active_scene().context("Сцена не открыта")?;
        let document = native::unpack_instance(&tab.document, &self.root, id)?;
        self.tab().replace_scene(document, id);
        Ok(())
    }

    pub fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    pub fn begin_save(&mut self, index: usize, as_new: bool) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        self.save_or_prompt(index, as_new, None)
    }

    pub fn save_before_close(&mut self, request: CloseRequest) -> Result<()> {
        if self.images.get(request.tab()).is_some() {
            return self.save_image(request.tab(), Some(request));
        }
        if self.stories.get(request.tab()).is_some() {
            self.save_story(request.tab())?;
            self.continue_close(request);
            return Ok(());
        }
        let index = self
            .tab_index(request.tab())
            .context("Вкладка уже закрыта")?;
        self.save_or_prompt(index, false, Some(request))
    }

    fn save_or_prompt(
        &mut self,
        index: usize,
        as_new: bool,
        after: Option<CloseRequest>,
    ) -> Result<()> {
        let tab = &self.tabs[index];
        ensure!(!tab.is_preview(), "Откройте сцену для сохранения");
        if let Some(path) = tab.path.clone().filter(|_| !as_new && !tab.projected()) {
            self.complete_save(tab.id, path, after)?;
        } else {
            let path = tab
                .path
                .clone()
                .filter(|_| !tab.projected())
                .unwrap_or_else(|| format!("{}{}", tab.document.name, SUFFIX).into());
            self.prompt_save(tab.id, path, after);
        }
        Ok(())
    }

    fn prompt_save(&mut self, tab: u64, path: PathBuf, after: Option<CloseRequest>) {
        self.dialog = Some(Dialog::Save {
            tab,
            path: path.to_string_lossy().into_owned(),
            after,
            focus: true,
            error: None,
        });
    }

    pub fn complete_save(
        &mut self,
        tab: u64,
        path: PathBuf,
        after: Option<CloseRequest>,
    ) -> Result<()> {
        let index = self.tab_index(tab).context("Вкладка уже закрыта")?;
        self.save(index, path)?;
        if let Some(request) = after {
            self.continue_close(request);
        }
        Ok(())
    }

    pub fn save(&mut self, index: usize, mut path: PathBuf) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let _lock = transfer::Lock::idle(&self.root)?;
        ensure!(
            !self.tabs[index].is_preview(),
            "Откройте сцену для сохранения"
        );
        ensure!(
            !native::is_packed(&path),
            "бинарная сцена предназначена для чтения"
        );
        if !project_files::is_native_scene(&path) {
            let name = path
                .file_name()
                .context("укажите имя сцены")?
                .to_string_lossy();
            path.set_file_name(format!("{name}{SUFFIX}"));
        }
        let target = project_files::destination(&self.root, &path)?;
        let tab = &mut self.tabs[index];
        let replaces = tab.path.as_ref() == Some(&path);
        ensure!(
            !(tab.projected() && replaces),
            "сохраните проекцию составной сцены в новый файл",
        );
        let mode = if replaces {
            SaveMode::Replace
        } else if tab.path.is_some() {
            SaveMode::Copy
        } else {
            SaveMode::New
        };
        let expected = if replaces {
            tab.revision.unwrap_or(Revision::read(&target)?)
        } else {
            Revision::Missing
        };
        let (source, revision) = files::save_scene(
            &self.root,
            &target,
            &tab.document,
            tab.saved_source(),
            mode,
            expected,
        )?;
        let scope = BTreeSet::from([path.clone()]);
        tab.mark_saved(path, source, revision);
        let scan = self.scanner.lock().unwrap().run(Some(&scope));
        self.refresh_status("Сцена сохранена", scan.map(drop), None);
        self.refresh_scene_instances(Some(index));
        Ok(())
    }

    fn refresh_scene_instances(&mut self, skip: Option<usize>) {
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if skip == Some(index) {
                continue;
            }
            if let Err(error) = tab.refresh_instances(&self.root) {
                self.status
                    .push_str(&format!(" · {}: {error:#}", tab.document.name));
            }
        }
    }

    pub fn refresh(&mut self) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let lock = transfer::Lock::acquire(&self.root)?;
        if let Some(paths) = lock.recover()? {
            scan_transfer(&mut self.scanner.lock().unwrap(), &paths.old, &paths.new)?;
            self.refresh_browser(Some((&paths.old, &paths.new)), true)?;
            lock.finish()?;
        } else {
            let changes = self.scanner.lock().unwrap().run(None)?;
            self.apply_external_moves(&changes);
            self.refresh_browser(None, true)?;
        }
        self.refresh_scene_instances(None);
        Ok(())
    }

    fn refresh_browser(&mut self, moved: Option<(&Path, &Path)>, indexed: bool) -> Result<()> {
        self.browser.replace_entries(files::scan(&self.root)?);
        self.browser.update_missing(&self.root);
        self.assets_changed = true;
        self.sync_manifest(moved, indexed)
    }

    fn sync_manifest(&mut self, moved: Option<(&Path, &Path)>, indexed: bool) -> Result<()> {
        let index = indexed.then(|| registry::index(&self.root)).transpose()?;
        let manifest = Manifest::sync(
            &self.manifest_path,
            &self.root,
            &self.browser.entries,
            moved,
            index.as_deref(),
        )?;
        self.project.clone_from(&manifest.title);
        self.browser
            .replace_catalog(manifest.available_catalog(index.as_deref(), &self.browser.entries));
        Ok(())
    }

    pub fn request_move(&mut self, old: PathBuf) {
        self.dialog = Some(Dialog::Move {
            path: old.to_string_lossy().replace('\\', "/"),
            old,
            focus: true,
            error: None,
        });
    }

    pub fn move_file(&mut self, old: &Path, new: &Path) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        self.move_file_checked(old, new, || Ok(None))
    }
    pub(crate) fn move_file_checked(
        &mut self,
        old: &Path,
        new: &Path,
        validate: impl FnOnce() -> Result<Option<transfer::PreparedMove>>,
    ) -> Result<()> {
        let lock = transfer::Lock::acquire(&self.root)?;
        files::paths::checked(&self.root, &old.to_string_lossy())?;
        files::paths::checked(&self.root, &new.to_string_lossy())?;
        for tab in &self.tabs {
            tab.check_disk(&self.root)?;
        }
        for tab in &self.stories.tabs {
            ensure!(
                Revision::read(&self.root.join(&tab.path))? == tab.revision,
                "Документ {} изменён другим приложением. Откройте его заново.",
                tab.path.display()
            );
        }
        ensure!(
            !self.images.reading_or_saving(old),
            "Дождитесь завершения операции с изображением"
        );
        if let Some(prepared) = validate()? {
            lock.execute_plan(old, new, Some(prepared))?;
        } else {
            lock.execute(old, new)?;
        }
        for tab in &mut self.images.tabs {
            tab.path = files::mapped(&tab.path, old, new);
        }
        self.stories.remap(&self.root, old, new);
        let scan = scan_transfer(&mut self.scanner.lock().unwrap(), old, new);
        for tab in &mut self.tabs {
            tab.remap_assets(old, new);
            if tab.is_preview() {
                continue;
            }
            tab.revision = tab
                .path
                .as_ref()
                .and_then(|path| resolve_asset(&self.root, path).ok())
                .and_then(|path| Revision::read(&path).ok());
        }
        self.browser.remap(old, new);
        self.assets_changed = true;
        self.index_issue = None;
        if let Err(error) = (|| {
            scan?;
            self.refresh_browser(Some((old, new)), true)?;
            lock.finish()
        })() {
            self.status = format!(
                "Файл перемещён. Обновите ресурсы или откройте проект заново, чтобы завершить перенос: {error:#}"
            );
            self.index_issue = Some(self.status.clone());
            return Ok(());
        }
        self.status = "Файл и ссылки обновлены".into();
        Ok(())
    }

    pub fn duplicate_file(&mut self, path: &Path) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let _lock = transfer::Lock::idle(&self.root)?;
        let copy = operations::duplicate(&self.root, path)?;
        self.refresh_after_change("Копия файла создана");
        self.browser.focus_file(copy);
        Ok(())
    }

    pub(crate) fn refresh_after_change(&mut self, message: &str) {
        let scan = self.scanner.lock().unwrap().run(None);
        let scan = scan.map(|changes| self.apply_external_moves(&changes));
        self.refresh_status(message, scan, None);
    }

    fn refresh_status(&mut self, message: &str, scan: Result<()>, moved: Option<(&Path, &Path)>) {
        self.assets_changed = true;
        let browser = self.refresh_browser(moved, scan.is_ok());
        self.report_asset_update(message, scan, browser);
    }

    fn report_asset_update(&mut self, message: &str, scan: Result<()>, browser: Result<()>) {
        let failed = scan.is_err() || browser.is_err();
        let mut status = message.to_owned();
        if let Err(error) = scan {
            status.push_str(&format!(". Ошибка обновления реестра ресурсов: {error:#}"));
        }
        if let Err(error) = browser {
            status.push_str(&format!(". Ошибка обновления файлов проекта: {error:#}"));
        }
        self.index_issue = failed.then(|| status.clone());
        self.status = status;
    }

    #[cfg(test)]
    pub fn create_folder(&mut self, name: &Path) -> Result<()> {
        self.create_folder_in(&self.browser.folder.clone(), name)
    }

    pub(crate) fn create_folder_in(&mut self, folder: &Path, name: &Path) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let _lock = transfer::Lock::idle(&self.root)?;
        ensure!(
            matches!(
                name.components().next(),
                Some(std::path::Component::Normal(_))
            ) && name.file_name() == Some(name.as_os_str()),
            "Укажите название одной папки"
        );
        let path = folder.join(name);
        files::paths::checked(&self.root, &path.to_string_lossy())?;
        let destination = project_files::destination(&self.root, &path)?;
        std::fs::create_dir(destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                anyhow::anyhow!("Файл или папка с таким названием уже существует")
            } else {
                anyhow::anyhow!("Не удалось создать папку: {error}")
            }
        })?;
        self.refresh_status("Папка создана", Ok(()), None);
        self.browser.enter(folder.to_owned());
        self.browser.focus_file(path);
        Ok(())
    }

    pub fn import(&mut self, source: &Path) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let _lock = transfer::Lock::idle(&self.root)?;
        let (doc, mut warnings) = bevy::copy_scene(source, &self.root)?;
        self.push(doc, None, None);
        self.refresh_after_change("Сцена импортирована");
        if warnings.is_empty() {
            warnings.push("Сцена импортирована".into());
        }
        self.dialog = Some(Dialog::Report(warnings));
        Ok(())
    }

    pub fn playing(&self) -> bool {
        self.play.is_some()
            || self
                .images
                .cooking
                .as_ref()
                .is_some_and(|(_, id)| id.is_some())
    }

    pub(crate) fn playing_scene(&self) -> Option<(u64, u64, bool)> {
        self.play.as_ref().map(PreviewProcess::source)
    }

    pub fn toggle_play(&mut self) -> Result<()> {
        if crate::mcp::inspect::synthetic() {
            crate::mcp::inspect::block("Для запуска игры используйте scene_play");
            anyhow::bail!("Для запуска игры используйте scene_play")
        }
        if self.play.take().is_some() {
            return Ok(());
        }
        if let Some((_, id)) = &mut self.images.cooking {
            if id.take().is_some() {
                self.status = "Запуск отменён".into();
                return Ok(());
            }
            anyhow::bail!("Дождитесь сборки ресурсов");
        }
        let id = self
            .active_scene()
            .or_else(|| {
                self.images.active?;
                self.tabs
                    .get(self.active)
                    .filter(|t| !t.is_model)
                    .or_else(|| self.tabs.get(self.model_return?).filter(|t| !t.is_model))
            })
            .context("Сцена не открыта")?
            .id;
        self.build_images(Some(id))
    }

    pub fn build_images(&mut self, run: Option<u64>) -> Result<()> {
        ensure!(self.images.cooking.is_none(), "Сборка уже выполняется");
        ensure!(
            !self
                .images
                .tabs
                .iter()
                .any(|tab| tab.saving() || tab.dirty()),
            "Сохраните изменённые изображения перед сборкой"
        );
        let root = self.root.clone();
        let cook = move || {
            let _lock = transfer::Lock::idle(&root)?;
            astrae_assets::images::cook_assets(&root)
        };
        if let Some(ctx) = &self.images.wake {
            self.images.cooking = Some((images::Task::spawn(Some(ctx), cook), run));
            self.status = "Сборка ресурсов…".into();
        } else {
            cook()?;
            if let Some(id) = run {
                self.start_player(id)?;
            }
        }
        Ok(())
    }

    fn start_player(&mut self, id: u64) -> Result<()> {
        let process = {
            let tab = self
                .tabs
                .iter()
                .find(|tab| tab.id == id && !tab.is_model)
                .context("Сцена закрыта")?;
            let scene = self.play_scene_path(tab);
            let player = match &self.player {
                Some(player) => player.clone(),
                None => {
                    let player = crate::launch::default_player()?;
                    match Manifest::read(&self.manifest_path)?.game {
                        Some(id) => astrae_assets::project::game_player(&player, &id)?,
                        None => player,
                    }
                }
            };
            PreviewProcess::start(&player, &self.root, tab, scene.as_deref())?
        };
        self.play = Some(process);
        Ok(())
    }

    /// The saved scene is the best source of truth when the tab has no
    /// unsaved changes; this keeps native scene data and avoids a temporary
    /// snapshot. Dirty or unsaved new scenes still use the snapshot preview.
    fn play_scene_path(&self, tab: &Tab) -> Option<PathBuf> {
        if tab.dirty() {
            return None;
        }
        let path = tab.path.as_ref()?;
        let absolute = resolve_asset(&self.root, path).ok()?;
        absolute.is_file().then_some(absolute)
    }

    #[cfg(test)]
    pub(crate) fn preview_snapshot(&self) -> Result<(tempfile::TempDir, PathBuf)> {
        let tab = self.active_scene().context("Сцена не открыта")?;
        player::snapshot(&self.root, &tab.document)
    }

    pub fn check_player(&mut self) {
        if self.play.as_mut().is_some_and(PreviewProcess::exited) {
            self.play = None;
        }
    }

    pub fn report(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.status = format!("{error:#}");
        }
    }
}

fn scan_transfer(scanner: &mut Scanner, old: &Path, new: &Path) -> Result<()> {
    let hint = project_files::portable_asset_path(old).zip(project_files::portable_asset_path(new));
    // Scenes outside the moved subtree can also have new hashes after remapping.
    scanner.events(None, hint.as_slice())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_failed_model_binding_keeps_the_scene_and_undo_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut tab = Tab::new(1, Document::new("Room".into()), None, None);
        tab.insert("Box".into(), None, Vec3::X);
        let before = tab.document.clone();
        let selected = tab.selection.active();
        let revision = tab.draft_revision();
        let history = tab.undo_len();
        std::fs::write(
            dir.path().join(astrae_assets::registry::FILE),
            b"broken registry",
        )
        .unwrap();
        assert!(
            tab.insert_model(dir.path(), "crate.glb".into(), Vec3::Y)
                .is_err()
        );
        assert!(tab.document == before);
        assert_eq!(tab.selection.active(), selected);
        assert_eq!(tab.draft_revision(), revision);
        assert_eq!(tab.undo_len(), history);
    }

    #[test]
    fn editor_manifest_tracks_assets_and_scene_saves_bind_uids() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let assets = root.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/crate.glb");
        std::fs::copy(source, assets.join("move.glb")).unwrap();

        let mut editor = Editor::new(root, PathBuf::from("astrae")).unwrap();
        assert!(assets.join(astrae_assets::registry::FILE).is_file());
        let uid = astrae_assets::registry::index(&assets)
            .unwrap()
            .uid("move.glb")
            .unwrap()
            .to_owned();

        editor.tabs[0]
            .document
            .nodes
            .push(Node::new(1, "Crate".into(), Some("move.glb".into())));
        editor.save(0, PathBuf::from("bound.scene")).unwrap();
        let scene = native::read_source(&assets.join("bound.scene")).unwrap();
        assert!(
            scene
                .resources
                .values()
                .any(|resource| resource.uid.as_deref() == Some(uid.as_str()))
        );

        editor
            .move_file(Path::new("move.glb"), Path::new("moved.glb"))
            .unwrap();
        let index = astrae_assets::registry::index(&assets).unwrap();
        assert_eq!(index.uid("moved.glb"), Some(uid.as_str()));
    }
}
