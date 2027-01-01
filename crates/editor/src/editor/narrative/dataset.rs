//! Edits share the document undo stack. Selection, search, and the decoded
//! illustration belong to this tab only and never enter the asset file.
use super::{Content, StoryTab};
use crate::editor::images::{self, Task};
use astrae_assets::dataset::{Dataset, Field, Kind, Record};
use egui::{ColorImage, Context, TextureHandle};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Record,
    Preview,
    Fields,
}

#[derive(Default)]
pub(crate) struct State {
    pub preview: Option<(u64, Dataset)>,
    pub query: String,
    pub mode: Mode,
    pub reveal: bool,
    pub reveal_field: Option<usize>,
    pub picture: Picture,
    pub validation: Option<(u64, Option<String>)>,
}

impl StoryTab {
    /// The toolbar and the record view must use the same presentation copy.
    /// Leaving preview drops it, so reopening also picks up edits made on disk.
    pub(crate) fn prepare_dataset_preview(&mut self, root: &Path) {
        let Content::Dataset(data) = &self.content else {
            return;
        };
        if self.data.mode != Mode::Preview {
            self.data.preview = None;
        } else if self
            .data
            .preview
            .as_ref()
            .is_none_or(|(rev, _)| *rev != self.draft_revision)
        {
            let locale = astrae_assets::localization::Locale::load(root);
            let path = astrae_assets::files::portable_asset_path(&self.path).unwrap_or_default();
            self.data.preview = Some((
                self.draft_revision,
                data.clone().localized(root, &path, &locale),
            ));
        }
    }
}

#[derive(Default)]
pub(crate) struct Picture {
    source: String,
    revision: u64,
    load: Option<Task<ColorImage>>,
    pub texture: Option<TextureHandle>,
    pub error: Option<String>,
}

impl Picture {
    pub fn request(&mut self, ctx: &Context, root: &Path, path: &str, revision: u64) {
        if self.source != path || self.revision != revision {
            let root = root.to_owned();
            let relative = path.to_owned();
            *self = Self {
                source: path.into(),
                revision,
                load: (!path.is_empty()).then(|| {
                    Task::spawn(Some(ctx), move || {
                        let path =
                            astrae_assets::authoring::resolve_asset(&root, Path::new(&relative))?;
                        images::decode(&path, [1024, 1024])
                    })
                }),
                ..Default::default()
            };
        }
        if let Some(result) = self.load.as_ref().and_then(Task::poll) {
            self.load = None;
            match result {
                Ok(image) => {
                    self.texture = Some(ctx.load_texture(path, image, egui::TextureOptions::LINEAR))
                }
                Err(e) => self.error = Some(format!("{e:#}")),
            }
        }
    }
}

pub(crate) enum Edit {
    Add,
    Duplicate,
    Remove,
    Move(usize),
    ReplaceField(Option<usize>, Field),
    RemoveField(usize),
    MoveField(usize, usize),
    Abilities,
    Asset(usize, String),
}

fn available_id(data: &Dataset) -> String {
    let ids: std::collections::HashSet<_> = data.records.iter().map(|r| r.id.as_str()).collect();
    (1..)
        .map(|i| format!("record_{i}"))
        .find(|id| !ids.contains(id.as_str()))
        .unwrap()
}

impl StoryTab {
    pub(crate) fn data_edit(&mut self, action: Edit) {
        let Content::Dataset(doc) = &self.content else {
            return;
        };
        let current = self.selected as usize;
        if matches!(action, Edit::Abilities)
            && (!doc.records.is_empty() || doc.fields != Dataset::new(String::new()).fields)
        {
            return;
        }
        if let Edit::Asset(i, path) = &action
            && doc.records[current]
                .text(&doc.fields[*i].key)
                .unwrap_or_default()
                == path
        {
            return;
        }
        self.checkpoint();
        let Content::Dataset(doc) = &mut self.content else {
            unreachable!()
        };
        match action {
            Edit::Abilities | Edit::Add | Edit::Duplicate => {
                if matches!(action, Edit::Abilities) {
                    // A starting schema only. The data format has no concept of an ability.
                    if doc.title == "Новый набор данных" {
                        doc.title = "Способности".into();
                    }
                    doc.fields = vec![
                        Field::new("name", "Название", Kind::Text),
                        Field::new("icon", "Иконка", Kind::Image),
                        Field::new("description", "Описание", Kind::Multiline),
                        Field::new("damage", "Урон", Kind::Integer),
                        Field::new("cost", "Расход энергии", Kind::Integer),
                        Field::new("cooldown", "Перезарядка, с", Kind::Number),
                        Field::new("passive", "Пассивная", Kind::Bool),
                    ];
                }
                let copy = matches!(action, Edit::Duplicate);
                let mut record = if copy {
                    doc.records[current].clone()
                } else {
                    Record {
                        values: doc
                            .fields
                            .iter()
                            .map(|f| (f.key.clone(), f.kind.initial()))
                            .collect(),
                        ..Default::default()
                    }
                };
                record.id = available_id(doc);
                let to = if copy { current + 1 } else { doc.records.len() };
                doc.records.insert(to, record);
                self.selected = to as u32;
                self.data.mode = Mode::Record;
                self.data.query.clear();
            }
            Edit::Remove => {
                doc.records.remove(current);
                self.selected = current.min(doc.records.len().saturating_sub(1)) as u32;
            }
            Edit::Move(to) => {
                doc.records.swap(current, to);
                self.selected = to as u32;
            }
            Edit::RemoveField(index) => {
                let key = doc.fields.remove(index).key;
                for row in &mut doc.records {
                    row.values.remove(&key);
                    row.uids.remove(&key);
                }
            }
            Edit::MoveField(from, to) => {
                doc.fields.swap(from, to);
                self.data.reveal_field = Some(to);
            }
            Edit::ReplaceField(Some(index), field) => {
                let old = std::mem::replace(&mut doc.fields[index], field.clone());
                for row in &mut doc.records {
                    if let Some(value) = row.values.remove(&old.key) {
                        let value = if field.kind.accepts(&value) {
                            value
                        } else {
                            field.kind.initial()
                        };
                        row.values.insert(field.key.clone(), value);
                    }
                    if let Some(uid) = row.uids.remove(&old.key)
                        && field.kind.is_asset()
                        && row.text(&field.key).is_some_and(|path| !path.is_empty())
                    {
                        row.uids.insert(field.key.clone(), uid);
                    }
                }
            }
            Edit::ReplaceField(None, field) => {
                for row in &mut doc.records {
                    row.values.insert(field.key.clone(), field.kind.initial());
                }
                self.data.reveal_field = Some(doc.fields.len());
                doc.fields.push(field);
            }
            Edit::Asset(i, path) => {
                let key = &doc.fields[i].key;
                doc.records[current].set(key, Value::String(path));
            }
        }
        self.data.reveal = true;
    }
}
