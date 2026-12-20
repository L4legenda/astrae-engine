use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use anyhow::Result;

use crate::{
    files::{self, Entry},
    project_manifest::CatalogItem,
};

#[derive(Clone, Default, PartialEq, serde::Deserialize)]
pub(crate) struct Description {
    #[serde(default, alias = "title")]
    pub name: String,
    #[serde(default)]
    pub portraits: Vec<astrae_dialogue::Portrait>,
}

pub struct Browser {
    pub visible: bool,
    pub missing: Vec<(String, PathBuf)>,
    pub folder: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    pub catalog: Vec<CatalogItem>,
    pub(crate) descriptions: HashMap<PathBuf, Description>,
    live: HashMap<PathBuf, Description>,
    pub query: String,
    pub selected: Option<PathBuf>,
    pub(crate) scroll_to_selection: bool,
    pub bounds: egui::Rect,
    pub expanded: HashSet<PathBuf>,
    pub revision: u64,
    pub catalog_revision: u64,
}

fn missing(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(index) = astrae_assets::registry::index(root) else {
        return vec![];
    };
    let mut result: Vec<_> = index
        .missing()
        .map(|(uid, path)| (uid.to_owned(), PathBuf::from(path)))
        .collect();
    result.sort_by(|a, b| a.1.cmp(&b.1));
    result
}

impl Browser {
    pub fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            visible: false,
            missing: missing(root),
            folder: PathBuf::new(),
            back: Vec::new(),
            forward: Vec::new(),
            entries: files::scan(root)?,
            catalog: Vec::new(),
            descriptions: Default::default(),
            live: Default::default(),
            query: String::new(),
            selected: None,
            scroll_to_selection: false,
            bounds: egui::Rect::NOTHING,
            expanded: HashSet::new(),
            revision: 0,
            catalog_revision: 0,
        })
    }
    pub(crate) fn under_pointer(&self, ctx: &egui::Context) -> bool {
        self.visible
            && ctx
                .pointer_hover_pos()
                .is_some_and(|p| self.bounds.contains(p))
    }

    pub(crate) fn update_missing(&mut self, root: &Path) {
        self.missing = missing(root);
    }

    pub(crate) fn describe(&self, path: &Path) -> Option<&Description> {
        self.live.get(path).or_else(|| self.descriptions.get(path))
    }

    pub(crate) fn sync_live(
        &mut self,
        tabs: &[super::Tab],
        stories: &[super::narrative::StoryTab],
    ) {
        let mut live = HashMap::new();
        for tab in tabs.iter().filter(|t| !t.is_preview()) {
            if let Some(path) = tab.source_path() {
                live.insert(
                    path.to_owned(),
                    Description {
                        name: tab.document.name.clone(),
                        ..Default::default()
                    },
                );
            }
        }
        for tab in stories {
            let portraits = match &tab.content {
                astrae_dialogue::Content::Character(c) => {
                    c.portraits.first().cloned().into_iter().collect()
                }
                _ => vec![],
            };
            live.insert(
                tab.path.clone(),
                Description {
                    name: tab.content.title().into(),
                    portraits,
                },
            );
        }
        if self.live != live {
            self.live = live;
            self.catalog_revision = self.catalog_revision.wrapping_add(1);
        }
    }

    pub fn catalog_item(&self, path: &Path) -> Option<&CatalogItem> {
        self.catalog.iter().find(|item| item.asset == path)
    }

    pub(super) fn replace_catalog(&mut self, catalog: Vec<CatalogItem>) {
        if self.catalog != catalog {
            self.catalog = catalog;
            self.catalog_revision = self.catalog_revision.wrapping_add(1);
        }
    }

    pub(super) fn update_file(&mut self, path: PathBuf, bytes: Option<u64>) {
        let entry = Entry {
            path,
            directory: false,
            bytes: bytes.unwrap_or_default(),
        };
        match (
            self.entries.binary_search_by(|item| item.order(&entry)),
            bytes,
        ) {
            (Ok(index), None) => {
                self.entries.remove(index);
            }
            (Ok(index), Some(_)) => self.entries[index] = entry,
            (Err(index), Some(_)) => self.entries.insert(index, entry),
            (Err(_), None) => return,
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn focus_file(&mut self, path: PathBuf) {
        self.selected = Some(path);
        self.scroll_to_selection = true;
    }

    pub(crate) fn reveal(&mut self, path: PathBuf) {
        self.enter(path.parent().unwrap_or(Path::new("")).to_owned());
        self.focus_file(path);
        self.visible = true;
    }

    pub fn enter(&mut self, path: PathBuf) {
        self.expanded.extend(
            path.ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_owned),
        );
        self.query.clear();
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
            self.query.clear();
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
            self.query.clear();
            self.back.push(std::mem::replace(&mut self.folder, path));
            self.selected = None;
        }
    }
    pub(super) fn replace_entries(&mut self, entries: Vec<Entry>) {
        self.entries = entries;
        self.revision = self.revision.wrapping_add(1);
        let dirs: HashSet<_> = self
            .entries
            .iter()
            .filter(|e| e.directory)
            .map(|e| e.path.as_path())
            .chain(std::iter::once(Path::new("")))
            .collect();
        self.expanded.retain(|p| dirs.contains(p.as_path()));
        self.back.retain(|p| dirs.contains(p.as_path()));
        self.forward.retain(|p| dirs.contains(p.as_path()));
        while !dirs.contains(self.folder.as_path()) && self.folder.pop() {
            self.query.clear();
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|p| !self.entries.iter().any(|e| e.path == *p))
        {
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
