mod controls;
mod form;
mod native;
mod projects;
mod screen;
mod starter;
pub mod window;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
};

use anyhow::{Result, ensure};
use projects::{Recents, Sort};

pub(crate) use native::reveal as reveal_folder;
pub use projects::{Project, Store};

pub(crate) fn reveal_asset(root: &Path, relative: &Path) -> Result<()> {
    if relative.as_os_str().is_empty() {
        return native::reveal(root);
    }
    let path = astrae_assets::authoring::resolve_asset(root, relative)?;
    native::reveal(&path)
}

pub enum Action {
    CreateForm,
    OpenForm,
    Browse { project_file: bool },
    Submit,
    Dismiss,
    Open(PathBuf),
    Select(PathBuf),
    Favorite(PathBuf),
    Forget(PathBuf),
    Reveal(PathBuf),
    Sort(Sort),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormKind {
    Create,
    Open,
}

struct Form {
    kind: FormKind,
    name: String,
    path: String,
    focus: bool,
    opened_at: Option<f64>,
    starter: bool,
    subfolder: bool,
    picker: Option<Receiver<Result<Option<PathBuf>>>>,
    error: Option<String>,
}

pub struct Manager {
    store: Option<Store>,
    recents: Recents,
    missing: HashSet<PathBuf>,
    query: String,
    selected: Option<PathBuf>,
    form: Option<Form>,
    warning: Option<String>,
    error: Option<String>,
    logo: Option<egui::TextureHandle>,
    drag_rect: egui::Rect,
    initial_parent: PathBuf,
}

impl Manager {
    pub fn new(initial_parent: PathBuf) -> Self {
        let (store, recents, warning) = match Store::local() {
            Ok(store) => match store.read() {
                Ok(recents) => (Some(store), recents, None),
                Err(error) => (Some(store), Recents::default(), Some(format!("{error:#}"))),
            },
            Err(error) => (None, Recents::default(), Some(format!("{error:#}"))),
        };
        let mut manager = Self {
            store,
            recents,
            missing: HashSet::new(),
            warning,
            initial_parent: std::env::home_dir()
                .map(|p| p.join("Projects"))
                .filter(|p| p.is_dir())
                .unwrap_or(initial_parent),
            query: String::new(),
            selected: None,
            form: None,
            error: None,
            logo: None,
            drag_rect: egui::Rect::NOTHING,
        };
        manager.refresh_status();
        manager
    }

    pub fn can_drag_window(&self, point: egui::Pos2) -> bool {
        self.form.is_none() && self.drag_rect.contains(point)
    }

    pub fn refresh_status(&mut self) {
        self.missing = self
            .recents
            .entries
            .iter()
            .filter(|entry| !Project::available(&entry.path))
            .map(|entry| entry.path.clone())
            .collect();
    }

    pub fn handle(&mut self, action: Action) -> Result<Option<Project>> {
        self.error = None;
        match action {
            Action::CreateForm | Action::OpenForm => {
                let kind = if matches!(action, Action::CreateForm) {
                    FormKind::Create
                } else {
                    FormKind::Open
                };
                let path = if kind == FormKind::Create {
                    self.initial_parent.display().to_string()
                } else {
                    String::new()
                };
                self.form = Some(Form {
                    kind,
                    name: if kind == FormKind::Create {
                        "Новый проект".into()
                    } else {
                        String::new()
                    },
                    path,
                    focus: true,
                    opened_at: None,
                    starter: true,
                    subfolder: true,
                    picker: None,
                    error: None,
                });
            }
            Action::Dismiss => self.form = None,
            Action::Browse { project_file } => {
                if let Some(form) = &mut self.form
                    && form.picker.is_none()
                {
                    let (send, receive) = mpsc::channel();
                    let title = if form.kind == FormKind::Create {
                        "Astrae Editor — родительская папка"
                    } else if project_file {
                        "Astrae Editor — файл проекта"
                    } else {
                        "Astrae Editor — папка проекта"
                    };
                    std::thread::spawn(move || {
                        let _ = send.send(native::choose_path(title, project_file));
                    });
                    form.picker = Some(receive);
                }
            }
            Action::Submit => {
                if let Some(form) = &self.form {
                    ensure!(form.picker.is_none(), "Завершите выбор пути");
                    ensure!(!form.path.trim().is_empty(), "Укажите путь");
                    let raw_path = Path::new(&form.path);
                    let path = if raw_path.exists() {
                        raw_path
                    } else {
                        Path::new(form.path.trim())
                    };
                    let project = if form.kind == FormKind::Create {
                        Project::create(path, &form.name, form.subfolder, form.starter)?
                    } else {
                        Project::open(path)?
                    };
                    return Ok(Some(project));
                }
            }
            Action::Open(path) => {
                let project = Project::open(&path);
                if project.is_err() && !Project::available(&path) {
                    self.missing.insert(path);
                }
                return project.map(Some);
            }
            Action::Select(path) => self.selected = Some(path),
            Action::Favorite(path) => {
                let favorite = !self
                    .recents
                    .entries
                    .iter()
                    .any(|entry| entry.path == path && entry.favorite);
                self.edit_recents(|list| {
                    if let Some(entry) = list.entries.iter_mut().find(|entry| entry.path == path) {
                        entry.favorite = favorite;
                    }
                });
            }
            Action::Forget(path) => {
                self.edit_recents(|list| list.entries.retain(|entry| entry.path != path));
                if self.selected.as_ref() == Some(&path) {
                    self.selected = None;
                }
            }
            Action::Reveal(path) => native::reveal(&path)?,
            Action::Sort(sort) => self.edit_recents(|list| list.sort = sort),
            Action::Quit => {}
        }
        Ok(None)
    }

    fn edit_recents(&mut self, edit: impl Fn(&mut Recents)) {
        if let Some(store) = &self.store {
            match store.update(&edit) {
                Ok(list) => {
                    self.recents = list;
                    self.refresh_status();
                    self.warning = None;
                    return;
                }
                Err(error) => self.warning = Some(format!("{error:#}")),
            }
        }
        edit(&mut self.recents);
    }

    pub fn remember(&self, project: &Project) -> Option<String> {
        match &self.store {
            Some(store) => store
                .remember(project)
                .err()
                .map(|error| format!("{error:#}")),
            None => self.warning.clone(),
        }
    }

    pub fn report(&mut self, error: anyhow::Error) {
        let message = format!("{error:#}");
        if let Some(form) = &mut self.form {
            form.error = Some(message);
        } else {
            self.error = Some(message);
        }
    }

    fn poll_picker(&mut self) {
        let Some(form) = &mut self.form else { return };
        let Some(picker) = &form.picker else { return };
        let result = match picker.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("Не удалось получить выбранную папку"))
            }
        };
        form.picker = None;
        match result {
            Ok(Some(path)) => {
                form.path = path.to_string_lossy().into_owned();
                form.error = None;
            }
            Ok(None) => {}
            Err(error) => form.error = Some(format!("{error:#}")),
        }
    }
}
