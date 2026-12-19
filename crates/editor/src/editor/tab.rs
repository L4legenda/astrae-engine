use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
};

use astrae_assets::authoring::{Document, Node, native};
use bevy_scene_format::Revision;
use glam::Vec3;

use crate::{
    files,
    selection::{Selection, Target, branch_ids},
};

pub struct Tab {
    pub id: u64,
    pub document: Document,
    pub path: Option<PathBuf>,
    pub(super) revision: Option<Revision>,
    pub selection: Selection,
    pub reveal_in_tree: Option<Target>,
    pub folded: HashSet<u64>,
    pub camera_visible: bool,
    pub is_model: bool,
    saved: Option<Document>,
    undo: VecDeque<Document>,
    redo: Vec<Document>,
    next_id: u64,
    projected: bool,
    pub initial_camera: astrae_assets::Camera,
    pub scene_revision: u64,
    pub tree_revision: u64,
    pub fold_revision: u64,
    dirty: Cell<Option<bool>>,
}

impl Tab {
    pub(super) fn new(
        id: u64,
        document: Document,
        path: Option<PathBuf>,
        revision: Option<Revision>,
    ) -> Self {
        let saved = path.as_ref().map(|_| document.clone());
        let next_id = document.nodes.iter().map(|node| node.id).max().unwrap_or(0) + 1;
        let projected = path.as_deref().is_some_and(|path| {
            native::is_packed(path) || (native::is_source(path) && document.native.is_none())
        });
        Self {
            id,
            initial_camera: document.camera,
            document,
            path,
            revision,
            selection: Selection::default(),
            reveal_in_tree: None,
            folded: HashSet::new(),
            camera_visible: true,
            is_model: false,
            saved,
            undo: VecDeque::new(),
            redo: Vec::new(),
            next_id,
            projected,
            scene_revision: 0,
            tree_revision: 0,
            fold_revision: 0,
            dirty: Cell::new(None),
        }
    }

    pub(super) fn projected(&self) -> bool {
        self.projected
    }

    pub(super) fn saved_source(&self) -> Option<&native::Source> {
        self.saved
            .as_ref()
            .filter(|_| !self.projected)?
            .native
            .as_ref()
    }

    pub(super) fn mark_saved(
        &mut self,
        path: PathBuf,
        source: Option<native::Source>,
        revision: Revision,
    ) {
        if let Some(source) = source {
            self.document.native = Some(source);
            self.mark_scene_changed();
        }
        self.saved = Some(self.document.clone());
        self.path = Some(path);
        self.revision = Some(revision);
        self.projected = false;
        self.dirty.set(Some(false));
    }

    pub(super) fn remap_assets(&mut self, old: &Path, new: &Path) {
        if let Some(path) = &mut self.path {
            *path = files::mapped(path, old, new);
        }
        files::remap(&mut self.document, old, new);
        for doc in self
            .saved
            .iter_mut()
            .chain(&mut self.undo)
            .chain(&mut self.redo)
        {
            files::remap(doc, old, new);
        }
        self.mark_scene_changed();
    }

    #[cfg(test)]
    pub(crate) fn undo_len(&self) -> usize {
        self.undo.len()
    }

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

    pub fn dirty_for_display(&self) -> bool {
        if let Some(dirty) = self.dirty.get() {
            return dirty;
        }
        let dirty = self.dirty();
        self.dirty.set(Some(dirty));
        dirty
    }

    pub fn mark_document_changed(&self) {
        self.dirty.set(None);
    }

    pub fn mark_scene_changed(&mut self) {
        self.scene_revision = self.scene_revision.wrapping_add(1);
        self.mark_document_changed();
    }

    pub fn toggle_fold(&mut self, id: u64) {
        if !self.folded.remove(&id) {
            self.folded.insert(id);
        }
        self.fold_revision = self.fold_revision.wrapping_add(1);
    }

    pub fn unfold(&mut self, id: u64) {
        if self.folded.remove(&id) {
            self.fold_revision = self.fold_revision.wrapping_add(1);
        }
    }

    fn changed_since(&mut self, before: &Document) {
        let current = &self.document.nodes;
        let old = &before.nodes;
        if current.len() != old.len()
            || current
                .iter()
                .zip(old)
                .any(|(a, b)| (a.id, a.parent, a.visible) != (b.id, b.parent, b.visible))
        {
            self.tree_revision = self.tree_revision.wrapping_add(1);
        }
        if current != old || self.document.native != before.native {
            self.mark_scene_changed();
        } else {
            self.mark_document_changed();
        }
    }

    pub fn cancel_edit(&mut self, before: Document) {
        let edited = std::mem::replace(&mut self.document, before);
        self.changed_since(&edited);
    }

    pub fn checkpoint(&mut self, before: Document) {
        if self.document == before {
            return;
        }
        self.changed_since(&before);
        if self.undo.len() == 100 {
            self.undo.pop_front();
        }
        self.undo.push_back(before);
        self.redo.clear();
    }
    pub fn undo(&mut self) {
        if let Some(doc) = self.undo.pop_back() {
            let before = std::mem::replace(&mut self.document, doc);
            self.changed_since(&before);
            self.redo.push(before);
            self.selection.prune(&self.document);
        }
    }
    pub fn redo(&mut self) {
        if let Some(doc) = self.redo.pop() {
            let before = std::mem::replace(&mut self.document, doc);
            self.changed_since(&before);
            self.undo.push_back(before);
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
        let folded = self.folded.len();
        self.folded.retain(|id| !removed.contains(id));
        if self.folded.len() != folded {
            self.fold_revision = self.fold_revision.wrapping_add(1);
        }
        self.checkpoint(before);
    }
}
