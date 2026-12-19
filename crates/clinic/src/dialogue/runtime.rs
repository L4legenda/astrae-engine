//! Dialogue state machine. This is a direct port of the Bevy game's runtime:
//! it drives typing, choices, variable assignments, conditions and history,
//! while the Bevy resource/message plumbing is replaced by explicit calls.

use std::collections::HashSet;
use std::io;

use serde::Deserialize;
use serde_json::{Map, Number, Value};

pub const CHARACTERS_PER_SECOND: f32 = 42.0;
const HISTORY_LIMIT: usize = 12;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DialogueData {
    #[serde(default)]
    pub start_id: String,
    #[serde(default)]
    pub variables: Map<String, Value>,
    #[serde(default)]
    pub characters: Vec<DialogueCharacter>,
    pub lines: Vec<DialogueLine>,
    #[serde(skip)]
    pub(crate) graph_defaults: Map<String, Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct DialogueCharacter {
    pub character_name: String,
    pub display_name: String,
    pub portrait: Option<String>,
    pub frame: Option<String>,
    pub frame_insets: [f32; 4],
    pub frame_size: [f32; 2],
    pub tint: [f32; 4],
    pub appear_lift: f32,
}

impl Default for DialogueCharacter {
    fn default() -> Self {
        Self {
            character_name: String::new(),
            display_name: String::new(),
            portrait: None,
            frame: None,
            frame_insets: [18.0, 21.0, 19.0, 27.0],
            frame_size: [0.0, 0.0],
            tint: [1.0; 4],
            appear_lift: 12.0,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DialogueLine {
    pub id: String,
    pub speaker: String,
    pub text: String,
    pub character: String,
    pub next_id: String,
    pub choices: Vec<DialogueChoice>,
    pub branches: Vec<DialogueBranch>,
    pub sound: Option<String>,
    #[serde(skip)]
    pub(crate) entry_condition: crate::dialogue::graph::GraphCondition,
    #[serde(skip)]
    pub(crate) otherwise: String,
    #[serde(skip)]
    pub(crate) silent: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DialogueChoice {
    pub text: String,
    pub next_id: String,
    pub condition: String,
    pub set_variables: Map<String, Value>,
    #[serde(skip)]
    pub(crate) graph_condition: crate::dialogue::graph::GraphCondition,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DialogueBranch {
    pub condition: String,
    pub next_id: String,
}

impl DialogueData {
    fn resolve_line(&self, mut index: usize, variables: &Map<String, Value>) -> Option<usize> {
        for _ in 0..self.lines.len() {
            let line = self.lines.get(index)?;
            let path = if !line.entry_condition.allows(variables) {
                &line.otherwise
            } else if line.silent {
                &line.next_id
            } else {
                return Some(index);
            };
            index = self.line_index(path)?;
        }
        None
    }

    pub(crate) fn line_index(&self, id: &str) -> Option<usize> {
        self.lines.iter().position(|line| line.id == id)
    }

    fn start_index(&self) -> Option<usize> {
        if self.start_id.is_empty() {
            (!self.lines.is_empty()).then_some(0)
        } else {
            self.line_index(&self.start_id)
        }
    }

    fn validate(&self) -> Result<(), String> {
        if self.start_index().is_none() {
            return Err("Dialogue has no valid start line".into());
        }
        let mut ids = HashSet::new();
        for line in &self.lines {
            if line.id.is_empty() || !ids.insert(line.id.as_str()) {
                return Err(format!("Empty or repeated dialogue line id {:?}", line.id));
            }
        }
        for line in &self.lines {
            let targets = [line.next_id.as_str(), line.otherwise.as_str()]
                .into_iter()
                .chain(line.choices.iter().map(|choice| choice.next_id.as_str()))
                .chain(line.branches.iter().map(|branch| branch.next_id.as_str()));
            for target in targets {
                if !target.is_empty() && !ids.contains(target) {
                    return Err(format!(
                        "Line {:?} leads to missing line {target:?}",
                        line.id
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Validate a pre-exported JSON dialogue document (the legacy `.json` form).
pub fn validate_data(data: &DialogueData) -> Result<(), String> {
    data.validate()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialoguePhase {
    Closed,
    Typing,
    Continue,
    Choices,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct DialogueHistoryEntry {
    pub speaker: String,
    pub text: String,
    pub player: bool,
}

#[derive(Clone, Debug)]
pub enum DialogueAction {
    Start {
        id: String,
        data: std::sync::Arc<DialogueData>,
    },
    Advance,
    /// Close a document without choosing an answer or changing its variables.
    Close,
    /// Zero-based index in the visible choices, excluding conditioned-out answers.
    Choose(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogueEvent {
    Started {
        id: String,
    },
    LineShown {
        id: String,
        line_id: String,
        sound: Option<String>,
    },
    TypeTick,
    ChoiceSelected {
        id: String,
        line_id: String,
        speaker: String,
        choice_index: usize,
        text: String,
    },
    Finished {
        id: String,
    },
    Failed {
        id: String,
        error: String,
    },
}

struct Session {
    id: String,
    data: std::sync::Arc<DialogueData>,
    line_index: usize,
    plain_text: String,
    text_length: usize,
    typed: f32,
    visible_characters: usize,
    choices: Vec<usize>,
    history: Vec<DialogueHistoryEntry>,
}

impl Session {
    fn line(&self) -> &DialogueLine {
        &self.data.lines[self.line_index]
    }

    fn phase(&self) -> DialoguePhase {
        if self.visible_characters < self.text_length {
            DialoguePhase::Typing
        } else if self.choices.is_empty() {
            DialoguePhase::Continue
        } else {
            DialoguePhase::Choices
        }
    }

    fn set_visible(&mut self, count: usize, variables: &Map<String, Value>) {
        self.visible_characters = count;
        if count == self.text_length {
            self.choices = self
                .line()
                .choices
                .iter()
                .enumerate()
                .filter_map(|(index, choice)| {
                    (condition_holds(&choice.condition, variables)
                        && choice.graph_condition.allows(variables))
                    .then_some(index)
                })
                .collect();
        }
    }

    fn show(&mut self, index: usize, variables: &Map<String, Value>) -> DialogueEvent {
        self.line_index = index;
        self.plain_text = plain_text(&self.line().text);
        self.text_length = self.plain_text.chars().count();
        self.typed = 0.0;
        self.choices.clear();
        self.set_visible(0, variables);
        DialogueEvent::LineShown {
            id: self.id.clone(),
            line_id: self.line().id.clone(),
            sound: self.line().sound.clone(),
        }
    }

    fn archive(&mut self) {
        self.push_history(DialogueHistoryEntry {
            speaker: self.line().speaker.clone(),
            text: self.plain_text.clone(),
            player: false,
        });
    }

    fn push_history(&mut self, entry: DialogueHistoryEntry) {
        self.history.push(entry);
        if self.history.len() >= HISTORY_LIMIT {
            self.history.remove(0);
        }
    }
}

#[derive(Default)]
pub struct DialogueState {
    session: Option<Session>,
    variables: Map<String, Value>,
    revision: u64,
}

impl DialogueState {
    pub fn is_active(&self) -> bool {
        self.session.is_some()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session.as_ref().map(|session| session.id.as_str())
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn phase(&self) -> DialoguePhase {
        self.session
            .as_ref()
            .map_or(DialoguePhase::Closed, Session::phase)
    }

    pub fn current_line(&self) -> Option<&DialogueLine> {
        self.session.as_ref().map(Session::line)
    }

    pub fn current_character(&self) -> Option<&DialogueCharacter> {
        let session = self.session.as_ref()?;
        let line = session.line();
        [&line.character, &line.speaker]
            .into_iter()
            .filter(|name| !name.is_empty())
            .find_map(|name| {
                session
                    .data
                    .characters
                    .iter()
                    .find(|character| character.character_name == *name)
            })
    }

    pub fn visible_characters(&self) -> usize {
        self.session
            .as_ref()
            .map_or(0, |session| session.visible_characters)
    }

    pub fn plain_text(&self) -> &str {
        self.session
            .as_ref()
            .map_or("", |session| session.plain_text.as_str())
    }

    pub fn history(&self) -> &[DialogueHistoryEntry] {
        self.session
            .as_ref()
            .map_or(&[], |session| session.history.as_slice())
    }

    pub fn choices(&self) -> Vec<&DialogueChoice> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        session
            .choices
            .iter()
            .map(|&index| &session.line().choices[index])
            .collect()
    }

    pub fn choice_is_exit(&self, choice: &DialogueChoice) -> bool {
        choice.next_id.is_empty()
            || self.session.as_ref().is_some_and(|session| {
                session
                    .data
                    .line_index(&choice.next_id)
                    .is_some_and(|index| {
                        let line = &session.data.lines[index];
                        line.silent && line.next_id.is_empty() && line.otherwise.is_empty()
                    })
            })
    }

    pub fn continue_caption(&self) -> &'static str {
        if self.session.as_ref().is_some_and(|session| {
            let line = session.line();
            !line.branches.is_empty()
                || session
                    .data
                    .line_index(&line.next_id)
                    .and_then(|index| session.data.resolve_line(index, &self.variables))
                    .is_some()
        }) {
            "Продолжить"
        } else {
            "Завершить"
        }
    }

    #[cfg(test)]
    pub fn get_variable(&self, name: &str) -> Option<&Value> {
        self.variables.get(name)
    }

    pub fn set_variable(&mut self, name: impl Into<String>, value: impl Into<Value>) {
        self.variables.insert(name.into(), value.into());
    }

    fn start(
        &mut self,
        id: String,
        data: std::sync::Arc<DialogueData>,
        events: &mut Vec<DialogueEvent>,
    ) {
        let Some(index) = data.start_index() else {
            events.push(DialogueEvent::Failed {
                id,
                error: "Dialogue has no valid start line".into(),
            });
            return;
        };
        for (name, value) in &data.variables {
            self.set_variable(name.clone(), value.clone());
        }
        for (name, value) in &data.graph_defaults {
            self.variables
                .entry(name.clone())
                .or_insert_with(|| value.clone());
        }
        let Some(index) = data.resolve_line(index, &self.variables) else {
            events.push(DialogueEvent::Finished { id });
            return;
        };
        let mut session = Session {
            id: id.clone(),
            data,
            line_index: index,
            plain_text: String::new(),
            text_length: 0,
            typed: 0.0,
            visible_characters: 0,
            choices: Vec::new(),
            history: Vec::new(),
        };
        events.push(DialogueEvent::Started { id });
        events.push(session.show(index, &self.variables));
        self.session = Some(session);
        self.revision += 1;
    }

    fn close(&mut self, events: &mut Vec<DialogueEvent>) {
        if let Some(session) = self.session.take() {
            events.push(DialogueEvent::Finished { id: session.id });
            self.revision += 1;
        }
    }

    fn advance(&mut self, events: &mut Vec<DialogueEvent>) {
        let Some(session) = &mut self.session else {
            return;
        };
        match session.phase() {
            DialoguePhase::Typing => {
                session.set_visible(session.text_length, &self.variables);
                self.revision += 1;
            }
            DialoguePhase::Continue => {
                let line = session.line();
                let target = line
                    .branches
                    .iter()
                    .find(|branch| condition_holds(&branch.condition, &self.variables))
                    .map_or(line.next_id.as_str(), |branch| branch.next_id.as_str())
                    .to_owned();
                session.archive();
                self.follow(&target, events);
            }
            DialoguePhase::Choices | DialoguePhase::Closed => {}
        }
    }

    fn choose(&mut self, visible_index: usize, events: &mut Vec<DialogueEvent>) {
        let Some(session) = &mut self.session else {
            return;
        };
        let Some(&choice_index) = session.choices.get(visible_index) else {
            return;
        };
        let choice = session.line().choices[choice_index].clone();
        for (name, value) in choice.set_variables {
            if let Value::String(expression) = value {
                if let Some(value) = evaluate(&expression, &self.variables) {
                    self.variables.insert(name, value);
                }
            } else {
                self.variables.insert(name, value);
            }
        }
        events.push(DialogueEvent::ChoiceSelected {
            id: session.id.clone(),
            line_id: session.line().id.clone(),
            speaker: session.line().speaker.clone(),
            choice_index,
            text: choice.text.clone(),
        });
        session.archive();
        session.push_history(DialogueHistoryEntry {
            speaker: "Вы".into(),
            text: plain_text(&choice.text),
            player: true,
        });
        self.follow(&choice.next_id, events);
    }

    fn follow(&mut self, target: &str, events: &mut Vec<DialogueEvent>) {
        let Some(session) = &mut self.session else {
            return;
        };
        if let Some(index) = session
            .data
            .line_index(target)
            .and_then(|index| session.data.resolve_line(index, &self.variables))
        {
            events.push(session.show(index, &self.variables));
            self.revision += 1;
        } else {
            self.close(events);
        }
    }

    fn tick(&mut self, delta: f32, events: &mut Vec<DialogueEvent>) {
        let Some(session) = &mut self.session else {
            return;
        };
        if session.phase() != DialoguePhase::Typing {
            return;
        }
        session.typed += delta * CHARACTERS_PER_SECOND;
        let next = (session.typed as usize).min(session.text_length);
        if next > session.visible_characters {
            session.set_visible(next, &self.variables);
            if next.is_multiple_of(2) {
                events.push(DialogueEvent::TypeTick);
            }
            self.revision += 1;
        }
    }

    /// Apply one action and collect the resulting events.
    pub fn apply(&mut self, action: DialogueAction, events: &mut Vec<DialogueEvent>) {
        match action {
            DialogueAction::Start { id, data } => {
                if !self.is_active() {
                    self.start(id, data, events);
                }
            }
            DialogueAction::Advance => self.advance(events),
            DialogueAction::Close => self.close(events),
            DialogueAction::Choose(index) => self.choose(index, events),
        }
    }

    /// Advance typing animation.
    pub fn update(&mut self, delta: f32, events: &mut Vec<DialogueEvent>) {
        self.tick(delta, events);
    }

    /// Number of dialogue events of type `Started`/`LineShown` usually means
    /// a new line started; callers can pass their own event list.
    pub fn stop(&mut self) {
        self.session = None;
    }
}

/// Parse text with editor tags (`[color=red]...[/color]`, etc.) into the plain
/// string used for typing. The display layer uses `text_runs` for styling.
pub fn plain_text(mut text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    while let Some((prefix, suffix)) = text.split_once('[') {
        plain.push_str(prefix);
        let Some((tag, remaining)) = suffix.split_once(']') else {
            plain.push('[');
            plain.push_str(suffix);
            return plain;
        };
        let name = tag.trim_start_matches('/').split('=').next().unwrap_or("");
        if !matches!(name, "b" | "i" | "s" | "u" | "color") {
            plain.push('[');
            plain.push_str(tag);
            plain.push(']');
        }
        text = remaining;
    }
    plain.push_str(text);
    plain
}

/// Split editor text into `(run, red)` segments, mirroring the original view.
pub fn text_runs(mut text: &str) -> Vec<(String, bool)> {
    let mut runs = Vec::new();
    let mut red = false;
    while let Some(open) = text.find('[') {
        let Some(end) = text[open..].find(']').map(|end| open + end) else {
            break;
        };
        let tag = &text[open + 1..end];
        if open > 0 {
            runs.push((text[..open].to_owned(), red));
        }
        match tag {
            "color=red" | "color=#ff0000" => red = true,
            "/color" => red = false,
            "b" | "/b" | "i" | "/i" => {}
            _ => runs.push((text[open..=end].to_owned(), red)),
        }
        text = &text[end + 1..];
    }
    if !text.is_empty() {
        runs.push((text.to_owned(), red));
    }
    runs
}

pub fn condition_holds(condition: &str, variables: &Map<String, Value>) -> bool {
    if condition.trim().is_empty() {
        return true;
    }
    if let Some(value) = evaluate(condition, variables) {
        return truthy(&value);
    }
    false
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

fn evaluate(expression: &str, variables: &Map<String, Value>) -> Option<Value> {
    let expression = expression.trim();
    if let Some(value) = operand(expression, variables) {
        return Some(value);
    }
    if let Some(name) = expression.strip_prefix("not ") {
        return evaluate(name, variables).map(|value| Value::Bool(!truthy(&value)));
    }
    for operator in [">=", "<=", "==", "!=", ">", "<"] {
        if let Some((left, right)) = expression.split_once(operator) {
            let left = evaluate(left, variables)?;
            let right = evaluate(right, variables)?;
            let result = match operator {
                "==" => left == right,
                "!=" => left != right,
                ">=" => left.as_f64()? >= right.as_f64()?,
                "<=" => left.as_f64()? <= right.as_f64()?,
                ">" => left.as_f64()? > right.as_f64()?,
                "<" => left.as_f64()? < right.as_f64()?,
                _ => return None,
            };
            return Some(Value::Bool(result));
        }
    }
    if let Some((left, right)) = expression.rsplit_once('+') {
        let left = evaluate(left, variables)?;
        let right = evaluate(right, variables)?;
        if let (Some(left), Some(right)) = (left.as_i64(), right.as_i64()) {
            return left.checked_add(right).map(Value::from);
        }
        return Number::from_f64(left.as_f64()? + right.as_f64()?).map(Value::Number);
    }
    None
}

fn operand(text: &str, variables: &Map<String, Value>) -> Option<Value> {
    variables.get(text).cloned().or_else(|| {
        serde_json::from_str::<Value>(text)
            .ok()
            .filter(|value| !value.is_array() && !value.is_object())
    })
}

/// Error type for graph loading, kept close to the original loader.
pub fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
