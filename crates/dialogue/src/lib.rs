//! Portable narrative documents. Paths are relative to the project's asset root.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
pub mod text;
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::Path,
};
pub use text::{TextAlign, TextFormat};

pub mod conditions;
pub mod localization;
pub use conditions::{Condition, OTHERWISE};

pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dialogue {
    pub version: u32,
    pub title: String,
    pub nodes: Vec<DialogueNode>,
    #[serde(flatten)]
    pub extensions: std::collections::BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Start,
    Line,
    End,
    Jump,
}

impl NodeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Начало",
            Self::Line => "Реплика",
            Self::End => "Завершение",
            Self::Jump => "Переход",
        }
    }
}

/// Location stays separate from the message so editors can reveal the
/// exact row even when the answer is below the visible part of the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeWarning {
    pub node: u32,
    pub kind: NodeKind,
    pub answer: Option<usize>,
    pub message: String,
}

impl std::fmt::Display for NodeWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} #{} · {}", self.kind.label(), self.node, self.message)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DialogueNode {
    pub id: u32,
    pub kind: NodeKind,
    pub position: [f32; 2],
    #[serde(default)]
    pub speaker: Option<String>,
    #[serde(default)]
    pub portrait: usize,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialogue: Option<String>,
    #[serde(default, skip_serializing_if = "TextFormat::is_default")]
    pub text_format: TextFormat,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_spans: Vec<text::TextSpan>,
    pub choices: Vec<Choice>,
    #[serde(default, skip_serializing_if = "Condition::is_empty")]
    pub condition: Condition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otherwise: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub text: String,
    #[serde(default, skip_serializing_if = "Condition::is_empty")]
    pub condition: Condition,
    pub target: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialogue: Option<String>,
}

impl DialogueNode {
    pub fn has_direct_output(&self) -> bool {
        self.kind == NodeKind::Line
            && match self.choices.as_slice() {
                [] => true,
                // .dialog stores a connected continuation as a lone unlabeled choice.
                [choice] => choice.text.is_empty() && choice.condition.is_empty(),
                _ => false,
            }
    }

    pub fn answers(&self) -> &[Choice] {
        if self.has_direct_output() {
            &[]
        } else {
            &self.choices
        }
    }

    pub fn set_text(&mut self, next: String) {
        self.text_spans = text::remap(&self.text, &next, &self.text_format, &self.text_spans);
        self.text = next;
    }

    pub fn move_answer(&mut self, from: usize, to: usize) -> bool {
        if from >= self.answers().len() || to >= self.answers().len() {
            return false;
        }
        let choice = self.choices.remove(from);
        self.choices.insert(to, choice);
        true
    }

    pub fn add_answer(&mut self) {
        let text = format!("Ответ {}", self.answers().len() + 1);
        if self.has_direct_output()
            && let Some(output) = self.choices.first_mut()
        {
            output.text = text;
        } else {
            self.choices.push(Choice {
                text,
                ..Default::default()
            });
        }
    }

    pub fn remove_answer(&mut self, index: usize) {
        let answer = self.choices.remove(index);
        if self.choices.is_empty() && answer.condition.is_empty() && answer.connected() {
            self.choices.push(Choice {
                target: answer.target,
                dialogue: answer.dialogue,
                ..Default::default()
            });
        }
    }

    pub fn has_otherwise(&self) -> bool {
        self.kind == NodeKind::Jump || self.kind == NodeKind::Line && !self.condition.is_empty()
    }

    pub fn output_exists(&self, index: usize) -> bool {
        if index == OTHERWISE {
            self.has_otherwise()
        } else {
            self.choices.get(index).is_some()
                || (index == 0 && (self.has_direct_output() || self.kind == NodeKind::Start))
        }
    }

    pub fn output_target(&self, index: usize) -> Option<u32> {
        if index == OTHERWISE {
            self.otherwise
        } else {
            self.choices.get(index)?.target
        }
    }

    pub fn output_connected(&self, index: usize) -> bool {
        self.output_target(index).is_some()
            || self.choices.get(index).is_some_and(Choice::connected)
    }

    pub fn output_targets(&self) -> impl Iterator<Item = (usize, u32)> + '_ {
        self.choices
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.target.map(|target| (i, target)))
            .chain(self.otherwise.map(|target| (OTHERWISE, target)))
    }

    pub fn set_output(&mut self, index: usize, target: Option<u32>) {
        if index == OTHERWISE {
            self.otherwise = target;
        } else if let Some(choice) = self.choices.get_mut(index) {
            choice.target = target;
            choice.dialogue = None;
        } else if index == 0 && self.output_exists(0) && target.is_some() {
            self.choices.push(Choice {
                text: if self.kind == NodeKind::Start {
                    "Начать".into()
                } else {
                    String::new()
                },
                target,
                ..Default::default()
            });
        }
    }
}

impl Choice {
    pub fn connected(&self) -> bool {
        self.target.is_some() || self.dialogue.is_some()
    }
}

impl Dialogue {
    pub fn new(title: String) -> Self {
        Self {
            version: VERSION,
            title,
            extensions: Default::default(),
            nodes: vec![DialogueNode {
                id: 0,
                kind: NodeKind::Start,
                position: [64.0, 180.0],
                speaker: None,
                portrait: 0,
                text: String::new(),
                dialogue: None,
                text_format: TextFormat::default(),
                text_spans: Vec::new(),
                condition: Condition::default(),
                otherwise: None,
                choices: vec![Choice {
                    text: "Начать".into(),
                    target: None,
                    condition: Default::default(),
                    dialogue: None,
                }],
            }],
        }
    }
    pub fn node(&self, id: u32) -> Option<&DialogueNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
    pub fn node_mut(&mut self, id: u32) -> Option<&mut DialogueNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }
    pub fn add(&mut self, kind: NodeKind, from: u32) -> u32 {
        self.add_from(kind, from, None)
    }

    pub fn add_from(&mut self, kind: NodeKind, from: u32, output: Option<usize>) -> u32 {
        let id = self
            .nodes
            .iter()
            .map(|n| n.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .unwrap_or_else(|| (1..u32::MAX).find(|id| self.node(*id).is_none()).unwrap());
        let source = self.node(from);
        let mut position = source.map_or([380.0, 180.0], |n| {
            [
                n.position[0] + if kind == NodeKind::Jump { 440.0 } else { 320.0 },
                n.position[1],
            ]
        });
        while self.nodes.iter().any(|n| {
            (n.position[0] - position[0]).abs() < if kind == NodeKind::Jump { 380.0 } else { 260.0 }
                && (n.position[1] - position[1]).abs() < 200.0
        }) {
            position[1] += 230.0;
        }
        if let Some(source) = self.node_mut(from)
            && let Some(index) = output.or_else(|| {
                if kind == NodeKind::Jump {
                    return None;
                }
                if source.has_direct_output()
                    || source.kind == NodeKind::Start && source.choices.is_empty()
                {
                    return (!source.output_connected(0)).then_some(0);
                }
                source.choices.iter().position(|choice| !choice.connected())
            })
        {
            source.set_output(index, Some(id));
        }
        self.nodes.push(DialogueNode {
            id,
            kind,
            position,
            speaker: None,
            portrait: 0,
            text: if kind == NodeKind::End {
                "Конец разговора"
            } else {
                "Новая реплика"
            }
            .into(),
            dialogue: None,
            text_format: TextFormat::default(),
            text_spans: Vec::new(),
            condition: Condition::default(),
            otherwise: None,
            choices: Vec::new(),
        });
        id
    }
    fn migrate_jumps(&mut self) {
        let links: Vec<_> = self
            .nodes
            .iter()
            .flat_map(|node| {
                node.choices.iter().enumerate().filter_map(|(i, choice)| {
                    choice.dialogue.clone().map(|path| (node.id, i, path))
                })
            })
            .take(2000usize.saturating_sub(self.nodes.len()))
            .collect();
        for (from, index, path) in links {
            let id = self.add(NodeKind::Jump, from);
            self.node_mut(id).unwrap().dialogue = Some(path);
            let choice = &mut self.node_mut(from).unwrap().choices[index];
            choice.dialogue = None;
            choice.target = Some(id);
        }
    }

    pub fn delete(&mut self, id: u32) {
        if self.node(id).is_none_or(|n| n.kind == NodeKind::Start) {
            return;
        }
        self.nodes.retain(|n| n.id != id);
        for node in &mut self.nodes {
            if node.otherwise == Some(id) {
                node.otherwise = None;
            }
            for choice in &mut node.choices {
                if choice.target == Some(id) {
                    choice.target = None;
                }
            }
        }
    }
    /// Cycles are legal; incomplete and unreachable branches remain editable.
    pub fn warnings(&self) -> Vec<String> {
        self.node_warnings()
            .into_iter()
            .map(|warning| warning.to_string())
            .collect()
    }

    /// Keep each diagnostic tied to its source without parsing the localized message.
    pub fn node_warnings(&self) -> Vec<NodeWarning> {
        let mut result = Vec::new();
        let by_id: std::collections::HashMap<_, _> = self.nodes.iter().map(|n| (n.id, n)).collect();
        let mut reachable = HashSet::new();
        let mut pending: Vec<_> = self
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Start)
            .map(|n| n.id)
            .collect();
        while let Some(id) = pending.pop() {
            if !reachable.insert(id) {
                continue;
            }
            if let Some(n) = by_id.get(&id) {
                pending.extend(n.output_targets().map(|(_, target)| target));
            }
        }
        for n in &self.nodes {
            let mut warn = |answer: Option<usize>, message: &str| {
                result.push(NodeWarning {
                    node: n.id,
                    kind: n.kind,
                    answer,
                    message: message.to_owned(),
                });
            };
            if !reachable.contains(&n.id) {
                warn(None, "нода недоступна из начала");
            }
            if n.kind == NodeKind::Jump && n.dialogue.is_none() {
                warn(None, "выберите диалог");
            }
            if n.has_direct_output() && !n.output_connected(0) {
                warn(None, "подключите выход");
            }
            if n.kind == NodeKind::Start && n.choices.is_empty() {
                warn(None, "добавьте переход или завершение");
            }
            if n.kind == NodeKind::Line
                && !n.choices.is_empty()
                && n.choices.iter().all(|c| !c.condition.is_empty())
            {
                warn(None, "оставьте запасной ответ без условия");
            }
            if n.kind == NodeKind::Line && n.has_otherwise() && n.otherwise.is_none() {
                warn(None, "подключите выход «Иначе»");
            }
            for (i, c) in n.answers().iter().enumerate() {
                if !c.connected() {
                    if n.kind == NodeKind::Start && n.choices.len() == 1 {
                        warn(None, "добавьте реплику или подключите выход");
                    } else {
                        warn(Some(i), &format!("ответ {} без перехода", i + 1));
                    }
                }
            }
        }
        result
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err("Неподдерживаемая версия .dialog".into());
        }
        if self.nodes.len() > 2000 {
            return Err("В диалоге больше 2000 узлов".into());
        }
        if self
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Start)
            .count()
            != 1
        {
            return Err("В диалоге должен быть один узел начала".into());
        }
        let ids: HashSet<_> = self.nodes.iter().map(|n| n.id).collect();
        if ids.len() != self.nodes.len() {
            return Err("Повторяющиеся идентификаторы узлов".into());
        }
        for n in &self.nodes {
            if n.position
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1_000_000.0)
            {
                return Err("Некорректное положение узла".into());
            }
            if n.choices
                .iter()
                .any(|c| c.target.is_some_and(|id| !ids.contains(&id)))
            {
                return Err("Переход ссылается на отсутствующий узел".into());
            }
            if n.choices.iter().any(|c| {
                c.dialogue
                    .as_ref()
                    .is_some_and(|path| c.target.is_some() || !valid_dialogue_path(path))
            }) {
                return Err("Переход должен указывать на один файл .dialog внутри ассетов".into());
            }
            if n.otherwise
                .is_some_and(|id| !n.has_otherwise() || !ids.contains(&id))
            {
                return Err("Некорректная запасная связь «Иначе»".into());
            }
            if n.dialogue
                .as_ref()
                .is_some_and(|path| n.kind != NodeKind::Jump || !valid_dialogue_path(path))
            {
                return Err("Некорректный файл перехода".into());
            }
            if matches!(n.kind, NodeKind::End | NodeKind::Jump) && !n.choices.is_empty() {
                return Err("Узел без выходов не может иметь ответов".into());
            }
            if n.speaker.as_ref().is_some_and(|p| !safe_relative(p)) {
                return Err("Путь персонажа должен быть относительно ассетов".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Character {
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub portraits: Vec<Portrait>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Portrait {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    pub label: String,
    pub path: String,
}

fn valid_dialogue_path(path: &str) -> bool {
    safe_relative(path)
        && Path::new(path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dialog"))
}

pub fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(':')
        && !path.starts_with(['/', '\\'])
        && path
            .split(['/', '\\'])
            .all(|s| !s.is_empty() && s != ".." && s != ".")
}

impl Character {
    /// Visit typed project references without traversing arbitrary extensions.
    pub fn visit_asset_paths_mut(&mut self, mut visit: impl FnMut(&mut String)) {
        for p in &mut self.portraits {
            visit(&mut p.path);
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err("Неподдерживаемая версия .dcharacter".into());
        }
        if self.portraits.iter().any(|p| !safe_relative(&p.path)) {
            return Err("Портрет должен находиться внутри ассетов проекта".into());
        }
        Ok(())
    }
}

impl Dialogue {
    /// Visit typed project references without traversing arbitrary extensions.
    pub fn visit_asset_paths_mut(&mut self, mut visit: impl FnMut(&mut String)) {
        for node in &mut self.nodes {
            for path in node
                .speaker
                .iter_mut()
                .chain(node.dialogue.iter_mut())
                .chain(
                    node.choices
                        .iter_mut()
                        .filter_map(|choice| choice.dialogue.as_mut()),
                )
            {
                visit(path);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Dialogue(Dialogue),
    Character(Character),
}
impl Content {
    pub fn title(&self) -> &str {
        match self {
            Self::Dialogue(d) => &d.title,
            Self::Character(c) => &c.name,
        }
    }

    /// Remap both files and entire directory trees. Keep unknown game extensions intact.
    pub fn remap(&mut self, from: &Path, to: &Path) -> bool {
        let mut changed = false;
        let mut update = |path: &mut String| {
            if let Ok(rest) = Path::new(path).strip_prefix(from) {
                let new = if rest.as_os_str().is_empty() {
                    to.to_owned()
                } else {
                    to.join(rest)
                };
                *path = new.to_string_lossy().replace('\\', "/");
                changed = true;
            }
        };
        match self {
            Self::Character(c) => c.visit_asset_paths_mut(&mut update),
            Self::Dialogue(d) => d.visit_asset_paths_mut(&mut update),
        }
        changed
    }
    pub fn read(root: &Path, relative: &Path) -> Result<Self, String> {
        let path = checked_path(root, relative)?;
        if astrae_io::metadata(&path).map_err(|e| e.to_string())?.len() > 8 * 1024 * 1024 {
            return Err("Документ превышает 8 МБ".into());
        }
        let bytes = astrae_io::read(path).map_err(|e| e.to_string())?;
        let mut content = if relative
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dialog"))
        {
            Self::Dialogue(serde_json::from_slice(&bytes).map_err(|e| e.to_string())?)
        } else if relative
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dcharacter"))
        {
            Self::Character(serde_json::from_slice(&bytes).map_err(|e| e.to_string())?)
        } else {
            return Err("Ожидается .dialog или .dcharacter".into());
        };
        content.validate()?;
        if let Self::Character(c) = &mut content {
            let index = astrae_assets::registry::index(root).map_err(|e| e.to_string())?;
            for portrait in &mut c.portraits {
                index.read_ref(&mut portrait.path, &mut portrait.uid);
            }
        }
        if let Self::Dialogue(d) = &mut content {
            d.migrate_jumps();
        }
        Ok(content)
    }
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Dialogue(d) => d.validate(),
            Self::Character(c) => c.validate(),
        }
    }
    pub fn save(&self, root: &Path, relative: &Path) -> Result<(), String> {
        let bytes = self.bytes(root, relative)?;
        atomic_write(&checked_path(root, relative)?, &bytes)
    }
    pub fn bytes(&self, root: &Path, relative: &Path) -> Result<Vec<u8>, String> {
        let ext = match self {
            Self::Dialogue(_) => "dialog",
            Self::Character(_) => "dcharacter",
        };
        if !relative
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            return Err(format!("Ожидается .{ext}"));
        }

        self.validate()?;
        checked_path(root, relative)?;
        let bytes = match self {
            Self::Dialogue(d) => serde_json::to_vec_pretty(d),
            Self::Character(c) => {
                let mut c = c.clone();
                let index = astrae_assets::registry::index(root).map_err(|e| e.to_string())?;
                for portrait in &mut c.portraits {
                    index.save_ref(&mut portrait.path, &mut portrait.uid);
                }
                serde_json::to_vec_pretty(&c)
            }
        }
        .map_err(|e| e.to_string())?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("Документ превышает 8 МБ".into());
        }
        Ok(bytes)
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let write = || -> io::Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(
            path.parent()
                .ok_or_else(|| io::Error::other("Missing parent"))?,
        )?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    };
    write().map_err(|e| e.to_string())
}

pub(crate) fn checked_path(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    if !safe_relative(&relative.to_string_lossy()) {
        return Err("Недопустимый путь документа".into());
    }
    let root = astrae_io::canonicalize(root).map_err(|e| e.to_string())?;
    let path = root.join(relative);
    if path.is_symlink() {
        return Err("Недопустимая ссылка на документ".into());
    }
    let parent = astrae_io::canonicalize(path.parent().ok_or("Нет папки документа")?)
        .map_err(|e| e.to_string())?;
    if !parent.starts_with(&root)
        || (astrae_io::exists(&path)
            && !astrae_io::canonicalize(&path)
                .map_err(|e| e.to_string())?
                .starts_with(&root))
    {
        return Err("Документ находится вне проекта".into());
    }
    Ok(path)
}

pub fn same_asset_path(a: &str, b: &str) -> bool {
    let a = a.replace('\\', "/");
    let b = b.replace('\\', "/");
    if cfg!(windows) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

pub fn create(root: &Path, parent: &Path, character: bool) -> Result<PathBuf, String> {
    let redirects = astrae_assets::asset_paths::Redirects::read(root).map_err(|e| e.to_string())?;
    let (base, ext) = if character {
        ("Новый персонаж", "dcharacter")
    } else {
        ("Новый диалог", "dialog")
    };
    for i in 1..10000 {
        let stem = if i == 1 {
            base.to_string()
        } else {
            format!("{base} {i}")
        };
        let path = parent.join(format!("{stem}.{ext}"));
        if redirects.resolve(&path).map_err(|e| e.to_string())? != path {
            continue;
        }
        let absolute = checked_path(root, &path)?;
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(absolute)
        {
            Ok(mut file) => {
                let bytes = if character {
                    serde_json::to_vec_pretty(&Character {
                        version: VERSION,
                        name: stem,
                        description: String::new(),
                        portraits: vec![],
                    })
                } else {
                    serde_json::to_vec_pretty(&Dialogue::new(stem))
                }
                .map_err(|e| e.to_string())?;
                file.write_all(&bytes)
                    .and_then(|_| file.sync_all())
                    .map_err(|e| e.to_string())?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Не удалось подобрать свободное имя".into())
}

pub mod graph;
pub mod runtime;
use std::sync::Arc;

use anyhow::{Context, Result, bail};

use runtime::DialogueData;

/// Loads and caches dialogue documents by their logical id, e.g. `intro`,
/// `chapter/intro` or a full asset path ending in `.dialog`.
pub struct DialogueLibrary {
    extension: String,
    locale: astrae_assets::localization::Locale,
    root: std::path::PathBuf,
    cache: std::collections::HashMap<String, Arc<DialogueData>>,
}

impl DialogueLibrary {
    pub fn new(root: impl Into<std::path::PathBuf>) -> Self {
        let root = root.into();
        let locale = astrae_assets::localization::Locale::load(&root);
        Self::localized(root, locale)
    }

    pub fn localized(
        root: impl Into<std::path::PathBuf>,
        locale: astrae_assets::localization::Locale,
    ) -> Self {
        Self {
            locale,
            extension: "runtime".into(),
            root: root.into(),
            cache: Default::default(),
        }
    }

    /// Select project-specific line metadata, e.g. sounds and choice effects.
    pub fn with_extension(mut self, name: &str) -> Self {
        self.extension = name.into();
        self.cache.clear();
        self
    }

    pub fn load(&mut self, id: &str) -> Result<Arc<DialogueData>> {
        if let Some(data) = self.cache.get(id) {
            return Ok(data.clone());
        }
        let path = if id.ends_with(".dialog") || id.ends_with(".json") {
            id.to_owned()
        } else {
            format!("dialogue/{id}.dialog")
        };
        if let Some(data) = self.cache.get(&path) {
            return Ok(data.clone());
        }
        let resolved = astrae_assets::asset_paths::resolve_asset_path(&self.root, &path)
            .with_context(|| format!("resolving dialogue {path}"))?;
        let bytes = read_bytes(&self.root, Path::new(&resolved))
            .with_context(|| format!("reading dialogue {path}"))?;
        let data = if path.ends_with(".dialog") {
            graph::compile_localized(
                &self.root,
                &resolved,
                serde_json::from_slice(&bytes).with_context(|| format!("reading graph {path}"))?,
                &self.extension,
                &self.locale,
                |_| None,
            )
            .with_context(|| format!("parsing dialogue {path}"))?
        } else {
            let mut data: DialogueData = serde_json::from_slice(&bytes)
                .with_context(|| format!("parsing dialogue {path}"))?;
            data.locale = self.locale.clone();
            runtime::validate_data(&data)
                .map_err(|error| anyhow::anyhow!("{error}"))
                .with_context(|| format!("validating dialogue {path}"))?;
            data
        };
        if data.lines.is_empty() {
            bail!("dialogue {path} has no lines");
        }
        let data = Arc::new(data);
        self.cache.insert(path, data.clone());
        Ok(data)
    }

    pub fn preload(&mut self, id: &str, asset: &str) -> Result<()> {
        let data = self.load(asset)?;
        self.cache.insert(id.to_owned(), data);
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

fn read_bytes(root: &Path, path: &Path) -> io::Result<Vec<u8>> {
    let file = checked_path(root, path).map_err(io::Error::other)?;
    if astrae_io::metadata(&file)?.len() > 8 * 1024 * 1024 {
        return Err(io::Error::other("Dialogue file exceeds 8 MiB"));
    }
    astrae_io::read(file)
}

#[cfg(test)]
mod tests;
