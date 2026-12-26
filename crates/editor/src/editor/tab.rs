use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
};

use astrae_assets::{
    Camera,
    authoring::{Document, Node, native},
};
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
    pub(super) imported_from: Option<PathBuf>,
    pub(super) revision: Option<Revision>,
    pub selection: Selection,
    pub(crate) hair_highlight: Option<(u64, astrae_hair_ui::Highlight)>,
    pub reveal_in_tree: Option<Target>,
    pub folded: HashSet<u64>,
    pub camera_visible: bool,
    pub is_model: bool,
    pub(super) applied_environment: Option<super::environment::Applied>,
    pub free_view: Option<crate::navigation::CameraView>,
    saved: Option<Document>,
    undo: VecDeque<Document>,
    redo: Vec<Document>,
    next_id: u64,
    projected: bool,
    pub initial_camera: astrae_assets::Camera,
    pub scene_revision: u64,
    // Distinct from the narrower renderer cache key and the on-disk Revision.
    draft_revision: Cell<u64>,
    pub tree_revision: u64,
    pub fold_revision: u64,
    dirty: Cell<Option<bool>>,
}

impl Tab {
    pub(crate) fn hair_highlight(&self) -> Option<(u64, &astrae_hair_ui::Highlight)> {
        let (node, highlight) = self.hair_highlight.as_ref()?;
        (self.selected_node() == Some(*node)).then_some((*node, highlight))
    }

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
        let mut selection = Selection::default();
        let mut free_view = None;
        if document.is_character_scene()
            && let Some(actor) = document.nodes.iter().find(|n| n.parent.is_none())
        {
            selection.replace(Some(Target::Node(actor.id)));
            free_view = Some(crate::navigation::CameraView::character(
                actor.transform.translation.into(),
                actor.transform.scale,
            ));
        }
        Self {
            id,
            initial_camera: document.camera,
            document,
            path,
            imported_from: None,
            revision,
            selection,
            hair_highlight: None,
            reveal_in_tree: None,
            folded: HashSet::new(),
            camera_visible: true,
            is_model: false,
            applied_environment: None,
            free_view,
            saved,
            undo: VecDeque::new(),
            redo: Vec::new(),
            next_id,
            projected,
            scene_revision: 0,
            draft_revision: Cell::new(1),
            tree_revision: 0,
            fold_revision: 0,
            dirty: Cell::new(None),
        }
    }

    pub(crate) fn is_image(&self) -> bool {
        self.path
            .as_deref()
            .is_some_and(astrae_assets::files::is_image)
    }

    pub(crate) fn is_preview(&self) -> bool {
        self.is_model || self.is_image()
    }

    pub(crate) fn projected(&self) -> bool {
        self.projected
    }
    pub(crate) fn source_path(&self) -> Option<&Path> {
        self.path.as_deref().or(self.imported_from.as_deref())
    }
    pub(crate) fn check_disk(&self, root: &Path) -> anyhow::Result<()> {
        if let (Some(path), Some(revision)) = (&self.path, self.revision) {
            anyhow::ensure!(
                Revision::read(&root.join(path))? == revision,
                "Файл {} изменён вне редактора",
                path.display()
            );
        }
        Ok(())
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
        self.imported_from = None;
        self.revision = Some(revision);
        self.projected = false;
        self.mark_document_changed();
        self.dirty.set(Some(false));
    }

    pub(super) fn remap_assets(&mut self, old: &Path, new: &Path) {
        // A registry change can map an internal missing-file placeholder back
        // to a path that the document already holds. Keep its revision stable.
        let mut changed = false;
        if let Some(source) = &mut self.imported_from
            && source.starts_with(old)
        {
            *source = files::mapped(source, old, new);
            changed = true;
        }
        let preview = self.is_preview();
        if let Some(path) = &mut self.path
            && path.starts_with(old)
        {
            *path = files::mapped(path, old, new);
            changed = true;
            if preview {
                let name = if self.is_model {
                    path.file_stem()
                } else {
                    path.file_name()
                };
                if let Some(name) = name {
                    self.document.name = name.to_string_lossy().into_owned();
                    if self.is_model
                        && let Some(node) = self.document.nodes.first_mut()
                    {
                        node.name.clone_from(&self.document.name);
                    }
                }
            }
        }
        changed |= files::remap(&mut self.document, old, new);
        for doc in self
            .saved
            .iter_mut()
            .chain(&mut self.undo)
            .chain(&mut self.redo)
        {
            changed |= files::remap(doc, old, new);
        }
        if changed {
            self.mark_scene_changed();
        }
    }

    #[cfg(test)]
    pub(crate) fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn dirty(&self) -> bool {
        !self.is_preview()
            && self.saved.as_ref().is_none_or(|saved| {
                let current = &self.document;
                // Undo keeps the source metadata for restoring opaque native entities.
                // Saving can replace that metadata without changing the editable content.
                current.version != saved.version
                    || current.name != saved.name
                    || current.camera != saved.camera
                    || current.play_camera != saved.play_camera
                    || current.light != saved.light
                    || current.environment != saved.environment
                    || current.nodes != saved.nodes
                    || match (&current.native, &saved.native) {
                        (Some(a), Some(b)) => {
                            !a.same_instance_overrides(b) || !a.same_inspector_settings(b)
                        }
                        (Some(source), None) | (None, Some(source)) => source.has_instances(),
                        (None, None) => false,
                    }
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
        self.draft_revision
            .set(self.draft_revision.get().wrapping_add(1));
        self.dirty.set(None);
    }

    pub fn draft_revision(&self) -> u64 {
        self.draft_revision.get()
    }

    pub fn has_history(&self, redo: bool) -> bool {
        if redo {
            !self.redo.is_empty()
        } else {
            !self.undo.is_empty()
        }
    }

    /// Batch operations use the same tab editing methods, with a private history.
    pub(crate) fn staged(&self) -> Self {
        let mut tab = Self::new(self.id, self.document.clone(), None, None);
        tab.next_id = self.next_id;
        tab.selection = self.selection.clone();
        tab
    }
    pub(crate) fn commit_staged(&mut self, staged: Self) {
        if staged.document == self.document {
            return;
        }
        self.next_id = self.next_id.max(staged.next_id);
        self.selection = staged.selection;
        let before = self.install_document(staged.document);
        self.reveal_in_tree = self.selection.active();
        self.checkpoint(before);
    }
    pub(crate) fn clear_staging_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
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

    pub(crate) fn changed_since(&mut self, before: &Document) {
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
        // A hair curve changes the F5 snapshot and undo history, but neither
        // the static viewport nor the rig used to place inspector markers.
        let different = |(a, b): (&Node, &Node)| {
            if a == b {
                return false;
            }
            let (Some(actor), Some(previous)) = (&a.character, &b.character) else {
                return true;
            };
            if actor.hair == previous.hair || !actor.hair.same_rig(&previous.hair) {
                return true;
            }
            let mut comparison = b.clone();
            comparison
                .character
                .as_mut()
                .unwrap()
                .hair
                .clone_from(&actor.hair);
            &comparison != a
        };
        if current.len() != old.len()
            || current.iter().zip(old).any(different)
            || self.document.native != before.native
            || self.document.environment != before.environment
        {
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
    pub(super) fn insert_model(
        &mut self,
        root: &Path,
        path: PathBuf,
        position: Vec3,
    ) -> anyhow::Result<()> {
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut node = Node::new(self.next_id, name, Some(path));
        node.transform.translation = position.into();
        // Only install the node and its undo entry once all references resolve.
        let mut document = self.document.clone();
        document.nodes.push(node);
        document.bind_assets(root)?;
        self.replace_scene(document, self.next_id);
        Ok(())
    }

    pub fn insert(&mut self, name: String, mesh: Option<PathBuf>, position: Vec3) {
        let mut node = Node::new(self.next_id, name, mesh);
        node.transform.translation = position.into();
        let before = self.document.clone();
        self.insert_node(node);
        self.checkpoint(before);
    }

    pub fn insert_light(
        &mut self,
        name: String,
        kind: astrae_assets::lighting::LightKind,
        position: Vec3,
    ) {
        let mut node = Node::new(self.next_id, name, None);
        node.transform.translation = position.into();
        node.light = Some(astrae_assets::lighting::SceneLight::new(kind));
        let before = self.document.clone();
        self.insert_node(node);
        self.checkpoint(before);
    }

    pub fn insert_camera(&mut self, camera: Camera) {
        let id = self.next_id;
        let mut node = Node::new(id, format!("Камера {id}"), None);
        node.camera = Some(camera.into());
        let before = self.document.clone();
        self.insert_node(node);
        self.document.set_node_camera_pose(id, camera);
        self.checkpoint(before);
    }

    fn insert_node(&mut self, node: Node) {
        self.next_id += 1;
        let target = Target::Node(node.id);
        self.document.nodes.push(node);
        self.selection.replace(Some(target));
        self.reveal_in_tree = Some(target);
    }

    pub fn selected_camera(&self) -> Option<(Target, Camera)> {
        let target = self.selection.active()?;
        let camera = match target {
            Target::Camera => self.document.camera,
            Target::Node(id) => self.document.camera_for_node(id)?,
            Target::Environment => return None,
        };
        Some((target, camera))
    }

    pub fn write_camera(&mut self, target: Target, camera: Camera) {
        match target {
            Target::Camera => self.document.camera = camera,
            Target::Node(id) => {
                self.document.set_node_camera_pose(id, camera);
            }
            Target::Environment => {}
        }
    }
    pub(crate) fn replace_scene(&mut self, document: Document, selected: u64) {
        let before = self.install_document(document);
        self.selection.replace(Some(Target::Node(selected)));
        self.selection.prune(&self.document);
        self.reveal_in_tree = self.selection.active();
        self.checkpoint(before);
    }

    pub(crate) fn replace_with_copies(&mut self, document: Document, copies: &HashMap<u64, u64>) {
        let before = self.install_document(document);
        self.selection.remap(copies);
        self.reveal_in_tree = self.selection.active();
        self.checkpoint(before);
    }

    fn install_document(&mut self, document: Document) -> Document {
        self.next_id = self
            .next_id
            .max(document.nodes.iter().map(|node| node.id).max().unwrap_or(0) + 1);
        self.selection.prune(&document);
        std::mem::replace(&mut self.document, document)
    }

    pub(super) fn refresh_instances(&mut self, root: &Path) -> anyhow::Result<()> {
        let Some(document) = native::refresh_instances(&self.document, root)? else {
            return Ok(());
        };
        let saved = if self.dirty() {
            self.saved
                .as_ref()
                .map(|saved| native::refresh_instances(saved, root))
                .transpose()?
                .flatten()
        } else {
            Some(document.clone())
        };
        if let Some(saved) = saved {
            self.saved = Some(saved);
        }
        self.install_document(document);
        self.mark_scene_changed();
        Ok(())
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
        if self
            .document
            .play_camera
            .is_some_and(|id| removed.contains(&id))
        {
            self.document.play_camera = None;
        }
        self.selection.prune(&self.document);
        let folded = self.folded.len();
        self.folded.retain(|id| !removed.contains(id));
        if self.folded.len() != folded {
            self.fold_revision = self.fold_revision.wrapping_add(1);
        }
        self.checkpoint(before);
    }
}
