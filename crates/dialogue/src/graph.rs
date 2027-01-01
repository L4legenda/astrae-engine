//! Reads the editor's `.dialog` graph format and adapts it to the runtime
//! dialogue model. Linked documents, character files and the variable catalog
//! are read synchronously from the asset directory.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::Path;

use crate::localization;
use astrae_assets::localization::Locale;
use serde::Deserialize;
use serde_json::Value;

use super::runtime::*;

use crate::{
    Character, Dialogue as Document, DialogueNode as Node, NodeKind as Kind,
    conditions::{Catalog, Condition},
};
#[derive(Default, Deserialize)]
#[serde(default)]
struct Metadata {
    variables: Vec<String>,
    lines: BTreeMap<u32, LineMetadata>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LineMetadata {
    id: Option<String>,
    appearance: DialogueCharacter,
    sound: Option<String>,
    effects: BTreeMap<u32, serde_json::Map<String, Value>>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct GraphCondition {
    condition: Condition,
    names: BTreeMap<u64, String>,
}

impl GraphCondition {
    fn bind(condition: Condition, names: &BTreeMap<u64, String>) -> Self {
        let names = condition
            .rules
            .iter()
            .filter_map(|rule| {
                names
                    .get(&rule.variable)
                    .map(|name| (rule.variable, name.clone()))
            })
            .collect();
        Self { condition, names }
    }
    pub(crate) fn allows(&self, values: &serde_json::Map<String, Value>) -> bool {
        if self.condition.is_empty() {
            return true;
        }
        let bound = self
            .names
            .iter()
            .filter_map(|(&id, name)| {
                Some((id, serde_json::from_value(values.get(name)?.clone()).ok()?))
            })
            .collect();
        self.condition.allows(&bound)
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn valid_asset_path(path: &str) -> bool {
    !path.contains([':', '#', '\\']) && !path.split('/').any(|part| matches!(part, "" | "." | ".."))
}

/// Read a JSON asset by its logical (authored) path, honouring sidecar moves.
fn read<T: serde::de::DeserializeOwned>(root: &Path, path: &str) -> io::Result<T> {
    if !valid_asset_path(path) {
        return Err(invalid(format!("Invalid dialogue dependency {path:?}")));
    }
    let resolved =
        astrae_assets::asset_paths::resolve_asset_path(root, path).map_err(io::Error::other)?;
    let bytes = crate::read_bytes(root, Path::new(&resolved)).map_err(io::Error::other)?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

/// Parse the root document plus everything it links to.
pub fn load(
    root: &Path,
    root_path: &str,
    bytes: &[u8],
    extension: &str,
) -> io::Result<DialogueData> {
    compile(root, root_path, serde_json::from_slice(bytes)?, extension)
}

/// Compile an in-memory draft against the project's linked resources.
pub fn compile(
    root: &Path,
    root_path: &str,
    document: Document,
    extension: &str,
) -> io::Result<DialogueData> {
    compile_with(root, root_path, document, extension, |_| None)
}

/// Resolve unsaved tabs before disk files so a preview sees a consistent workspace.
pub fn compile_with(
    root: &Path,
    root_path: &str,
    document: Document,
    extension: &str,
    draft: impl Fn(&str) -> Option<crate::Content>,
) -> io::Result<DialogueData> {
    compile_localized(
        root,
        root_path,
        document,
        extension,
        &Locale::load(root),
        draft,
    )
}

/// The player and editor pass the same snapshot to every linked graph.
pub fn compile_localized(
    root: &Path,
    root_path: &str,
    document: Document,
    extension: &str,
    locale: &Locale,
    draft: impl Fn(&str) -> Option<crate::Content>,
) -> io::Result<DialogueData> {
    let mut documents = vec![(root_path.to_owned(), document)];
    let mut metadata = Vec::new();
    let mut known = HashSet::from([root_path.to_owned()]);
    let mut cursor = 0;
    while cursor < documents.len() {
        let doc = &documents[cursor].1;
        doc.validate().map_err(invalid)?;
        metadata.push(
            match doc
                .extensions
                .get(extension)
                .or_else(|| doc.extensions.get("runtime"))
            {
                Some(value) => serde_json::from_value::<Metadata>(value.clone())?,
                None => Metadata::default(),
            },
        );
        let dependencies: Vec<_> = doc
            .nodes
            .iter()
            .flat_map(|node| {
                node.dialogue.iter().chain(
                    node.choices
                        .iter()
                        .filter_map(|choice| choice.dialogue.as_ref()),
                )
            })
            .filter(|path| known.insert((*path).clone()))
            .cloned()
            .collect();
        for path in dependencies {
            if documents.len() >= 64 || !astrae_assets::files::is_dialogue(Path::new(&path)) {
                return Err(invalid(format!(
                    "Invalid or excessive linked dialogue: {path}"
                )));
            }
            let document: Document = match draft(&path) {
                Some(crate::Content::Dialogue(d)) => d,
                Some(_) => return Err(invalid("Expected .dialog")),
                None => read(root, &path)?,
            };
            documents.push((path, document));
        }
        cursor += 1;
    }
    let catalog = if documents.iter().zip(&metadata).all(|((_, doc), extra)| {
        extra.variables.is_empty()
            && doc.nodes.iter().all(|node| {
                node.condition.rules.is_empty()
                    && node
                        .choices
                        .iter()
                        .all(|choice| choice.condition.rules.is_empty())
            })
    }) {
        Catalog::default()
    } else {
        let bytes = crate::read_bytes(root, Path::new(".dialogue-variables.json"))
            .map_err(io::Error::other)?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)?
    };
    let variable_names: BTreeMap<_, _> = catalog
        .variables
        .iter()
        .map(|(&id, variable)| (id, variable.name.clone()))
        .collect();
    let mut variables = serde_json::Map::new();
    for variable in catalog.variables.values() {
        if metadata[0].variables.contains(&variable.name) {
            variables.insert(
                variable.name.clone(),
                serde_json::to_value(variable.default)?,
            );
        }
    }
    let graph_defaults: serde_json::Map<String, Value> = catalog
        .variables
        .into_values()
        .map(|variable| (variable.name, serde_json::json!(variable.default)))
        .collect();
    let line_id = |extra: &Metadata, node: &Node, index: usize| {
        let id = extra
            .lines
            .get(&node.id)
            .and_then(|metadata| metadata.id.clone())
            .unwrap_or_else(|| format!("#{}", node.id));
        if index == 0 {
            id
        } else {
            format!("@{index}/{id}")
        }
    };
    let starts: BTreeMap<_, _> = documents
        .iter()
        .enumerate()
        .map(|(index, (path, doc))| {
            let start = doc
                .nodes
                .iter()
                .find(|node| node.kind == Kind::Start)
                .unwrap();
            (path.clone(), line_id(&metadata[index], start, index))
        })
        .collect();
    let mut people = BTreeMap::<String, (Character, String)>::new();
    let mut characters = Vec::new();
    let mut lines = Vec::new();
    let start_id = starts[root_path].clone();
    for (index, ((source_path, doc), extra)) in documents.into_iter().zip(metadata).enumerate() {
        let mut ids = BTreeMap::new();
        for node in &doc.nodes {
            if ids.insert(node.id, line_id(&extra, node, index)).is_some() {
                return Err(invalid("Duplicate dialogue node ID"));
            }
        }
        let target = |id: Option<u32>, path: Option<&str>| -> io::Result<String> {
            match (id, path) {
                (Some(id), None) => ids
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| invalid(format!("Missing dialogue node {id}"))),
                (None, Some(path)) => starts
                    .get(path)
                    .cloned()
                    .ok_or_else(|| invalid(format!("Missing dialogue {path}"))),
                (None, None) => Ok(String::new()),
                _ => Err(invalid("Multiple targets on a dialogue output")),
            }
        };
        let mut metadata = extra.lines;
        let prefix = localization::prefix(root, &source_path);
        for mut node in doc.nodes {
            let extra = metadata.remove(&node.id).unwrap_or_default();
            let id = ids[&node.id].clone();
            let node_key = format!("{prefix}/{}", node.id);
            let keys = localization::choice_keys(root, &prefix, &node);
            let translated = locale.text(&format!("{node_key}/text"), &node.text);
            if translated != node.text {
                node.set_text(translated.to_owned());
            }
            let mut line = DialogueLine {
                id: id.clone(),
                source: Some((source_path.clone(), node.id)),
                jump: node.kind == Kind::Jump,
                text: node.text,
                sound: extra.sound,
                entry_condition: GraphCondition::bind(node.condition, &variable_names),
                text_format: node.text_format,
                text_spans: node.text_spans,
                otherwise: target(node.otherwise, None)?,
                ..Default::default()
            };
            if let Some(speaker) = node.speaker {
                if !people.contains_key(&speaker) {
                    let path = astrae_assets::asset_paths::resolve_asset_path(root, &speaker)?;
                    let source = match draft(&path) {
                        Some(c) => c,
                        None => crate::Content::read(root, Path::new(&path)).map_err(invalid)?,
                    };
                    source.validate().map_err(invalid)?;
                    let crate::Content::Character(person) = source else {
                        return Err(invalid("Expected a character"));
                    };
                    let name = localization::character_name(root, &path, &person, locale);
                    people.insert(speaker.clone(), (person, name));
                }
                let (person, name) = &people[&speaker];
                line.speaker = name.clone();
                if name != &person.name {
                    line.event_speaker = Some(person.name.clone());
                }
                let mut appearance = extra.appearance;
                appearance.portrait = person
                    .portraits
                    .get(node.portrait)
                    .map(|portrait| portrait.path.clone());
                if appearance.portrait.is_some() {
                    appearance.character_name = id.clone();
                    if appearance.display_name.is_empty() {
                        appearance.display_name = name.clone();
                    } else {
                        appearance.display_name = locale
                            .text(&format!("{node_key}/speaker"), &appearance.display_name)
                            .to_owned();
                    }
                    line.character = id.clone();
                    characters.push(appearance);
                }
            }
            let unlabeled_output = matches!(
                node.choices.as_slice(),
                [choice] if choice.text.is_empty() && choice.condition.rules.is_empty()
            );
            line.silent = matches!(node.kind, Kind::Start | Kind::Jump)
                || (line.text.is_empty()
                    && line.speaker.is_empty()
                    && line.sound.is_none()
                    && (node.kind == Kind::End || unlabeled_output || node.choices.is_empty()));
            let mut choices = node.choices.into_iter();
            if node.kind == Kind::Jump {
                line.next_id = target(None, node.dialogue.as_deref())?;
            } else if node.kind == Kind::Start || unlabeled_output {
                if let Some(choice) = choices.next() {
                    line.next_id = target(choice.target, choice.dialogue.as_deref())?;
                }
            } else {
                for (choice, key) in choices.zip(keys) {
                    let text = locale.text(&key, &choice.text).to_owned();
                    line.choices.push(DialogueChoice {
                        event_text: (text != choice.text).then_some(choice.text),
                        text,
                        next_id: target(choice.target, choice.dialogue.as_deref())?,
                        graph_condition: GraphCondition::bind(choice.condition, &variable_names),
                        set_variables: choice
                            .target
                            .and_then(|id| extra.effects.get(&id).cloned())
                            .unwrap_or_default(),
                        ..Default::default()
                    });
                }
            }
            lines.push(line);
        }
    }
    let data = DialogueData {
        start_id,
        variables,
        characters,
        lines,
        graph_defaults,
        locale: locale.clone(),
    };
    validate_data(&data).map_err(invalid)?;
    Ok(data)
}
