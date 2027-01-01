//! The translation draft is independent of the manifest and the open story buffers.
mod context;

use context::Contexts;
pub use context::DialogueContext;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use astrae_assets::{
    files,
    localization::{self, Catalog, FILE, Kind, Language, Source, Status, Translation},
};
use bevy_scene_format::Revision;

use super::Editor;
use crate::documents::Content;

impl Editor {
    /// The toolbar shortcut opens a filtered view of the same project-wide draft.
    /// Clearing the search returns to the entire catalogue.
    pub(crate) fn open_translation_page(&mut self, current_document: bool) -> Result<()> {
        ensure!(self.dialog.is_none(), "Закройте открытое окно");
        let mut draft = super::settings::ProjectDialog::load(self)?;
        draft.open_translations(self, true)?;
        if current_document
            && let Some(tab) = self.stories.current()
            && let Some(ws) = draft.translations.as_mut()
            && let Some(path) = files::portable_asset_path(&tab.path)
        {
            ws.query = path;
            let asset = localization::asset_id(&self.root, &ws.query);
            let anchor = match &tab.content {
                Content::Dialogue(_) => Some(format!("dialogue/{asset}/{}/", tab.selected)),
                Content::Dataset(data) => data
                    .records
                    .get(tab.selected as usize)
                    .map(|row| format!("data/{asset}/row/{}/", row.id)),
                Content::Character(_) => None,
            };
            ws.selected = anchor.and_then(|part| {
                ws.rows
                    .iter()
                    .position(|row| row.path == ws.query && row.key.starts_with(&part))
            });
            ws.ensure_visible();
            ws.compact_detail = ws.selected.is_some();
        }
        self.dialog = Some(super::Dialog::Project(Box::new(draft)));
        Ok(())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Missing,
    Review,
    Ready,
}

pub enum Form {
    EditLanguage {
        code: String,
        name: String,
    },
    RemoveLanguage,
    Language {
        source: bool,
        code: String,
        name: String,
    },
    Interface {
        edit: bool,
        key: String,
        original: String,
    },
    Leave,
}

/// The catalogue is the working copy. Keep the previous pair until navigation
/// or a successful save, including through a select-all/delete/retype sequence.
struct Correction {
    key: String,
    original: String,
    previous: Translation,
}

pub struct Workspace {
    pub catalog: Catalog,
    revision: Revision,
    pub rows: Vec<Source>,
    pub selected: Option<usize>,
    pub target: usize,
    pub query: String,
    pub kind: Option<Kind>,
    pub filter: Filter,
    pub preview: bool,
    contexts: Contexts,
    correction: Option<Correction>,
    pinned: bool,
    pub dirty: bool,
    pub form: Option<Form>,
    pub error: Option<String>,
    pub warning: Option<String>,
    pub saved: bool,
    pub reveal: bool,
    pub focus: bool,
    pub compact_detail: bool,
    pub direct: bool,
}

impl Workspace {
    pub fn load(editor: &Editor, extension: &str, direct: bool) -> Result<Self> {
        let (catalog, revision) = Catalog::read(&editor.root)?;
        let target = catalog
            .languages
            .iter()
            .position(|l| l.code.eq_ignore_ascii_case(&catalog.default_language))
            .unwrap_or(0);
        let mut ws = Self {
            catalog,
            revision,
            target,
            rows: vec![],
            selected: None,
            query: String::new(),
            kind: None,
            filter: Filter::All,
            preview: true,
            contexts: Contexts::default(),
            correction: None,
            pinned: false,
            dirty: false,
            form: None,
            error: None,
            warning: None,
            saved: false,
            reveal: false,
            focus: false,
            compact_detail: false,
            direct,
        };
        ws.collect(editor, extension);
        Ok(ws)
    }

    pub fn collect(&mut self, editor: &Editor, extension: &str) {
        let selected = self.selected.map(|i| self.rows[i].key.clone());
        let paths: BTreeSet<_> = editor
            .browser
            .entries
            .iter()
            .filter(|entry| !entry.directory && files::is_data_document(&entry.path))
            .map(|entry| &entry.path)
            .chain(editor.stories.tabs.iter().map(|tab| &tab.path))
            .collect();
        if paths.iter().any(|p| files::is_dialogue(p)) {
            for (key, original) in [
                ("dialogue.player", "Вы"),
                ("dialogue.continue", "Продолжить"),
                ("dialogue.finish", "Завершить"),
                ("dialogue.finished", "Разговор завершён"),
            ] {
                self.catalog
                    .ui
                    .entry(key.into())
                    .or_insert_with(|| original.into());
            }
        }
        self.rows = self.catalog.ui_sources();
        self.contexts = Contexts::default();
        let mut errors = Vec::new();
        for path in paths {
            let Some(name) = files::portable_asset_path(path) else {
                continue;
            };
            let draft = editor.stories.tabs.iter().find(|t| t.path == *path);
            let content = match draft
                .map(|t| Ok(t.content.clone()))
                .unwrap_or_else(|| Content::read(&editor.root, path))
            {
                Ok(content) => content,
                Err(error) => {
                    errors.push(format!("{name} · {error}"));
                    continue;
                }
            };
            match content {
                Content::Dialogue(d) => {
                    self.rows
                        .extend(self.contexts.dialogue(&editor.root, &name, &d, extension))
                }
                Content::Character(c) => {
                    self.rows
                        .extend(self.contexts.character(&editor.root, &name, &c))
                }
                Content::Dataset(d) => self.rows.extend(d.translation_sources(&editor.root, &name)),
            }
        }
        self.warning = (!errors.is_empty()).then(|| errors.join("\n"));
        self.selected = self
            .rows
            .iter()
            .position(|r| Some(&r.key) == selected.as_ref());
        if let Some(edit) = &self.correction
            && self
                .selected
                .is_none_or(|i| self.rows[i].original != edit.original)
        {
            // The corrected translation is still bound to the original the author saw.
            self.correction = None;
        }
        if self.selected.is_none() || !self.pinned {
            self.ensure_visible();
        }
        self.reveal = true;
    }

    pub fn language(&self) -> Option<&Language> {
        self.catalog.languages.get(self.target)
    }

    pub fn set_target(&mut self, target: usize) {
        if target != self.target {
            self.correction = None;
            self.target = target;
            self.ensure_visible();
        }
    }

    pub fn context(&self, i: usize) -> Option<&DialogueContext> {
        self.contexts.get(&self.rows[i].key)
    }

    pub fn speaker<'a>(&'a self, group: &'a DialogueContext) -> Option<&'a Source> {
        self.contexts.speaker(group)
    }

    pub fn text(&self, row: &Source) -> &str {
        self.language()
            .and_then(|l| l.strings.get(&row.key))
            .map_or("", |t| &t.text)
    }

    pub fn previous(&self, i: usize) -> Option<&str> {
        let row = &self.rows[i];
        if let Some(edit) = &self.correction
            && edit.key == row.key
        {
            return Some(&edit.previous.source);
        }
        let value = self.language()?.strings.get(&row.key)?;
        (value.source != row.original).then_some(&value.source)
    }

    pub fn correcting(&self, row: &Source) -> bool {
        self.correction
            .as_ref()
            .is_some_and(|edit| edit.key == row.key)
    }

    /// Resolve the working language, independently of the saved F5 language.
    /// The error is the reason why the original will appear in the preview.
    pub fn translated(&self, row: &Source) -> Result<&str, Status> {
        let lang = self.language().ok_or(Status::Missing)?;
        match lang.status(row) {
            Status::Ready => Ok(&lang.strings[&row.key].text),
            status => Err(status),
        }
    }

    pub fn status(&self, i: usize) -> Status {
        let row = &self.rows[i];
        match self.language().map_or(Status::Missing, |l| l.status(row)) {
            Status::Ready if self.correcting(row) => Status::Review,
            status => status,
        }
    }

    pub fn variable_issue(&self, i: usize) -> Option<String> {
        let row = &self.rows[i];
        let text = self.text(row);
        if text.trim().is_empty() || localization::placeholders_match(&row.original, text) {
            return None;
        }
        let mut delta = BTreeMap::new();
        for name in localization::placeholders(&row.original) {
            *delta.entry(name).or_insert(0i32) += 1;
        }
        for name in localization::placeholders(text) {
            *delta.entry(name).or_default() -= 1;
        }
        let mut changes = Vec::new();
        for (name, count) in delta {
            if count != 0 {
                let verb = if count > 0 {
                    "Добавьте"
                } else {
                    "Уберите"
                };
                let n = count.abs();
                changes.push(if n == 1 {
                    format!("{verb} {{{name}}}")
                } else {
                    format!("{verb} {{{name}}} × {n}")
                });
            }
        }
        Some(changes.join(" · "))
    }

    fn matches(&self, i: usize, query: &str) -> bool {
        let row = &self.rows[i];
        self.kind.is_none_or(|kind| kind == row.kind)
            && (query.is_empty()
                || [&row.original, &row.label, &row.path, &row.key]
                    .iter()
                    .any(|s| s.to_lowercase().contains(query))
                || self.text(row).to_lowercase().contains(query))
    }

    fn filtered(&self, i: usize, query: &str) -> bool {
        self.matches(i, query)
            && match self.filter {
                Filter::All => true,
                Filter::Missing => self.status(i) == Status::Missing,
                Filter::Review => matches!(self.status(i), Status::Review | Status::Invalid),
                Filter::Ready => self.status(i) == Status::Ready,
            }
    }

    pub fn visible(&self) -> Vec<usize> {
        let query = self.query.trim().to_lowercase();
        (0..self.rows.len())
            .filter(|&i| self.pinned && self.selected == Some(i) || self.filtered(i, &query))
            .collect()
    }

    pub fn has_matches(&self) -> bool {
        let query = self.query.trim().to_lowercase();
        (0..self.rows.len()).any(|i| self.matches(i, &query))
    }

    pub fn select(&mut self, next: Option<usize>) {
        if next != self.selected {
            self.correction = None;
            self.selected = next;
            self.pinned = false;
            self.error = None;
        }
    }

    pub fn ensure_visible(&mut self) {
        self.pinned = false;
        let visible = self.visible();
        if !self.selected.is_some_and(|i| visible.contains(&i)) {
            self.select(visible.first().copied());
            // Leaving a corrected line may have made it the first ready match.
            if self.selected.is_none() && self.filter == Filter::Ready {
                self.selected = self.visible().first().copied();
            }
        }
        self.reveal = true;
    }

    pub fn next_index(&self) -> Option<usize> {
        if self.language().is_none() || self.filter == Filter::Ready {
            return None;
        }
        let query = self.query.trim().to_lowercase();
        let start = self.selected.map_or(0, |i| i + 1);
        (start..self.rows.len())
            .chain(0..start.saturating_sub(1))
            .find(|&i| {
                let pending = match self.filter {
                    Filter::Review => matches!(self.status(i), Status::Review | Status::Invalid),
                    _ => self.status(i) == Status::Missing,
                };
                pending && self.matches(i, &query)
            })
    }

    pub fn next(&mut self) {
        if !self
            .selected
            .is_some_and(|i| self.status(i) == Status::Invalid)
            && let Some(i) = self.next_index()
        {
            self.select(Some(i));
            self.reveal = true;
            self.focus = true;
        }
    }

    pub fn changed(&mut self) {
        self.dirty = true;
        self.saved = false;
        self.error = None;
    }

    pub fn confirm(&mut self, i: usize) {
        let row = &self.rows[i];
        let text = self.text(row);
        if self.previous(i).is_some()
            && !text.trim().is_empty()
            && localization::placeholders_match(&row.original, text)
        {
            let text = text.to_owned();
            self.catalog.languages[self.target].set(row, text);
            self.correction = None;
            self.pinned = true;
            self.changed();
        }
    }

    pub fn set_text(&mut self, i: usize, text: String) {
        let row = &self.rows[i];
        if self.text(row) == text {
            return;
        }
        let Some(lang) = self.catalog.languages.get_mut(self.target) else {
            return;
        };
        if self.selected == Some(i) {
            self.pinned = true;
            if self.correction.is_none()
                && let Some(value) = lang.strings.get(&row.key)
                && value.source != row.original
            {
                self.correction = Some(Correction {
                    key: row.key.clone(),
                    original: row.original.clone(),
                    previous: value.clone(),
                });
            }
        }
        if let Some(edit) = self
            .correction
            .take_if(|edit| edit.key == row.key && edit.previous.text == text)
        {
            // Undoing a correction restores its review flag too.
            lang.strings.insert(edit.key, edit.previous);
        } else {
            lang.set(row, text);
        }
        self.changed();
    }

    /// Different contexts can deliberately use different words. Only offer exact
    /// matches of the same kind, and never overwrite a previous or stale translation.
    pub fn repetitions(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let current = &self.rows[i];
        self.rows
            .iter()
            .enumerate()
            .filter_map(move |(index, row)| {
                (i != index
                    && row.kind == current.kind
                    && row.original == current.original
                    && self.status(index) == Status::Missing)
                    .then_some(index)
            })
    }

    pub fn fill_repetitions(&mut self, i: usize) {
        if self.status(i) != Status::Ready {
            return;
        }
        let text = self.catalog.languages[self.target].strings[&self.rows[i].key]
            .text
            .clone();
        let targets: Vec<_> = self.repetitions(i).collect();
        for index in targets {
            self.set_text(index, text.clone());
        }
    }

    pub fn apply_form(&mut self) -> Result<()> {
        match self.form.as_ref().context("Нет открытой формы")? {
            Form::EditLanguage { code, name } => {
                let language = Language::new(code, name);
                language.validate()?;
                let current = self
                    .catalog
                    .languages
                    .get_mut(self.target)
                    .context("Язык не найден")?;
                let old = current.code.clone();
                if !old.eq_ignore_ascii_case(&language.code) {
                    ensure!(
                        self.catalog.language(&language.code).is_none(),
                        "Этот язык уже есть в проекте"
                    );
                }
                if self.catalog.default_language.eq_ignore_ascii_case(&old) {
                    self.catalog.default_language.clone_from(&language.code);
                }
                let current = &mut self.catalog.languages[self.target];
                current.code = language.code;
                current.name = language.name;
            }
            Form::RemoveLanguage => {
                ensure!(self.target < self.catalog.languages.len(), "Язык не найден");
                self.correction = None;
                let previous = self.catalog.languages.remove(self.target);
                if self
                    .catalog
                    .default_language
                    .eq_ignore_ascii_case(&previous.code)
                {
                    self.catalog
                        .default_language
                        .clone_from(&self.catalog.source.code);
                }
                self.target = self
                    .target
                    .min(self.catalog.languages.len().saturating_sub(1));
                self.filter = Filter::All;
                self.ensure_visible();
            }
            Form::Language { source, code, name } => {
                let lang = Language::new(code, name);
                if *source {
                    lang.validate()?;
                    ensure!(
                        !self
                            .catalog
                            .languages
                            .iter()
                            .any(|l| l.code.eq_ignore_ascii_case(&lang.code)),
                        "Этот язык уже добавлен как перевод"
                    );
                    if self
                        .catalog
                        .default_language
                        .eq_ignore_ascii_case(&self.catalog.source.code)
                    {
                        self.catalog.default_language.clone_from(&lang.code);
                    }
                    self.catalog.source = lang;
                } else {
                    self.catalog.add(lang)?;
                    self.filter = Filter::All;
                    self.correction = None;
                    self.target = self.catalog.languages.len() - 1;
                    self.ensure_visible();
                }
            }
            Form::Interface {
                edit,
                key,
                original,
            } => {
                let key = key.trim();
                localization::validate_ui(key, original)?;
                ensure!(
                    *edit || !self.catalog.ui.contains_key(key),
                    "Такой ключ уже есть в интерфейсе"
                );
                if *edit && let Some(old) = self.catalog.ui.get(key) {
                    ensure!(
                        localization::placeholders_match(old, original),
                        "Сохраните в надписи все переменные, которые подставляет игра"
                    );
                }
                self.catalog.ui.insert(key.to_owned(), original.clone());
                let row = Source::interface(key, original);
                if self
                    .correction
                    .as_ref()
                    .is_some_and(|edit| edit.key != row.key || edit.original != row.original)
                {
                    self.correction = None;
                }
                self.pinned = false;
                if let Some(i) = self.rows.iter().position(|r| r.key == row.key) {
                    self.rows[i] = row;
                    self.selected = Some(i);
                } else {
                    self.rows.insert(0, row);
                    self.selected = Some(0);
                }
                self.filter = Filter::All;
                self.kind = Some(Kind::Interface);
                self.query.clear();
                self.reveal = true;
                self.focus = true;
                self.compact_detail = true;
            }
            Form::Leave => return Ok(()),
        }
        self.form = None;
        self.changed();
        Ok(())
    }

    pub fn save(&mut self, editor: &mut Editor) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        for (idx, language) in self.catalog.languages.iter().enumerate() {
            if let Some(i) = self
                .rows
                .iter()
                .position(|row| language.status(row) == Status::Invalid)
            {
                let language = language.name.clone();
                if self.target != idx || !self.visible().contains(&i) {
                    self.query.clear();
                    self.kind = None;
                    self.filter = Filter::All;
                }
                self.set_target(idx);
                self.select(Some(i));
                self.reveal = true;
                self.focus = true;
                self.compact_detail = true;
                anyhow::bail!(
                    "{} · {language}",
                    self.variable_issue(i).unwrap_or_default()
                );
            }
        }
        {
            let _lock = crate::files::transfer::Lock::idle(&editor.root)?;
            self.revision = self.catalog.save(&editor.root, self.revision)?;
        }
        let path = Path::new(FILE);
        if let Ok(info) = editor.root.join(path).metadata() {
            editor
                .browser
                .update_file(path.to_owned(), Some(info.len()));
        }
        for tab in &mut editor.stories.tabs {
            tab.graph.preview = None;
            tab.data.preview = None;
        }
        self.correction = None;
        self.dirty = false;
        self.saved = true;
        self.error = None;
        editor.status = "Переводы сохранены".into();
        Ok(())
    }
}
