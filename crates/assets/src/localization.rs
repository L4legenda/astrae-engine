//! Project strings. The catalogue contains translations, never game logic or asset paths
//! to load. A locale is a cheap immutable snapshot shared by the UI and loader threads.
use std::{collections::BTreeMap, io, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use bevy_scene_format::{Revision, atomic_write, read_limited};
use serde::{Deserialize, Serialize};

use crate::registry;

pub const FILE: &str = "translations.locale";
const LIMIT: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    version: u32,
    pub source: Language,
    pub default_language: String,
    /// Stable game-defined names, e.g. "menu.play". Values are in the source language.
    #[serde(default)]
    pub ui: BTreeMap<String, String>,
    pub languages: Vec<Language>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Language {
    pub code: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub strings: BTreeMap<String, Translation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Translation {
    /// Keep the exact original so a changed line can be reviewed, even offline.
    pub source: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Review,
    Invalid,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Interface,
    Dialogue,
    Answer,
    Character,
    Data,
}

/// Editor context is separate from the durable key. Titles and folder names can change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub kind: Kind,
    pub key: String,
    pub path: String,
    pub label: String,
    pub original: String,
}

impl Source {
    pub fn interface(key: &str, original: &str) -> Self {
        Self {
            kind: Kind::Interface,
            key: format!("ui/{key}"),
            path: FILE.into(),
            label: key.into(),
            original: original.into(),
        }
    }
}

impl Language {
    pub fn new(code: &str, name: &str) -> Self {
        Self {
            code: code.trim().to_ascii_lowercase(),
            name: name.trim().to_owned(),
            strings: BTreeMap::new(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        let code = &self.code;
        let base = code.split('-').next().unwrap_or_default();
        ensure!(
            (2..=8).contains(&base.len())
                && base.bytes().all(|c| c.is_ascii_alphabetic())
                && code.len() <= 35
                && code
                    .split('-')
                    .skip(1)
                    .all(|part| (1..=8).contains(&part.len())
                        && part.bytes().all(|c| c.is_ascii_alphanumeric())),
            "Укажите код языка, например en, pt-BR или zh-Hans"
        );
        ensure!(
            !self.name.trim().is_empty()
                && self.name.chars().count() <= 48
                && !self.name.chars().any(char::is_control),
            "Введите название языка до 48 символов"
        );
        Ok(())
    }

    pub fn status(&self, row: &Source) -> Status {
        match self.strings.get(&row.key) {
            None => Status::Missing,
            Some(t) if t.text.trim().is_empty() => Status::Missing,
            Some(t) if t.source != row.original => Status::Review,
            Some(t) if !placeholders_match(&row.original, &t.text) => Status::Invalid,
            Some(_) => Status::Ready,
        }
    }

    pub fn set(&mut self, row: &Source, text: String) {
        if text.is_empty() {
            self.strings.remove(&row.key);
        } else {
            self.strings.insert(
                row.key.clone(),
                Translation {
                    source: row.original.clone(),
                    text,
                },
            );
        }
    }
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            version: 1,
            source: Language::new("ru", "Русский"),
            default_language: "ru".into(),
            ui: BTreeMap::new(),
            languages: Vec::new(),
        }
    }
}

impl Catalog {
    pub fn all(&self) -> impl Iterator<Item = &Language> {
        std::iter::once(&self.source).chain(&self.languages)
    }

    pub fn language(&self, code: &str) -> Option<&Language> {
        self.all().find(|lang| lang.code.eq_ignore_ascii_case(code))
    }

    pub fn add(&mut self, language: Language) -> Result<()> {
        language.validate()?;
        ensure!(
            self.language(&language.code).is_none(),
            "Этот язык уже есть в проекте"
        );
        self.languages.push(language);
        Ok(())
    }

    pub fn ui_sources(&self) -> Vec<Source> {
        self.ui
            .iter()
            .map(|(key, value)| Source::interface(key, value))
            .collect()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Неизвестная версия файла переводов");
        ensure!(
            self.source.strings.is_empty(),
            "Исходный язык не должен содержать переводы"
        );
        ensure!(
            self.language(&self.default_language).is_some(),
            "Язык игры отсутствует в словаре"
        );
        let mut seen = std::collections::HashSet::new();
        for lang in self.all() {
            lang.validate()?;
            ensure!(
                seen.insert(lang.code.to_ascii_lowercase()),
                "Повторяющийся код языка"
            );
        }
        for (key, value) in &self.ui {
            validate_ui(key, value)?;
        }
        Ok(())
    }

    /// Missing is a valid, monolingual project. Never treat a corrupt file as missing.
    pub fn read(root: &Path) -> Result<(Self, Revision)> {
        let path = root.join(FILE);
        match astrae_io::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok((Self::default(), Revision::Missing));
            }
            info => ensure!(info?.is_file(), "Ожидался обычный файл {FILE}"),
        }
        let bytes = read_limited(&path, LIMIT)?;
        let catalog: Self = serde_json::from_slice(&bytes).context(FILE)?;
        catalog.validate()?;
        Ok((catalog, Revision::of(&bytes)))
    }

    pub fn save(&self, root: &Path, expected: Revision) -> Result<Revision> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        ensure!(bytes.len() <= LIMIT, "Файл переводов превышает 32 МиБ");
        let path = root.join(FILE);
        if let Ok(info) = path.symlink_metadata() {
            ensure!(info.is_file(), "Ожидался обычный файл {FILE}");
        }
        atomic_write(&path, &bytes, expected)
            .context("Не удалось сохранить переводы. Проверьте, не изменился ли файл на диске")
    }
}

pub fn validate_ui(key: &str, value: &str) -> Result<()> {
    ensure!(
        !key.is_empty()
            && key.len() <= 128
            && key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-')),
        "Используйте латинские буквы, цифры, точку, дефис и подчёркивание в ключе"
    );
    ensure!(!value.trim().is_empty(), "Введите исходный текст");
    Ok(())
}

/// Recognize named and positional template fields, preserving duplicates but not order.
pub fn placeholders(text: &str) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut rest = text;
    while let Some((_, after)) = rest.split_once('{') {
        rest = after;
        if let Some(after_escape) = rest.strip_prefix('{') {
            rest = after_escape;
        } else if let Some((name, tail)) = rest.split_once('}')
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        {
            fields.push(name);
            rest = tail;
        }
    }
    fields.sort_unstable();
    fields
}

pub fn placeholders_match(a: &str, b: &str) -> bool {
    (!a.contains('{') && !b.contains('{')) || placeholders(a) == placeholders(b)
}

/// Registered files retain the same identity after a move. Unregistered projects can use
/// a portable relative path until the editor assigns an asset UID.
pub fn asset_id(root: &Path, path: &str) -> String {
    registry::index(root)
        .ok()
        .and_then(|index| index.uid(path).map(str::to_owned))
        .unwrap_or_else(|| path.replace('\\', "/"))
}

#[derive(Clone, Debug)]
pub struct Locale {
    catalog: Arc<Catalog>,
    selected: Option<usize>,
}

impl Default for Locale {
    fn default() -> Self {
        Self::new(Catalog::default())
    }
}

impl Locale {
    pub fn new(catalog: Catalog) -> Self {
        let selected = catalog
            .languages
            .iter()
            .position(|lang| lang.code.eq_ignore_ascii_case(&catalog.default_language));
        Self {
            catalog: Arc::new(catalog),
            selected,
        }
    }

    /// A corrupt optional translation file must not block playing the original game.
    pub fn load(root: &Path) -> Self {
        match Catalog::read(root) {
            Ok((catalog, _)) => Self::new(catalog),
            Err(error) => {
                eprintln!("{FILE}: {error:#}");
                Self::new(Catalog::default())
            }
        }
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn current(&self) -> &Language {
        self.selected
            .map(|i| &self.catalog.languages[i])
            .unwrap_or(&self.catalog.source)
    }

    pub fn is_source(&self) -> bool {
        self.selected.is_none()
    }

    /// Returns false for an unknown language, leaving the current selection intact.
    pub fn select(&mut self, code: &str) -> bool {
        if self.catalog.source.code.eq_ignore_ascii_case(code) {
            self.selected = None;
        } else if let Some(index) = self
            .catalog
            .languages
            .iter()
            .position(|l| l.code.eq_ignore_ascii_case(code))
        {
            self.selected = Some(index);
        } else {
            return false;
        }
        true
    }

    pub fn text<'a>(&'a self, key: &str, original: &'a str) -> &'a str {
        if let Some(t) = self.current().strings.get(key)
            && t.source == original
            && !t.text.trim().is_empty()
            && placeholders_match(original, &t.text)
        {
            return &t.text;
        }
        original
    }

    /// The project can edit its own UI originals. A compiled-in fallback keeps the
    /// game functional even when the translations file is unavailable.
    pub fn ui<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        let original = self
            .catalog
            .ui
            .get(key)
            .map(String::as_str)
            .unwrap_or(fallback);
        if self.is_source() {
            original
        } else {
            self.text(&format!("ui/{key}"), original)
        }
    }
}

#[cfg(test)]
mod tests;
