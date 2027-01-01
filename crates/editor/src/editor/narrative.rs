//! Narrative documents share the editor's tab ids, close queue and project file journal.
use super::{CloseRequest, Dialog, Editor, Manifest, files, transfer};
use crate::documents::{Content, DocumentKind};
use anyhow::{Context, Result, ensure};
use astrae_dialogue::{
    NodeKind,
    conditions::{Catalog, Value},
    runtime::{DialogueAction, DialogueState},
};
use bevy_scene_format::Revision;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(crate) mod catalog;
pub(crate) mod dataset;
pub(crate) mod text;

pub fn card_height(n: &astrae_dialogue::DialogueNode) -> f32 {
    match n.kind {
        NodeKind::Start => 162. + 56. * n.choices.len().saturating_sub(1) as f32,
        NodeKind::Line => 352. + 56. * n.answers().len() as f32,
        NodeKind::End => 230.,
        NodeKind::Jump => 170.,
    }
}
/// Only one workspace overlay can own input at a time. Its state is local to
/// this tab and never participates in serialization or document history.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Popup {
    Speaker(u32),
    Portrait(u32),
    Dialogue(u32),
    Condition(u32, Option<usize>),
    Targets,
    Find,
    Issues,
    Image(Option<usize>),
    DataField(Option<usize>),
    DataAsset(usize),
}

// A playable line and an End node can both lack an outgoing edge. Keep a
// small index of the source documents for the editor's preview captions.
struct PreviewSource {
    title: String,
    endings: std::collections::HashSet<u32>,
}
impl From<&astrae_dialogue::Dialogue> for PreviewSource {
    fn from(d: &astrae_dialogue::Dialogue) -> Self {
        Self {
            title: d.title.clone(),
            endings: d
                .nodes
                .iter()
                .filter(|n| n.kind == NodeKind::End)
                .map(|n| n.id)
                .collect(),
        }
    }
}

#[derive(Default)]
pub struct Preview {
    pub player: DialogueState,
    pub locale: astrae_assets::localization::Locale,
    pub character: Option<astrae_dialogue::Character>,
    pub issue: Option<String>,
    /// Incomplete numeric input belongs to a single preview run.
    pub test_inputs: BTreeMap<u64, String>,
    sources: BTreeMap<String, PreviewSource>,
}

impl Preview {
    pub fn current_source(&self) -> Option<(&str, bool)> {
        let (path, id) = self.player.current_line()?.source.as_ref()?;
        let source = self.sources.get(path)?;
        Some((&source.title, source.endings.contains(id)))
    }
}

/// Graph-only presentation and interaction state. Never saved in document history.
pub struct GraphState {
    /// Recenter at a readable zoom on the next layout.
    pub focus_node: Option<(u32, Option<usize>)>,
    pub zoom: f32,
    pub pan: egui::Vec2,
    /// None for manual zoom/pan, Some(ZERO) to request a new fit.
    pub fitted_size: Option<egui::Vec2>,
    pub link: Option<(u32, usize)>,
    pub preview: Option<Preview>,
    pub(crate) text_edit: Option<text::Session>,
}

impl Default for GraphState {
    fn default() -> Self {
        Self {
            focus_node: None,
            zoom: 1.,
            pan: egui::vec2(24., 24.),
            fitted_size: Some(egui::Vec2::ZERO),
            link: None,
            preview: None,
            text_edit: None,
        }
    }
}

pub struct StoryTab {
    pub(crate) data: dataset::State,
    pub id: u64,
    pub draft_revision: u64,
    pub path: PathBuf,
    pub revision: Revision,
    pub content: Content,
    saved: Content,
    undo: Vec<Content>,
    redo: Vec<Content>,
    last_edit: Option<(egui::Id, f64)>,
    pub selected: u32,
    pub graph: GraphState,
    pub(crate) popup: Option<Popup>,
}

impl StoryTab {
    pub(crate) fn title_changed(&self) -> bool {
        self.content.title().trim() != self.saved.title().trim()
    }
    pub fn zoom_at(&mut self, pivot: egui::Vec2, zoom: f32) {
        let next = zoom.clamp(self.graph.zoom.min(0.05), 1.5);
        if next != self.graph.zoom {
            self.graph.fitted_size = None;
            self.graph.pan += (pivot - self.graph.pan) * (1. - next / self.graph.zoom);
            self.graph.zoom = next;
        }
    }

    pub(crate) fn apply_text(&mut self, session: text::Session) {
        if !session.dirty() {
            return;
        }
        self.checkpoint();
        if let Content::Dialogue(doc) = &mut self.content
            && let Some(node) = doc.node_mut(session.node)
        {
            node.text = session.draft.text;
            node.text_format = session.draft.format;
            node.text_spans = session.draft.spans;
            self.popup = None;
        }
    }
    pub fn dirty(&self) -> bool {
        self.content != self.saved
    }
    pub fn checkpoint(&mut self) {
        self.draft_revision = self.draft_revision.wrapping_add(1);
        self.last_edit = None;
        self.undo.push(self.content.clone());
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.graph.preview = None;
    }
    pub fn edit(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|m| m.focused()).or_else(|| ctx.dragged_id());
        let now = ctx.input(|i| i.time);
        if !self
            .last_edit
            .is_some_and(|(id, time)| Some(id) == focused && now - time < 1.0)
        {
            self.checkpoint();
        }
        // Coalescing Ctrl+Z entries must not hide changes from a concurrent editor client.
        self.draft_revision = self.draft_revision.wrapping_add(1);
        self.last_edit = focused.map(|id| (id, now));
        self.graph.preview = None;
    }
    pub fn has_history(&self, redo: bool) -> bool {
        if redo {
            !self.redo.is_empty()
        } else {
            !self.undo.is_empty()
        }
    }

    pub fn history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(doc) = from.pop() {
            self.draft_revision = self.draft_revision.wrapping_add(1);
            to.push(std::mem::replace(&mut self.content, doc));
            if let Content::Dataset(data) = &self.content {
                self.selected = self
                    .selected
                    .min(data.records.len().saturating_sub(1) as u32);
                self.data.reveal = true;
            }
            if let Content::Dialogue(d) = &self.content
                && d.node(self.selected).is_none()
            {
                self.selected = d
                    .nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Start)
                    .unwrap()
                    .id;
            }
            self.graph.link = None;
            self.popup = None;
            self.graph.preview = None;
            self.last_edit = None;
        }
    }
    pub fn add(&mut self, kind: NodeKind, position: Option<[f32; 2]>) {
        if !matches!(&self.content,Content::Dialogue(d) if d.nodes.len()<2000) {
            return;
        }
        self.checkpoint();
        let Content::Dialogue(d) = &mut self.content else {
            return;
        };
        let (from, mut port) = self
            .graph
            .link
            .take()
            .map_or((self.selected, None), |(id, p)| (id, Some(p)));
        if port.is_none()
            && kind == NodeKind::Jump
            && position.is_none()
            && let Some(n) = d.node(from)
        {
            port = if n.has_direct_output() {
                (!n.output_connected(0)).then_some(0)
            } else {
                n.choices.iter().position(|choice| !choice.connected())
            };
        }
        self.selected = d.add_from(kind, from, port);
        if position.is_none()
            && let Some(source) = d.node(from)
        {
            let mut pos = [source.position[0] + 440., source.position[1]];
            let h = card_height(d.node(self.selected).unwrap());
            for _ in 0..d.nodes.len() {
                let Some(hit) = d.nodes.iter().find(|n| {
                    n.id != self.selected
                        && (n.position[0] - pos[0]).abs() < 380.
                        && n.position[1] < pos[1] + h + 20.
                        && n.position[1] + card_height(n) + 20. > pos[1]
                }) else {
                    break;
                };
                pos[1] = hit.position[1] + card_height(hit) + 48.;
            }
            d.node_mut(self.selected).unwrap().position = pos;
        }
        if let Some(pos) = position {
            d.node_mut(self.selected).unwrap().position = pos;
        }
    }
    pub fn delete_node(&mut self) {
        if let Content::Dialogue(d) = &self.content
            && d.node(self.selected)
                .is_some_and(|n| n.kind != NodeKind::Start)
        {
            self.checkpoint();
            if let Content::Dialogue(d) = &mut self.content {
                d.delete(self.selected);
                self.selected = d
                    .nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Start)
                    .unwrap()
                    .id;
                self.graph.link = None;
            }
        }
    }
}

#[derive(Default)]
pub struct Workspace {
    pub tabs: Vec<StoryTab>,
    pub active: Option<u64>,
    pub catalog: Catalog,
    pub tests: BTreeMap<u64, Value>,
    pub show_variables: bool,
    pub images: crate::thumbnails::Thumbnails,
    pub people: std::collections::HashMap<PathBuf, Option<astrae_dialogue::Character>>,
    pub assets_revision: u64,
    pub catalog_revision: Option<Revision>,
}

impl Workspace {
    pub fn get(&self, id: u64) -> Option<&StoryTab> {
        self.tabs.iter().find(|t| t.id == id)
    }
    pub fn current(&self) -> Option<&StoryTab> {
        self.get(self.active?)
    }
    pub fn current_mut(&mut self) -> Option<&mut StoryTab> {
        let id = self.active?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    pub fn close(&mut self, id: u64) {
        if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
            self.tabs.remove(index);
            if self.active == Some(id) {
                self.active = self
                    .tabs
                    .get(index.min(self.tabs.len().saturating_sub(1)))
                    .map(|t| t.id);
            }
        }
    }
    pub fn remap(&mut self, root: &Path, old: &Path, new: &Path) {
        self.remap_paths(old, new);
        for tab in &mut self.tabs {
            if let Ok(rev) = Revision::read(&root.join(&tab.path)) {
                tab.revision = rev;
            }
        }
    }
    pub(super) fn remap_paths(&mut self, old: &Path, new: &Path) {
        for tab in &mut self.tabs {
            let mut changed = tab.path.starts_with(old);
            if changed {
                tab.path = files::mapped(&tab.path, old, new);
            }
            for doc in [&mut tab.content, &mut tab.saved]
                .into_iter()
                .chain(&mut tab.undo)
                .chain(&mut tab.redo)
            {
                changed |= doc.remap(old, new);
            }
            if changed {
                tab.draft_revision = tab.draft_revision.wrapping_add(1);
                tab.graph.preview = None;
            }
        }
    }
}
impl Editor {
    #[cfg(test)]
    pub fn create_story(&mut self, character: bool) -> Result<()> {
        self.create_story_in(
            self.browser.folder.clone(),
            if character {
                DocumentKind::Character
            } else {
                DocumentKind::Dialogue
            },
        )
    }
    pub(crate) fn create_story_in(&mut self, folder: PathBuf, kind: DocumentKind) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let path = {
            let _lock = transfer::Lock::idle(&self.root)?;
            crate::files::paths::checked(&self.root, &folder.join("new.dialog").to_string_lossy())?;
            crate::documents::create(&self.root, &folder, kind).map_err(anyhow::Error::msg)?
        };
        self.refresh_after_change("Документ создан");
        self.browser.enter(folder);
        self.browser.focus_file(path.clone());
        self.open_story(path)
    }
    pub(super) fn open_story(&mut self, path: PathBuf) -> Result<()> {
        self.images.active = None;
        if let Some(tab) = self.stories.tabs.iter().find(|tab| tab.path == path) {
            self.stories.active = Some(tab.id);
        } else {
            let absolute = astrae_assets::authoring::resolve_asset(&self.root, &path)?;
            let revision = Revision::read(&absolute)?;
            let content = Content::read(&self.root, &path).map_err(anyhow::Error::msg)?;
            let selected = match &content {
                Content::Dialogue(d) => {
                    d.nodes
                        .iter()
                        .find(|n| n.kind == NodeKind::Start)
                        .unwrap()
                        .id
                }
                _ => 0,
            };
            if !matches!(content, Content::Dataset(_)) {
                self.stories.catalog_revision =
                    Some(Revision::read(&self.root.join(".dialogue-variables.json"))?);
                self.stories.catalog = Catalog::read(&self.root).map_err(anyhow::Error::msg)?;
            }
            let id = self.next_tab;
            self.next_tab += 1;
            self.stories.tabs.push(StoryTab {
                data: Default::default(),
                id,
                draft_revision: 1,
                path,
                revision,
                selected,
                saved: content.clone(),
                content,
                undo: vec![],
                redo: vec![],
                last_edit: None,
                graph: GraphState::default(),
                popup: None,
            });
            self.stories.active = Some(id);
        }
        self.browser.visible = false;
        self.dragged_model = None;
        Ok(())
    }
    /// Match Bevy's title-to-file convention, using the same journal as browser moves.
    pub(crate) fn story_destination(&self, id: u64) -> Result<Option<(PathBuf, PathBuf)>> {
        let tab = self.stories.get(id).context("Вкладка закрыта")?;
        let title = tab.content.title().trim();
        // A dataset title is a display label. Its path may be referenced by game code.
        if matches!(tab.content, Content::Dataset(_)) || !tab.title_changed() {
            return Ok(None);
        }
        let ext = tab
            .path
            .extension()
            .and_then(|s| s.to_str())
            .context("Нет расширения")?;
        let stem = title
            .strip_suffix(&format!(".{ext}"))
            .unwrap_or(title)
            .trim();
        ensure!(
            !stem.is_empty()
                && !stem.starts_with('.')
                && !stem.ends_with('.')
                && !stem.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
                && !stem.chars().any(char::is_control),
            "Название нельзя использовать как имя файла"
        );
        let aliases = astrae_assets::asset_paths::Redirects::read(&self.root)?;
        for i in 1..10000 {
            let suffix = if i == 1 {
                String::new()
            } else {
                format!(" ({i})")
            };
            let target = tab.path.with_file_name(format!("{stem}{suffix}.{ext}"));
            if target == tab.path
                || cfg!(windows)
                    && target.to_string_lossy().to_lowercase()
                        == tab.path.to_string_lossy().to_lowercase()
            {
                return Ok(None);
            }
            if !self.root.join(&target).try_exists()? && aliases.resolve(&target)? == target {
                return Ok(Some((tab.path.clone(), target)));
            }
        }
        anyhow::bail!("Не удалось подобрать свободное имя документа")
    }

    pub fn save_story(&mut self, id: u64) -> Result<()> {
        self.save_story_checked(id, || Ok(None))
    }

    pub(crate) fn save_story_checked(
        &mut self,
        id: u64,
        validate: impl FnOnce() -> Result<Option<transfer::PreparedMove>>,
    ) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        if let Some((from, to)) = self.story_destination(id)? {
            self.stories
                .get(id)
                .unwrap()
                .content
                .validate()
                .map_err(anyhow::Error::msg)?;
            self.move_file_checked(&from, &to, validate)?;
        }
        {
            let _lock = transfer::Lock::idle(&self.root)?;
            let tab = self
                .stories
                .tabs
                .iter_mut()
                .find(|tab| tab.id == id)
                .context("Вкладка закрыта")?;
            ensure!(
                !tab.content.title().trim().is_empty(),
                "Введите название документа"
            );
            let bytes = tab
                .content
                .bytes(&self.root, &tab.path)
                .map_err(anyhow::Error::msg)?;
            tab.revision =
                bevy_scene_format::atomic_write(&self.root.join(&tab.path), &bytes, tab.revision)
                    .context("Не удалось сохранить документ. Проверьте внешние изменения")?;
            tab.saved = tab.content.clone();
            tab.draft_revision = tab.draft_revision.wrapping_add(1);
            tab.last_edit = None;
        }
        let scope = std::collections::BTreeSet::from([self.stories.get(id).unwrap().path.clone()]);
        let scan = self.scanner.lock().unwrap().run(Some(&scope));
        self.refresh_status("Документ сохранён", scan.map(drop), None);
        Ok(())
    }
    pub fn close_story(&mut self, id: u64) {
        if !crate::mcp::inspect::allow_tab_change() {
            return;
        }
        if self.stories.get(id).is_some_and(StoryTab::dirty) {
            self.images.active = None;
            self.stories.active = Some(id);
            self.dialog = Some(Dialog::ConfirmClose {
                request: CloseRequest::Tab(id),
                focus: true,
                error: None,
            });
        } else {
            self.stories.close(id);
        }
    }
    pub fn preview_story(&mut self) -> Result<()> {
        if let Some(tab) = self.stories.current_mut()
            && matches!(tab.content, Content::Dataset(_))
        {
            tab.data.mode = if tab.data.mode == dataset::Mode::Preview {
                dataset::Mode::Record
            } else {
                dataset::Mode::Preview
            };
            return Ok(());
        }
        let tab = self
            .stories
            .current()
            .context("Откройте диалог или персонажа")?;
        if tab.graph.preview.is_some() {
            self.stories.current_mut().unwrap().graph.preview = None;
            return Ok(());
        }
        let preview = match &tab.content {
            Content::Dialogue(doc) => self.compile_preview(tab, doc),
            Content::Character(character) => {
                let locale = astrae_assets::localization::Locale::load(&self.root);
                let path = astrae_assets::files::portable_asset_path(&tab.path)
                    .context("Путь персонажа недоступен")?;
                let copy = astrae_dialogue::localization::localized_character(
                    &self.root,
                    &path,
                    character.clone(),
                    &locale,
                );
                Ok(Preview {
                    character: Some(copy),
                    locale,
                    ..Default::default()
                })
            }
            Content::Dataset(_) => return Ok(()),
        };
        let tab = self.stories.current_mut().unwrap();
        tab.popup = None;
        tab.graph.link = None;
        tab.graph.preview = Some(match preview {
            Ok(preview) => preview,
            Err(error) => Preview {
                issue: Some(format!("Не удалось открыть предпросмотр. {error:#}")),
                ..Default::default()
            },
        });
        Ok(())
    }

    pub(crate) fn compile_preview(
        &self,
        tab: &StoryTab,
        doc: &astrae_dialogue::Dialogue,
    ) -> Result<Preview> {
        compile_graph(
            &self.root,
            &self.manifest_path,
            &tab.path,
            doc,
            &self.stories.catalog,
            &self.stories.tests,
            |path| {
                self.stories
                    .tabs
                    .iter()
                    .find(|t| t.path == path)
                    .map(|t| t.content.clone())
            },
        )
    }
}

/// Use the same dependency resolution and F5 entry checks for user previews
/// and for a detached set of drafts validated on a background thread.
pub(crate) fn compile_graph(
    root: &Path,
    manifest: &Path,
    path: &Path,
    doc: &astrae_dialogue::Dialogue,
    catalog: &Catalog,
    tests: &BTreeMap<u64, Value>,
    draft_at: impl Fn(&Path) -> Option<Content>,
) -> Result<Preview> {
    let id = path.to_string_lossy().replace('\\', "/");
    let locale = astrae_assets::localization::Locale::load(root);
    let localized = |path: &str, doc: &astrae_dialogue::Dialogue| {
        let mut source = PreviewSource::from(doc);
        source.title = astrae_dialogue::localization::title(root, path, doc, &locale);
        source
    };
    let sources = std::cell::RefCell::new(BTreeMap::from([(id.clone(), localized(&id, doc))]));
    let game = Manifest::read(manifest)?.game;
    let extension = game.as_deref().unwrap_or("runtime");
    let mut data = astrae_dialogue::graph::compile_localized(
        root,
        &id,
        doc.clone(),
        extension,
        &locale,
        |path| {
            let draft = draft_at(Path::new(path));
            if !astrae_assets::files::is_dialogue(Path::new(path)) {
                return draft.and_then(Content::into_narrative);
            }
            // Resolve each dependency only once, including unsaved tabs.
            // The compiler reports missing or invalid documents itself.
            let content = draft.or_else(|| {
                let resolved = astrae_assets::asset_paths::resolve_asset_path(root, path).ok()?;
                Content::read(root, Path::new(&resolved)).ok()
            })?;
            if let Content::Dialogue(d) = &content {
                sources
                    .borrow_mut()
                    .insert(path.to_owned(), localized(path, d));
            }
            content.into_narrative()
        },
    )?;
    for (key, value) in tests {
        if let Some(v) = catalog.variables.get(key) {
            data.variables
                .insert(v.name.clone(), serde_json::to_value(value)?);
        }
    }
    let mut preview = DialogueState::default();
    preview.apply(
        DialogueAction::Start {
            id,
            data: data.into(),
        },
        &mut vec![],
    );
    let issue = (!preview.is_active()).then(|| {
        if doc
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Start && !n.output_connected(0))
        {
            "Начало не соединено с репликой. Закройте предпросмотр и добавьте переход.".into()
        } else {
            "Нет доступных реплик. Проверьте стартовое условие, связи и циклы.".into()
        }
    });
    Ok(Preview {
        player: preview,
        locale,
        character: None,
        sources: sources.into_inner(),
        test_inputs: BTreeMap::new(),
        issue,
    })
}
