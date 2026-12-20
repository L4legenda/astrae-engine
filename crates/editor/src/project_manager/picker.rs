//! Project paths are inspected on a worker. Opening a directory never opens
//! a project (which could write a manifest or a project guide).
#[cfg(test)]
#[path = "../../../../ai-tests/editor/project_picker.rs"]
mod tests;
mod view;

use super::{FormKind, Project, projects::Recents};
use crate::{project_manifest::FILE_NAME, theme::Icon};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

pub(super) enum Outcome {
    Pending,
    Cancel,
    Choose(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Manifest,
    Project,
    Folder,
}

struct Entry {
    name: String,
    path: PathBuf,
    kind: Kind,
}
struct Directory {
    path: PathBuf,
    entries: Vec<Entry>,
}

fn read(mut path: PathBuf, opening: bool, create: bool) -> std::io::Result<Directory> {
    if create {
        fs::create_dir(&path)?;
    }
    if opening && path.file_name().is_some_and(|n| n == FILE_NAME) && path.is_file() {
        path.pop();
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(&path)? {
        let item = item?;
        let child = item.path();
        let Ok(t) = item.file_type() else { continue };
        let kind = if t.is_dir() || (t.is_symlink() && child.is_dir()) {
            if opening && Project::available(&child) {
                Kind::Project
            } else {
                Kind::Folder
            }
        } else if opening && item.file_name() == FILE_NAME && t.is_file() {
            Kind::Manifest
        } else {
            continue;
        };
        entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            path: child,
            kind,
        });
    }
    entries.sort_by_cached_key(|e| (e.kind, e.name.to_lowercase()));
    Ok(Directory { path, entries })
}

struct Place {
    icon: Icon,
    title: String,
    path: PathBuf,
}

fn places(initial: &Path, recents: &Recents) -> Vec<Place> {
    let mut list = Vec::<Place>::new();
    let mut add = |icon, title: &str, path: PathBuf| {
        if !list.iter().any(|p| p.path == path) {
            list.push(Place {
                icon,
                title: title.to_owned(),
                path,
            });
        }
    };
    add(Icon::Box, "Проекты", initial.to_owned());
    if let Some(home) = std::env::home_dir() {
        add(Icon::Person, "Личная папка", home.clone());
        #[cfg(windows)]
        {
            use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr::null_mut};
            use windows_sys::Win32::UI::Shell::{
                CSIDL_DESKTOPDIRECTORY, CSIDL_PERSONAL, SHGetFolderPathW,
            };
            for (id, icon, label) in [
                (CSIDL_DESKTOPDIRECTORY, Icon::Monitor, "Рабочий стол"),
                (CSIDL_PERSONAL, Icon::File, "Документы"),
            ] {
                let mut path = [0u16; 260];
                // SAFETY: Shell receives a writable MAX_PATH buffer for the current user.
                if unsafe {
                    SHGetFolderPathW(null_mut(), id as i32, null_mut(), 0, path.as_mut_ptr())
                } == 0
                    && let Some(end) = path.iter().position(|c| *c == 0)
                {
                    add(icon, label, OsString::from_wide(&path[..end]).into());
                }
            }
        }
        #[cfg(not(windows))]
        for (name, title) in [("Desktop", "Рабочий стол"), ("Documents", "Документы")]
        {
            if home.join(name).is_dir() {
                add(Icon::Folder, title, home.join(name));
            }
        }
        if home.join("Downloads").is_dir() {
            add(Icon::Down, "Загрузки", home.join("Downloads"));
        }
    }
    #[cfg(windows)]
    {
        // SAFETY: no arguments. Reading the mask avoids probing sleeping disks.
        let drives = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        for (index, letter) in ('A'..='Z').enumerate() {
            if drives & (1 << index) != 0 {
                add(
                    Icon::Monitor,
                    &format!("Диск {letter}:"),
                    format!("{letter}:\\").into(),
                );
            }
        }
    }
    #[cfg(not(windows))]
    add(Icon::Monitor, "Файловая система", PathBuf::from("/"));
    for e in recents.entries.iter().filter(|e| e.favorite).take(8) {
        add(Icon::Star, &e.name, e.path.clone());
    }
    list
}

pub(super) struct Picker {
    opening: bool,
    places: Vec<Place>,
    dir: Directory,
    address: String,
    query: String,
    selected: Option<usize>,
    history: Vec<PathBuf>,
    loading: Option<Receiver<std::io::Result<Directory>>>,
    back: bool,
    error: Option<String>,
    creating: Option<String>,
    focus_name: bool,
    loaded: bool,
}

impl Picker {
    pub(super) fn new(kind: FormKind, value: &str, initial: &Path, recents: &Recents) -> Self {
        let start = if value.trim().is_empty() {
            initial.to_owned()
        } else {
            std::path::absolute(value.trim()).unwrap_or_else(|_| initial.to_owned())
        };
        let mut p = Self {
            opening: kind == FormKind::Open,
            places: places(initial, recents),
            dir: Directory {
                path: start.clone(),
                entries: Vec::new(),
            },
            address: String::new(),
            query: String::new(),
            selected: None,
            history: Vec::new(),
            loading: None,
            back: false,
            error: None,
            creating: None,
            focus_name: false,
            loaded: false,
        };
        p.load(start, false, false);
        p
    }

    fn load(&mut self, path: PathBuf, back: bool, create: bool) {
        self.back = back;
        self.error = None;
        self.creating = None;
        self.address = path.display().to_string();
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        let opening = self.opening;
        std::thread::spawn(move || {
            let _ = tx.send(read(path, opening, create));
        });
    }

    fn poll(&mut self) {
        let Some(rx) = &self.loading else { return };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err(std::io::Error::other("Не удалось прочитать папку"))
            }
            Ok(r) => r,
        };
        self.loading = None;
        match result {
            Err(e) => {
                self.error = Some(match e.kind() {
                    std::io::ErrorKind::NotFound => "Папка не найдена".into(),
                    std::io::ErrorKind::PermissionDenied => "Нет доступа к папке".into(),
                    std::io::ErrorKind::AlreadyExists => "Такое имя уже занято".into(),
                    _ => e.to_string(),
                });
                if e.kind() == std::io::ErrorKind::AlreadyExists && self.loaded {
                    self.creating = Path::new(&self.address)
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned());
                    self.focus_name = true;
                    self.address = self.dir.path.display().to_string();
                }
            }
            Ok(dir) => {
                if self.back {
                    self.history.pop();
                } else if self.loaded && self.dir.path != dir.path {
                    self.history.push(self.dir.path.clone());
                }
                self.selected = dir.entries.iter().position(|e| e.kind == Kind::Manifest);
                self.address = dir.path.display().to_string();
                self.dir = dir;
                self.loaded = true;
                self.query.clear();
            }
        }
    }

    fn create_folder(&mut self) {
        let Some(name) = &self.creating else { return };
        match Project::destination(&self.dir.path, name) {
            Ok(path) => self.load(path, false, true),
            Err(_) => {
                self.error = Some("Введите название одной папки без разделителей пути".into())
            }
        }
    }

    fn ready(&self) -> bool {
        self.loaded
            && self.loading.is_none()
            && self.creating.is_none()
            && self.address == self.dir.path.to_string_lossy()
    }

    fn choice(&self) -> Option<PathBuf> {
        if !self.ready() {
            return None;
        }
        if self.opening
            && self.selected.is_none()
            && !self
                .dir
                .entries
                .iter()
                .any(|e| e.kind == Kind::Manifest || e.name == "assets")
        {
            return None;
        }
        Some(
            self.selected
                .map_or(&self.dir.path, |i| &self.dir.entries[i].path)
                .clone(),
        )
    }
}
