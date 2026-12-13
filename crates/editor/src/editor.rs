use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    process::{Child, Command},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::{
    Assets,
    authoring::{Document, Node, SUFFIX, native, resolve_asset},
};
use glam::Vec3;

use crate::{
    files::{self, Entry},
    import,
    selection::{Selection, Target, branch_ids},
};

pub struct Tab {
    pub id: u64,
    pub document: Document,
    pub path: Option<PathBuf>,
    pub selection: Selection,
    pub reveal_in_tree: Option<Target>,
    pub folded: HashSet<u64>,
    pub camera_visible: bool,
    pub is_model: bool,
    pub saved: Option<Document>,
    pub undo: Vec<Document>,
    pub redo: Vec<Document>,
    next_id: u64,
    projected: bool,
    pub initial_camera: astrae_assets::Camera,
}

impl Tab {
    pub fn dirty(&self) -> bool {
        !self.is_model
            && self.saved.as_ref().is_none_or(|saved| {
                let current = &self.document;
                // Undo keeps the source metadata for restoring opaque native entities.
                // Saving can replace that metadata without changing the editable content.
                current.version != saved.version
                    || current.name != saved.name
                    || current.camera != saved.camera
                    || current.light != saved.light
                    || current.nodes != saved.nodes
            })
    }
    pub fn checkpoint(&mut self, before: Document) {
        if self.document == before {
            return;
        }
        if self.undo.len() == 100 {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
    }
    pub fn undo(&mut self) {
        if let Some(doc) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.document, doc));
            self.selection.prune(&self.document);
        }
    }
    pub fn redo(&mut self) {
        if let Some(doc) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.document, doc));
            self.selection.prune(&self.document);
        }
    }
    pub fn insert(&mut self, name: String, mesh: Option<PathBuf>, position: Vec3) {
        let before = self.document.clone();
        let id = self.next_id;
        self.next_id += 1;
        let mut node = Node::new(id, name, mesh);
        node.transform.translation = position.into();
        self.document.nodes.push(node);
        self.selection.replace(Some(Target::Node(id)));
        self.checkpoint(before);
    }
    pub fn select_in_viewport(
        &mut self,
        targets: impl IntoIterator<Item = Target>,
        modifiers: egui::Modifiers,
        click: bool,
    ) {
        self.selection.apply(targets, modifiers, click);
        self.reveal_in_tree = self.selection.active();
    }

    pub fn selected_node(&self) -> Option<u64> {
        match self.selection.active() {
            Some(Target::Node(id)) => Some(id),
            _ => None,
        }
    }

    pub fn clone_selected(&mut self) {
        let roots = self.selection.roots(&self.document);
        if roots.is_empty() {
            return;
        }
        let before = self.document.clone();
        let branch = branch_ids(&before.nodes, roots.clone());
        let mut replacements = HashMap::new();
        for node in before.nodes.iter().filter(|node| branch.contains(&node.id)) {
            replacements.insert(node.id, self.next_id);
            self.next_id += 1;
        }
        self.document
            .nodes
            .extend(before.nodes.iter().filter_map(|original| {
                let mut node = original.clone();
                node.id = *replacements.get(&original.id)?;
                if let Some(&parent) = node.parent.as_ref().and_then(|id| replacements.get(id)) {
                    node.parent = Some(parent);
                }
                if roots.contains(&original.id) {
                    node.name.push_str(" — копия");
                }
                Some(node)
            }));
        self.selection.remap(&replacements);
        self.checkpoint(before);
    }

    pub fn delete_selected(&mut self) {
        let roots = self.selection.roots(&self.document);
        if roots.is_empty() {
            return;
        }
        let before = self.document.clone();
        let removed = branch_ids(&self.document.nodes, roots);
        self.document
            .nodes
            .retain(|node| !removed.contains(&node.id));
        self.selection.prune(&self.document);
        self.folded.retain(|id| !removed.contains(id));
        self.checkpoint(before);
    }
}

pub struct Browser {
    pub visible: bool,
    pub folder: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    pub query: String,
    pub selected: Option<PathBuf>,
    pub expanded: std::collections::HashSet<PathBuf>,
    pub revision: u64,
}

impl Browser {
    pub fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            visible: false,
            folder: PathBuf::new(),
            back: Vec::new(),
            forward: Vec::new(),
            entries: files::scan(root)?,
            query: String::new(),
            selected: None,
            expanded: std::collections::HashSet::new(),
            revision: 0,
        })
    }
    pub fn enter(&mut self, path: PathBuf) {
        self.expanded.extend(
            path.ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_owned),
        );
        if self.folder != path {
            self.back.push(std::mem::replace(&mut self.folder, path));
            self.forward.clear();
            self.selected = None;
        }
    }
    pub fn up(&mut self) {
        if let Some(parent) = self.folder.parent() {
            self.enter(parent.to_owned());
        }
    }
    pub fn back(&mut self) {
        if let Some(path) = self.back.pop() {
            self.forward.push(std::mem::replace(&mut self.folder, path));
            self.selected = None;
        }
    }
    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
    pub fn forward(&mut self) {
        if let Some(path) = self.forward.pop() {
            self.back.push(std::mem::replace(&mut self.folder, path));
            self.selected = None;
        }
    }
    pub fn remap(&mut self, old: &Path, new: &Path) {
        self.folder = files::mapped(&self.folder, old, new);
        for path in self
            .back
            .iter_mut()
            .chain(&mut self.forward)
            .chain(&mut self.selected)
        {
            *path = files::mapped(path, old, new);
        }
        self.expanded = self
            .expanded
            .drain()
            .map(|path| files::mapped(&path, old, new))
            .collect();
    }
}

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
    Folder {
        name: String,
        focus: bool,
        error: Option<String>,
    },
    Move {
        old: PathBuf,
        path: String,
    },
    Import(String),
    Report(Vec<String>),
}

pub struct Editor {
    pub root: PathBuf,
    pub project: String,
    pub tabs: Vec<Tab>,
    pub active: usize,
    model_return: Option<usize>,
    next_tab: u64,
    exit_queue: VecDeque<u64>,
    pub browser: Browser,
    pub dialog: Option<Dialog>,
    pub status: String,
    pub exit: bool,
    pub assets_changed: bool,
    pub dragged_model: Option<PathBuf>,
    pub play: Option<(Child, tempfile::TempDir)>,
    pub player: PathBuf,
}

impl Editor {
    pub fn new(project: &Path, player: PathBuf) -> Result<Self> {
        let root = project
            .join("assets")
            .canonicalize()
            .context("project must contain an assets directory")?;
        let browser = Browser::new(&root)?;
        let mut editor = Self {
            root,
            project: project
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            tabs: Vec::new(),
            active: 0,
            model_return: None,
            next_tab: 0,
            exit_queue: VecDeque::new(),
            browser,
            dialog: None,
            status: String::new(),
            exit: false,
            assets_changed: false,
            dragged_model: None,
            play: None,
            player,
        };
        editor.create();
        Ok(editor)
    }

    pub fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn active_scene(&self) -> Option<&Tab> {
        self.active_tab().filter(|tab| !tab.is_model)
    }

    pub fn activate(&mut self, index: usize) {
        if self.tabs[index].is_model && self.active_scene().is_some() {
            self.model_return = Some(self.active);
        }
        self.active = index;
    }

    pub fn create(&mut self) {
        let name = if self.tabs.is_empty() {
            "Главная сцена".into()
        } else {
            format!("Сцена {}", self.tabs.len() + 1)
        };
        self.push(Document::new(name), None);
    }

    pub fn request_new_folder(&mut self) {
        let parent = self.root.join(&self.browser.folder);
        let name = (1..)
            .map(|index| match index {
                1 => "Новая папка".to_owned(),
                _ => format!("Новая папка ({index})"),
            })
            .find(|name| !parent.join(name).exists())
            .expect("one of the suggested folder names must be available");
        self.dialog = Some(Dialog::Folder {
            name,
            focus: true,
            error: None,
        });
    }

    pub fn request_new_scene_in_folder(&mut self) {
        self.create();
        let name = &self.tabs[self.active].document.name;
        let path = self.browser.folder.join(format!("{name}{SUFFIX}"));
        self.prompt_save(self.tabs[self.active].id, path, None);
    }
    fn push(&mut self, document: Document, path: Option<PathBuf>) {
        let saved = path.as_ref().map(|_| document.clone());
        self.active = self.tabs.len();
        let next_id = document.nodes.iter().map(|node| node.id).max().unwrap_or(0) + 1;
        let projected = path.as_deref().is_some_and(|path| {
            native::is_packed(path) || (native::is_source(path) && document.native.is_none())
        });
        self.tabs.push(Tab {
            id: self.next_tab,
            initial_camera: document.camera,
            document,
            path,
            selection: Selection::default(),
            reveal_in_tree: None,
            folded: HashSet::new(),
            camera_visible: true,
            is_model: false,
            saved,
            undo: Vec::new(),
            redo: Vec::new(),
            next_id,
            projected,
        });
        self.next_tab += 1;
    }

    pub fn open(&mut self, path: PathBuf) -> Result<()> {
        if files::is_glb(&path) {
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
            if native::is_source(&path) || native::is_packed(&path) {
                let document = match native::open(&absolute, &self.root) {
                    Err(error) if native::is_source(&path) => {
                        let legacy = native::legacy_json(&absolute).ok().flatten().ok_or(error)?;
                        import::project_legacy(&legacy, &self.root)?.0
                    }
                    result => result?,
                };
                if document.native.is_none() {
                    self.status =
                        "Сцена открыта для просмотра. Правки можно сохранить в отдельный файл."
                            .into();
                }
                self.push(document, Some(path));
            } else if files::is_scene(&path) {
                self.push(Document::read(&absolute)?, Some(path));
            } else {
                self.push(Document::from_legacy(&absolute, &self.root)?, None);
            }
        }
        Ok(())
    }

    pub fn open_model(&mut self, path: PathBuf) -> Result<()> {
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
        let mesh = assets.load_mesh(&absolute)?;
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
        model.color = [0.7, 0.7, 0.7];
        model.transform.scale = 2. / diameter;
        model.transform.translation = (-center * model.transform.scale).into();
        doc.nodes.push(model);
        if self.active_scene().is_some() {
            self.model_return = Some(self.active);
        }
        self.push(doc, Some(path));
        self.tab().is_model = true;
        Ok(())
    }

    pub fn add_model(&mut self, path: PathBuf, point: Vec3) -> Result<()> {
        ensure!(
            self.active_scene().is_some(),
            "Откройте сцену для добавления модели"
        );
        ensure!(files::is_glb(&path), "поддерживаются GLB");
        Assets::default().load_mesh(&resolve_asset(&self.root, &path)?)?;
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.tab().insert(name, Some(path), point);
        Ok(())
    }

    pub fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    pub fn begin_save(&mut self, index: usize, as_new: bool) -> Result<()> {
        self.save_or_prompt(index, as_new, None)
    }

    pub fn save_before_close(&mut self, request: CloseRequest) -> Result<()> {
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
        ensure!(!tab.is_model, "Откройте сцену для сохранения");
        if let Some(path) = tab.path.clone().filter(|_| !as_new && !tab.projected) {
            self.complete_save(tab.id, path, after)?;
        } else {
            let path = tab
                .path
                .clone()
                .filter(|_| !tab.projected)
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
        ensure!(!self.tabs[index].is_model, "Откройте сцену для сохранения");
        ensure!(
            !native::is_packed(&path),
            "бинарная сцена предназначена для чтения"
        );
        if !files::is_scene(&path) {
            let name = path
                .file_name()
                .context("укажите имя сцены")?
                .to_string_lossy();
            path.set_file_name(format!("{name}{SUFFIX}"));
        }
        let target = files::destination(&self.root, &path)?;
        let tab = &mut self.tabs[index];
        ensure!(
            !(tab.projected && tab.path.as_ref() == Some(&path)),
            "сохраните проекцию составной сцены в новый файл",
        );
        ensure!(
            !target.exists() || tab.path.as_ref() == Some(&path),
            "файл уже существует"
        );
        if native::is_source(&path) {
            let mut snapshot = tab.document.clone();
            if snapshot.native.is_none() && !tab.projected {
                snapshot.native = tab.saved.as_ref().and_then(|saved| saved.native.clone());
            }
            let new_file = tab.path.as_ref().is_some_and(|current| current != &path);
            let (bytes, source) = native::save(&snapshot, new_file)?;
            files::atomic_write(&target, &bytes)?;
            tab.document.native = Some(source);
        } else {
            files::atomic_write(&target, &tab.document.bytes()?)?;
        }
        tab.saved = Some(tab.document.clone());
        tab.path = Some(path);
        tab.projected = false;
        self.refresh()?;
        self.status.clear();
        Ok(())
    }

    pub fn ask_close(&mut self, index: usize) {
        if self.tabs[index].dirty() {
            self.activate(index);
            self.dialog = Some(Dialog::ConfirmClose {
                request: CloseRequest::Tab(self.tabs[index].id),
                focus: true,
                error: None,
            });
        } else {
            self.close(index);
        }
    }

    pub fn request_exit(&mut self) {
        if matches!(
            self.dialog,
            Some(Dialog::ConfirmClose { .. } | Dialog::Save { after: Some(_), .. })
        ) {
            return;
        }
        let active = self
            .active_tab()
            .filter(|tab| tab.dirty())
            .map(|tab| tab.id);
        self.exit_queue = active
            .into_iter()
            .chain(
                self.tabs
                    .iter()
                    .filter(|tab| Some(tab.id) != active && tab.dirty())
                    .map(|tab| tab.id),
            )
            .collect();
        self.advance_exit();
    }

    pub fn cancel_close(&mut self) {
        self.exit_queue.clear();
    }

    pub fn continue_close(&mut self, request: CloseRequest) {
        match request {
            CloseRequest::Tab(tab) => {
                if let Some(index) = self.tab_index(tab) {
                    self.close(index);
                }
            }
            CloseRequest::Exit(_) => self.advance_exit(),
        }
    }

    fn advance_exit(&mut self) {
        while let Some(tab) = self.exit_queue.pop_front() {
            if let Some(index) = self.tab_index(tab)
                && self.tabs[index].dirty()
            {
                self.activate(index);
                self.dialog = Some(Dialog::ConfirmClose {
                    request: CloseRequest::Exit(tab),
                    focus: true,
                    error: None,
                });
                return;
            }
        }
        self.exit = true;
    }

    pub fn close(&mut self, index: usize) {
        let return_to_scene = index == self.active && self.tabs[index].is_model;
        self.tabs.remove(index);
        self.model_return = self.model_return.and_then(|previous| {
            (previous != index).then(|| previous - usize::from(index < previous))
        });
        if self.tabs.is_empty() {
            self.active = 0;
            self.dragged_model = None;
            self.status.clear();
        } else {
            self.active = (self.active - usize::from(index < self.active)).min(self.tabs.len() - 1);
            if return_to_scene && let Some(previous) = self.model_return {
                self.active = previous;
            }
        }
    }

    pub fn refresh(&mut self) -> Result<()> {
        self.browser.entries = files::scan(&self.root)?;
        self.browser.revision = self.browser.revision.wrapping_add(1);
        self.assets_changed = true;
        Ok(())
    }

    pub fn move_file(&mut self, old: &Path, new: &Path) -> Result<()> {
        files::move_entry(&self.root, old, new)?;
        for tab in &mut self.tabs {
            if let Some(path) = &mut tab.path {
                *path = files::mapped(path, old, new);
            }
            files::remap(&mut tab.document, old, new);
            for doc in tab
                .saved
                .iter_mut()
                .chain(&mut tab.undo)
                .chain(&mut tab.redo)
            {
                files::remap(doc, old, new);
            }
        }
        self.browser.remap(old, new);
        self.refresh()?;
        self.status = "Файл и ссылки обновлены".into();
        Ok(())
    }

    pub fn import(&mut self, source: &Path) -> Result<()> {
        let (doc, mut warnings) = import::copy_scene(source, &self.root)?;
        self.push(doc, None);
        self.refresh()?;
        if warnings.is_empty() {
            warnings.push("Сцена импортирована".into());
        }
        self.dialog = Some(Dialog::Report(warnings));
        Ok(())
    }

    pub fn toggle_play(&mut self) -> Result<()> {
        if self.play.is_some() {
            self.stop();
        } else {
            let (temporary, path) = self.preview_snapshot()?;
            let child = Command::new(&self.player)
                .arg("--scene")
                .arg(path)
                .arg("--asset-root")
                .arg(&self.root)
                .spawn()
                .with_context(|| {
                    format!(
                        "соберите или укажите astrae.exe ({})",
                        self.player.display()
                    )
                })?;
            self.play = Some((child, temporary));
        }
        Ok(())
    }

    pub(crate) fn preview_snapshot(&self) -> Result<(tempfile::TempDir, PathBuf)> {
        let doc = &self.active_scene().context("Сцена не открыта")?.document;
        let temporary = tempfile::tempdir()?;
        let path = temporary.path().join("preview.astrae.scene");
        doc.load(&self.root, &mut Assets::default())?;
        files::atomic_write(&path, &doc.bytes()?)?;
        Ok((temporary, path))
    }

    pub fn stop(&mut self) {
        if let Some((mut process, _)) = self.play.take()
            && process.try_wait().ok().flatten().is_none()
        {
            let _ = process.kill();
            let _ = process.wait();
        }
    }

    pub fn check_player(&mut self) {
        if let Some((child, _)) = &mut self.play
            && child.try_wait().ok().flatten().is_some()
        {
            self.play = None;
        }
    }

    pub fn report(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.status = format!("{error:#}");
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.stop();
    }
}
