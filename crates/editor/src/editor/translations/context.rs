//! A filter changes the list, never the contents or order of a dialogue node.
use astrae_assets::localization::{Kind, Source};
use astrae_dialogue::{Character, Dialogue, localization as story};
use std::{collections::HashMap, path::Path, sync::Arc};

#[derive(Default)]
pub(super) struct Contexts {
    groups: HashMap<String, Arc<DialogueContext>>,
    characters: HashMap<String, Source>,
}

pub struct DialogueContext {
    pub title: Arc<str>,
    pub line: Option<Source>,
    pub answers: Vec<(Source, bool)>,
    pub speaker_path: Option<String>,
    name: Option<Source>,
}

impl Contexts {
    pub fn get(&self, key: &str) -> Option<&DialogueContext> {
        self.groups.get(key).map(Arc::as_ref)
    }

    pub fn speaker<'a>(&'a self, group: &'a DialogueContext) -> Option<&'a Source> {
        group
            .name
            .as_ref()
            .or_else(|| self.characters.get(group.speaker_path.as_ref()?))
    }

    pub fn character(&mut self, root: &Path, path: &str, person: &Character) -> Vec<Source> {
        let rows = story::character_sources(root, path, person);
        self.characters.insert(path.into(), rows[0].clone());
        rows
    }

    pub fn dialogue(
        &mut self,
        root: &Path,
        path: &str,
        doc: &Dialogue,
        extension: &str,
    ) -> Vec<Source> {
        let title: Arc<str> = doc.title.as_str().into();
        story::dialogue_sources_with_context(root, path, doc, extension, |node, rows| {
            let answers = rows
                .iter()
                .filter(|r| r.kind == Kind::Answer)
                .zip(node.answers().iter().filter(|a| !a.text.trim().is_empty()))
                .map(|(row, choice)| (row.clone(), !choice.condition.is_empty()))
                .collect();
            let group = Arc::new(DialogueContext {
                title: title.clone(),
                speaker_path: node.speaker.as_ref().map(|s| s.replace('\\', "/")),
                name: rows.iter().find(|r| r.kind == Kind::Character).cloned(),
                line: rows.iter().find(|r| r.kind == Kind::Dialogue).cloned(),
                answers,
            });
            for row in rows {
                self.groups.insert(row.key.clone(), group.clone());
            }
        })
    }
}
