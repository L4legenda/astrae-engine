mod browser;
pub(crate) mod creation;
pub(crate) mod deletion;
pub(crate) mod environment;
mod game_build;
mod hair;
pub mod images;
mod imports;
mod lifecycle;
mod monitor;
pub mod narrative;
mod placement;
mod playback;
mod player;
mod save;
mod session;
pub(crate) mod settings;
mod tab;
pub(crate) mod translations;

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
pub(crate) use game_build::WebOpen;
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
    ImageCopy(images::ImageCopy),
    Import(String),
    Report(Vec<String>),
    BuildError(String),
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
    pub(crate) environments: environment::Library,
    next_tab: u64,
    exit_queue: VecDeque<u64>,
    exit_active: Option<u64>,
    saved_tabs: Option<session::Tabs>,
    pub(crate) shading: session::ShadingChoices,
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
    hair_drafts: Vec<hair::Draft>,
    game_build: Option<game_build::GameBuild>,
    web_preview: Option<astrae_web::server::Server>,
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
            environments: Default::default(),
            next_tab: 0,
            exit_queue: VecDeque::new(),
            exit_active: None,
            saved_tabs: None,
            shading: Default::default(),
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
            hair_drafts: Vec::new(),
            game_build: None,
            web_preview: None,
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

    pub(crate) fn request_node_rename(&mut self, id: u64) {
        if let Some(tab) = self.active_scene()
            && let Some(node) = tab.document.nodes.iter().find(|node| node.id == id)
        {
            self.dialog = Some(Dialog::Rename {
                tab: tab.id,
                node: id,
                name: node.name.clone(),
                focus: true,
            });
        }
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
        self.sync_model_environment();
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
        if path == Path::new(astrae_assets::localization::FILE) {
            return self.open_translation_page(false);
        }
        if astrae_assets::images::is_document(&path)
            || (self.images.active.is_some() && project_files::is_image(&path))
        {
            return self.open_image(path, false);
        }
        if project_files::is_data_document(&path) {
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
        self.sync_model_environment();
        if let Err(error) = files::pair::read(&absolute) {
            self.status =
                format!("Модель открыта для просмотра. Файл правок не подходит · {error:#}");
        }
        Ok(())
    }

    /// Keep the preview tab and source model intact. The new scene owns all overrides.
    pub(crate) fn scene_from_model_preview(&mut self) -> Result<()> {
        ensure!(
            crate::mcp::inspect::allow_tab_change(),
            "Используйте tab_open"
        );
        let tab = self
            .active_tab()
            .filter(|t| t.is_model)
            .context("Откройте модель")?;
        let model = tab.document.nodes.first().context("Модель недоступна")?;
        let target = crate::selection::Target::Node(model.id);
        let scene = tab.document.clone();
        self.push(scene, None, None);
        self.tab().selection.replace(Some(target));
        self.status = "Материалы будут сохранены в новой сцене".into();
        Ok(())
    }

    pub fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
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

    pub(crate) fn save_material_preset(
        &mut self,
        material: astrae_assets::materials::MaterialStack,
    ) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let _lock = transfer::Lock::idle(&self.root)?;
        let copy = files::material::save(&self.root, &self.browser.folder, material)?;
        self.refresh_after_change(&format!("Сохранён материал «{}»", copy.display()));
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
mod tests;
