//! Reads the editor's `.dialog` graph format and adapts it to the runtime
//! dialogue model. Linked documents, character files and the variable catalog
//! are read synchronously from the asset directory.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::runtime::*;

#[derive(Deserialize)]
struct Document {
    version: u32,
    nodes: Vec<Node>,
    #[serde(default)]
    clinic: Clinic,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Clinic {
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

#[derive(Deserialize)]
struct Node {
    id: u32,
    kind: Kind,
    speaker: Option<String>,
    #[serde(default)]
    portrait: usize,
    text: String,
    choices: Vec<Choice>,
    #[serde(default)]
    condition: GraphCondition,
    otherwise: Option<u32>,
    dialogue: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Start,
    Line,
    End,
    Jump,
}

#[derive(Deserialize)]
struct Choice {
    text: String,
    target: Option<u32>,
    dialogue: Option<String>,
    #[serde(default)]
    condition: GraphCondition,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct GraphCondition {
    pub(crate) any: bool,
    pub(crate) rules: Vec<Rule>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Rule {
    variable: u64,
    #[serde(skip)]
    name: String,
    operator: Operator,
    value: Value,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operator {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl GraphCondition {
    fn bind(&mut self, names: &BTreeMap<u64, String>) {
        for rule in &mut self.rules {
            if let Some(name) = names.get(&rule.variable) {
                rule.name.clone_from(name);
            }
        }
    }

    pub(crate) fn allows(&self, values: &serde_json::Map<String, Value>) -> bool {
        let matches = |rule: &Rule| {
            let Some(actual) = values.get(&rule.name) else {
                return false;
            };
            match (actual, &rule.value) {
                (Value::Bool(a), Value::Bool(b)) => match rule.operator {
                    Operator::Eq => a == b,
                    Operator::Ne => a != b,
                    _ => false,
                },
                _ => {
                    let Some((a, b)) = actual.as_i64().zip(rule.value.as_i64()) else {
                        return false;
                    };
                    match rule.operator {
                        Operator::Eq => a == b,
                        Operator::Ne => a != b,
                        Operator::Lt => a < b,
                        Operator::Le => a <= b,
                        Operator::Gt => a > b,
                        Operator::Ge => a >= b,
                    }
                }
            }
        };
        if self.any && !self.rules.is_empty() {
            self.rules.iter().any(matches)
        } else {
            self.rules.iter().all(matches)
        }
    }
}

#[derive(Deserialize)]
struct Character {
    name: String,
    #[serde(default)]
    portraits: Vec<Portrait>,
}

#[derive(Deserialize)]
struct Portrait {
    path: String,
}

#[derive(Default, Deserialize)]
struct Catalog {
    #[serde(default)]
    variables: BTreeMap<u64, Variable>,
}

#[derive(Deserialize)]
struct Variable {
    name: String,
    default: Value,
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
    let resolved = crate::asset_paths::resolve_asset_path(root, path).map_err(io::Error::other)?;
    let bytes = std::fs::read(root.join(&resolved)).map_err(io::Error::other)?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

/// Parse the root document plus everything it links to.
pub fn load(root: &Path, root_path: &str, bytes: &[u8]) -> io::Result<DialogueData> {
    let mut documents = vec![(
        root_path.to_owned(),
        serde_json::from_slice::<Document>(bytes)?,
    )];
    let mut known = HashSet::from([root_path.to_owned()]);
    let mut cursor = 0;
    while cursor < documents.len() {
        let doc = &documents[cursor].1;
        let starts = doc
            .nodes
            .iter()
            .filter(|node| node.kind == Kind::Start)
            .count();
        if doc.version != 1 || starts != 1 || doc.nodes.len() > 2000 {
            return Err(invalid(
                "Expected a version 1 graph with one Start node and at most 2000 nodes",
            ));
        }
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
            if documents.len() >= 64 || !path.ends_with(".dialog") {
                return Err(invalid(format!(
                    "Invalid or excessive linked dialogue: {path}"
                )));
            }
            let document: Document = read(root, &path)?;
            documents.push((path, document));
        }
        cursor += 1;
    }
    let doc = &documents[0].1;
    let catalog = if documents.iter().all(|(_, doc)| {
        doc.clinic.variables.is_empty()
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
        let bytes =
            std::fs::read(root.join(".dialogue-variables.json")).map_err(io::Error::other)?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)?
    };
    let variable_names: BTreeMap<_, _> = catalog
        .variables
        .iter()
        .map(|(&id, variable)| (id, variable.name.clone()))
        .collect();
    let mut variables = serde_json::Map::new();
    for variable in catalog.variables.values() {
        if doc.clinic.variables.contains(&variable.name) {
            variables.insert(variable.name.clone(), variable.default.clone());
        }
    }
    let graph_defaults: serde_json::Map<String, Value> = catalog
        .variables
        .into_values()
        .map(|variable| (variable.name, variable.default))
        .collect();
    let line_id = |doc: &Document, node: &Node, index: usize| {
        let id = doc
            .clinic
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
            (path.clone(), line_id(doc, start, index))
        })
        .collect();
    let mut people = BTreeMap::<String, Character>::new();
    let mut characters = Vec::new();
    let mut lines = Vec::new();
    let start_id = starts[root_path].clone();
    for (index, (_, doc)) in documents.into_iter().enumerate() {
        let mut ids = BTreeMap::new();
        for node in &doc.nodes {
            if ids.insert(node.id, line_id(&doc, node, index)).is_some() {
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
        let mut metadata = doc.clinic.lines;
        for node in doc.nodes {
            let extra = metadata.remove(&node.id).unwrap_or_default();
            let id = ids[&node.id].clone();
            let mut line = DialogueLine {
                id: id.clone(),
                text: node.text,
                sound: extra.sound,
                entry_condition: node.condition,
                otherwise: target(node.otherwise, None)?,
                ..Default::default()
            };
            line.entry_condition.bind(&variable_names);
            if let Some(speaker) = node.speaker {
                if !people.contains_key(&speaker) {
                    let person: Character = read(root, &speaker)?;
                    people.insert(speaker.clone(), person);
                }
                let person = &people[&speaker];
                line.speaker = person.name.clone();
                let mut appearance = extra.appearance;
                appearance.portrait = person
                    .portraits
                    .get(node.portrait)
                    .map(|portrait| portrait.path.clone());
                if appearance.portrait.is_some() {
                    appearance.character_name = id.clone();
                    if appearance.display_name.is_empty() {
                        appearance.display_name = person.name.clone();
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
                    && (node.kind == Kind::End || unlabeled_output));
            let mut choices = node.choices.into_iter();
            if node.kind == Kind::Jump {
                line.next_id = target(None, node.dialogue.as_deref())?;
            } else if node.kind == Kind::Start || unlabeled_output {
                if let Some(choice) = choices.next() {
                    line.next_id = target(choice.target, choice.dialogue.as_deref())?;
                }
            } else {
                for mut choice in choices {
                    choice.condition.bind(&variable_names);
                    line.choices.push(DialogueChoice {
                        text: choice.text,
                        next_id: target(choice.target, choice.dialogue.as_deref())?,
                        graph_condition: choice.condition,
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
    Ok(DialogueData {
        start_id,
        variables,
        characters,
        lines,
        graph_defaults,
    })
}
