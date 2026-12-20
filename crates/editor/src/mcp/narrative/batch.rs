use super::*;
use api::{DialogueOp as Op, Key};
use astrae_dialogue::{Condition, DialogueNode, OTHERWISE, conditions::Operator};
use std::collections::{BTreeMap, BTreeSet};

struct Batch {
    doc: Dialogue,
    vars: Catalog,
    original: BTreeSet<u32>,
    created: BTreeMap<String, u32>,
    ports: BTreeMap<u32, Vec<Key>>,
    touched: BTreeSet<u32>,
}

impl Batch {
    fn new(doc: &Dialogue, vars: Catalog) -> Self {
        let ports = doc
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Line)
            .map(|n| {
                (
                    n.id,
                    (0..n.answers().len())
                        .map(|i| Key::Index(i as u32))
                        .collect(),
                )
            })
            .collect();
        Self {
            doc: doc.clone(),
            vars,
            original: doc.nodes.iter().map(|n| n.id).collect(),
            created: BTreeMap::new(),
            ports,
            touched: BTreeSet::new(),
        }
    }
    fn id(&self, key: &Key) -> Result<u32> {
        let id = match key {
            Key::Index(i) => {
                ensure!(self.original.contains(i), "Нет исходного узла {i}");
                *i
            }
            Key::Name(s) => *self.created.get(s).context("Неизвестный ключ узла")?,
        };
        ensure!(self.doc.node(id).is_some(), "Узел {id} удалён");
        Ok(id)
    }
    fn node(&mut self, id: u32) -> &mut DialogueNode {
        self.touched.insert(id);
        self.doc.node_mut(id).unwrap()
    }
    fn answer(&self, id: u32, key: &Key) -> Result<usize> {
        self.ports
            .get(&id)
            .and_then(|keys| keys.iter().position(|k| k == key))
            .context("Ответ не найден")
    }
    fn port(&self, id: u32, answer: &Option<Key>, otherwise: Option<bool>) -> Result<usize> {
        let node = self.doc.node(id).unwrap();
        let index = if otherwise == Some(true) {
            ensure!(answer.is_none(), "Выберите один выход");
            OTHERWISE
        } else if let Some(k) = answer {
            self.answer(id, k)?
        } else {
            ensure!(
                node.has_direct_output() || node.kind == NodeKind::Start,
                "Укажите ответ или «Иначе»"
            );
            0
        };
        ensure!(node.output_exists(index), "Выход не существует");
        Ok(index)
    }
    fn add(&mut self, kind: NodeKind) -> Result<u32> {
        ensure!(self.doc.nodes.len() < 2000, "Достигнут предел числа узлов");
        let free = (0..=u32::MAX)
            .rev()
            .find(|i| self.doc.node(*i).is_none())
            .unwrap();
        let id = self.doc.add(kind, free);
        self.original.remove(&id);
        self.touched.insert(id);
        if kind == NodeKind::Line {
            self.ports.insert(id, Vec::new());
        }
        Ok(id)
    }
    fn apply(&mut self, ed: &Editor, op: &Op) -> Result<()> {
        use Op::*;
        let link_path = |s: &str| typed_path(ed, s, files::is_dialogue);
        match op {
            SetTitle { title } => self.doc.title = checked_label(title)?,
            AddNode {
                key,
                kind,
                position,
                text,
                dialogue,
            } => {
                ensure!(
                    checked_label(key)? == *key && !self.created.contains_key(key),
                    "Ключ узла занят"
                );
                let kind = match kind {
                    api::NodeKind::Line => NodeKind::Line,
                    api::NodeKind::End => NodeKind::End,
                    api::NodeKind::Jump => NodeKind::Jump,
                };
                let id = self.add(kind)?;
                self.created.insert(key.clone(), id);
                let n = self.node(id);
                n.position = *position;
                if let Some(text) = text {
                    n.set_text(text.clone())
                }
                if let Some(path) = dialogue {
                    ensure!(kind == NodeKind::Jump, "Путь нужен для перехода");
                    n.dialogue = Some(link_path(path)?)
                }
            }
            MoveNode { node_id, position } => {
                let id = self.id(node_id)?;
                self.node(id).position = *position
            }
            DeleteNode { node_id } => {
                let id = self.id(node_id)?;
                ensure!(
                    self.doc.node(id).unwrap().kind != NodeKind::Start,
                    "Начало нельзя удалить"
                );
                self.touched.extend(
                    self.doc
                        .nodes
                        .iter()
                        .filter(|n| n.output_targets().any(|(_, j)| j == id))
                        .map(|n| n.id),
                );
                self.touched.insert(id);
                self.original.remove(&id);
                self.created.retain(|_, v| *v != id);
                self.ports.remove(&id);
                self.doc.delete(id);
            }
            SetText {
                node_id,
                text,
                format,
                spans,
            } => {
                let id = self.id(node_id)?;
                let n = self.node(id);
                ensure!(
                    matches!(n.kind, NodeKind::Line | NodeKind::End),
                    "Узел без текста"
                );
                n.set_text(text.clone());
                if let Some(value) = format {
                    n.text_format =
                        serde_json::from_value::<astrae_dialogue::TextFormat>(value.clone())?
                            .normalized();
                }
                if let Some(values) = spans {
                    let spans = serde_json::from_value::<Vec<astrae_dialogue::text::TextSpan>>(
                        json!(values),
                    )?;
                    ensure!(
                        spans.iter().all(|s| s.start < s.end
                            && text.is_char_boundary(s.start)
                            && text.is_char_boundary(s.end)),
                        "Некорректный диапазон текста в байтах UTF-8"
                    );
                    n.text_spans = astrae_dialogue::text::compact(text, &n.text_format, &spans);
                }
            }
            SetJump { node_id, dialogue } => {
                let id = self.id(node_id)?;
                let n = self.node(id);
                ensure!(n.kind == NodeKind::Jump, "Ожидался узел перехода");
                n.dialogue = Some(link_path(dialogue)?)
            }
            SetSpeaker {
                node_id,
                speaker,
                portrait,
            } => {
                let id = self.id(node_id)?;
                let n = self.node(id);
                ensure!(
                    n.kind == NodeKind::Line,
                    "Говорящего можно задать только реплике"
                );
                n.portrait = portrait.unwrap_or(0);
                ensure!(
                    speaker.is_some() || n.portrait == 0,
                    "Некому назначить портрет"
                );
                n.speaker = speaker
                    .as_deref()
                    .map(|s| character(ed, s, n.portrait))
                    .transpose()?;
            }
            AddAnswer { node_id, key, text } => {
                let id = self.id(node_id)?;
                let keys = self
                    .ports
                    .get_mut(&id)
                    .context("Ответы можно добавлять к реплике")?;
                let name = Key::Name(checked_label(key)?);
                ensure!(
                    key.trim() == key && !keys.contains(&name),
                    "Ключ ответа занят"
                );
                keys.push(name);
                let n = self.node(id);
                n.add_answer();
                n.choices.last_mut().unwrap().text = checked_label(text)?;
            }
            SetAnswer {
                node_id,
                answer,
                text,
            } => {
                let id = self.id(node_id)?;
                let i = self.answer(id, answer)?;
                self.node(id).choices[i].text = checked_label(text)?;
            }
            MoveAnswer {
                node_id,
                answer,
                to,
            } => {
                let id = self.id(node_id)?;
                let i = self.answer(id, answer)?;
                ensure!(
                    self.node(id).move_answer(i, *to),
                    "Некорректная позиция ответа"
                );
                let keys = self.ports.get_mut(&id).unwrap();
                let key = keys.remove(i);
                keys.insert(*to, key);
            }
            DeleteAnswer { node_id, answer } => {
                let id = self.id(node_id)?;
                let i = self.answer(id, answer)?;
                self.node(id).remove_answer(i);
                let len = self.doc.node(id).unwrap().answers().len();
                let keys = self.ports.get_mut(&id).unwrap();
                keys.remove(i);
                keys.truncate(len);
            }
            SetCondition {
                node_id,
                answer,
                condition,
            } => {
                let id = self.id(node_id)?;
                let condition = serde_json::from_value::<Condition>(json!(condition))?;
                validate_condition(&self.vars, &condition)?;
                if let Some(key) = answer {
                    let index = self.answer(id, key)?;
                    self.node(id).choices[index].condition = condition;
                } else {
                    let n = self.node(id);
                    ensure!(
                        matches!(n.kind, NodeKind::Line | NodeKind::Jump),
                        "Для этого узла нет условий"
                    );
                    n.condition = condition;
                    if !n.has_otherwise() {
                        n.otherwise = None
                    }
                }
            }
            Link {
                node_id,
                answer,
                otherwise,
                target,
                dialogue,
            } => {
                let id = self.id(node_id)?;
                let port = self.port(id, answer, *otherwise)?;
                let to = match (target, dialogue) {
                    (Some(k), None) => self.id(k)?,
                    (None, Some(path)) => {
                        let path = link_path(path)?;
                        let jump = self.add(NodeKind::Jump)?;
                        let pos = self.doc.node(id).unwrap().position;
                        let n = self.node(jump);
                        n.position = [pos[0] + 440., pos[1]];
                        n.dialogue = Some(path);
                        jump
                    }
                    _ => anyhow::bail!("Нужна ровно одна цель перехода"),
                };
                ensure!(
                    self.doc.node(to).unwrap().kind != NodeKind::Start,
                    "Нельзя соединить выход с началом"
                );
                self.node(id).set_output(port, Some(to));
            }
            Unlink {
                node_id,
                answer,
                otherwise,
            } => {
                let id = self.id(node_id)?;
                let port = self.port(id, answer, *otherwise)?;
                self.node(id).set_output(port, None);
            }
        }
        Ok(())
    }
}

pub(super) fn validate_condition(catalog: &Catalog, condition: &Condition) -> Result<()> {
    for rule in &condition.rules {
        let v = catalog
            .variables
            .get(&rule.variable)
            .with_context(|| format!("Нет переменной {}", rule.variable))?;
        ensure!(
            same_type(v.default, rule.value),
            "Неверный тип переменной {}",
            v.name
        );
        ensure!(
            matches!(rule.value, Var::Number(_))
                || matches!(rule.operator, Operator::Eq | Operator::Ne),
            "К флагу применимы eq и ne"
        );
    }
    Ok(())
}

pub(super) fn edit(ed: &mut Editor, a: &api::DialogueEdit) -> Result<Reply> {
    let t = draft(ed, a.tab_id, a.expected_revision, a.ops.len())?;
    let Content::Dialogue(d) = &t.content else {
        return Err(reject("wrong_tab", "Ожидался диалог"));
    };
    let mut batch = Batch::new(d, read_catalog(&ed.root)?.0);
    for (i, op) in a.ops.iter().enumerate() {
        batch.apply(ed, op).map_err(|e| invalid_op(i, e))?;
    }
    let warnings = validate::warnings(&t.path, &batch.doc);
    let mut data = commit(ed, a.tab_id, Content::Dialogue(batch.doc))?;
    data["created"] = json!(batch.created);
    data["changed_nodes"] = json!(batch.touched);
    data["warnings"] = json!(warnings);
    Ok(Reply::ok(data))
}
