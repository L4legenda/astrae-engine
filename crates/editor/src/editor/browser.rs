use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use anyhow::Result;

use crate::{
    files::{self, Entry},
    project_manifest::CatalogItem,
};

pub struct Browser {
    pub visible: bool,
    pub folder: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    pub catalog: Vec<CatalogItem>,
    pub query: String,
    pub selected: Option<PathBuf>,
    pub hovered: Option<PathBuf>,
    pub hovered_inside: bool,
    pub expanded: HashSet<PathBuf>,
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
            catalog: Vec::new(),
            query: String::new(),
            selected: None,
            hovered: None,
            hovered_inside: false,
            expanded: HashSet::new(),
            revision: 0,
        })
    }
    pub fn catalog_item(&self, path: &Path) -> Option<&CatalogItem> {
        self.catalog.iter().find(|item| item.asset == path)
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
