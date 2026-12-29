//! Draft operations share the graph model, history, compiler and catalogue with the UI.
use super::*;
use crate::documents::Content;
use crate::editor::narrative::{StoryTab, catalog};
use astrae_assets::files;
use astrae_dialogue::{
    Character, Dialogue, NodeKind, Portrait,
    conditions::{Catalog, Value as Var, Variable},
};
use bevy_scene_format::Revision;

mod batch;
mod portraits;
mod validate;
pub(super) use portraits::Change as CharacterChange;
pub(super) use validate::start as check_graph;

fn tab(ed: &Editor, id: u64) -> Result<&StoryTab> {
    ed.stories
        .get(id)
        .ok_or_else(|| reject("wrong_tab", "Откройте вкладку диалога или персонажа"))
}
fn draft(ed: &Editor, id: u64, expected: u64, count: usize) -> Result<&StoryTab> {
    let t = tab(ed, id)?;
    check(t.draft_revision, expected)?;
    ensure!((1..=128).contains(&count), "Нужно от 1 до 128 операций");
    if t.graph.preview.is_some()
        || t.graph.text_edit.is_some()
        || t.popup.is_some()
        || t.graph.link.is_some()
    {
        return Err(reject("busy", "Завершите ввод или предпросмотр вкладки"));
    }
    Ok(t)
}
fn commit(ed: &mut Editor, id: u64, content: Content) -> Result<Value> {
    content.validate().map_err(anyhow::Error::msg)?;
    let t = ed
        .stories
        .tabs
        .iter_mut()
        .find(|t| t.id == id)
        .context("Вкладка закрыта")?;
    if content != t.content {
        t.checkpoint();
        t.content = content;
        t.graph.focus_node = None;
        match &t.content {
            Content::Dialogue(d) if d.node(t.selected).is_none() => {
                t.selected = d
                    .nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Start)
                    .unwrap()
                    .id;
            }
            Content::Character(_) => ed.stories.people.clear(),
            _ => {}
        }
    }
    Ok(tabs::story(t))
}

trait Sources {
    fn root(&self) -> &Path;
    fn draft_at(&self, path: &Path) -> Option<&Content>;
}
impl Sources for Editor {
    fn root(&self) -> &Path {
        &self.root
    }
    fn draft_at(&self, path: &Path) -> Option<&Content> {
        self.stories
            .tabs
            .iter()
            .find(|t| t.path == path)
            .map(|t| &t.content)
    }
}
fn content_at(ed: &impl Sources, path: &Path) -> Result<Content> {
    if let Some(content) = ed.draft_at(path) {
        return Ok(content.clone());
    }
    Content::read(ed.root(), path).map_err(anyhow::Error::msg)
}
fn typed_path(ed: &impl Sources, raw: &str, is: fn(&Path) -> bool) -> Result<String> {
    let path = assets::existing(ed.root(), raw)?;
    ensure!(
        is(&path) && ed.root().join(&path).is_file(),
        "Неверный тип файла {raw}"
    );
    Ok(rel(&path))
}
fn character(ed: &impl Sources, path: &str, portrait: usize) -> Result<String> {
    let path = typed_path(ed, path, files::is_character)?;
    let Content::Character(c) = content_at(ed, Path::new(&path))? else {
        anyhow::bail!("Ожидался персонаж")
    };
    ensure!(
        portrait < c.portraits.len() || (portrait == 0 && c.portraits.is_empty()),
        "Нет портрета {portrait} в {path}"
    );
    Ok(path)
}

pub(super) fn variable(v: &api::VariableValue) -> Var {
    match *v {
        api::VariableValue::Flag(b) => Var::Flag(b),
        api::VariableValue::Number(i) => Var::Number(i),
    }
}
pub(super) fn same_type(a: Var, b: Var) -> bool {
    std::mem::discriminant(&a) == std::mem::discriminant(&b)
}
pub(super) fn read_catalog(root: &Path) -> Result<(Catalog, Revision)> {
    let path = root.join(".dialogue-variables.json");
    if let Ok(metadata) = path.symlink_metadata() {
        ensure!(
            !assets::is_link(&metadata),
            "Недопустимая ссылка на каталог переменных"
        )
    }
    let before = Revision::read(&path)?;
    let catalog = Catalog::read(root).map_err(anyhow::Error::msg)?;
    if before != Revision::read(&path)? {
        return Err(reject("conflict", "Каталог переменных изменился"));
    }
    Ok((catalog, before))
}
fn variables(ed: &mut Editor, cmd: &Command) -> Result<Reply> {
    let _guard = if matches!(cmd, Command::VariableList(_)) {
        None
    } else {
        Some(crate::files::transfer::Lock::idle(&ed.root)?)
    };
    let (mut next, revision) = read_catalog(&ed.root)?;
    let current = assets::version(revision);
    let (expected, record) = match cmd {
        Command::VariableList(a) => {
            let query = a.query.as_deref().unwrap_or_default().to_lowercase();
            let vars=next.variables.iter().filter(|(_,v)|v.name.to_lowercase().contains(&query))
                .map(|(id,v)|json!({"variable_id":id,"name":v.name,"default":v.default,"type":if matches!(v.default,Var::Flag(_)){"flag"}else{"number"}})).collect::<Vec<_>>();
            return Ok(Reply::ok(
                json!({"catalog_revision":current,"variables":vars}),
            ));
        }
        Command::VariableCreate(a) => (&a.expected_catalog_revision, None),
        Command::VariableSave(a) => (&a.expected_catalog_revision, Some(a)),
        _ => unreachable!(),
    };
    if current != *expected {
        return Err(Rejected(
            "conflict",
            "Каталог переменных изменился".into(),
            json!({"catalog_revision":current}),
        )
        .into());
    }
    let (id, name, default) = if let Some(a) = record {
        let v = next
            .variables
            .get(&a.variable_id)
            .context("Переменная не найдена")?;
        let default = a.default.as_ref().map(variable).unwrap_or(v.default);
        ensure!(
            same_type(v.default, default),
            "Нельзя менять тип переменной"
        );
        ensure!(
            a.default.is_some() || a.name.is_some(),
            "Не указаны изменения переменной"
        );
        (
            a.variable_id,
            checked_label(a.name.as_ref().unwrap_or(&v.name))?,
            default,
        )
    } else {
        let Command::VariableCreate(a) = cmd else {
            unreachable!()
        };
        next.next_id = next
            .next_id
            .max(next.variables.keys().next_back().copied().unwrap_or(0))
            .checked_add(1)
            .context("Закончились ID")?;
        (next.next_id, checked_label(&a.name)?, variable(&a.default))
    };
    if next
        .variables
        .iter()
        .any(|(&i, v)| i != id && v.name.to_lowercase() == name.to_lowercase())
    {
        return Err(reject(
            "name_conflict",
            "Переменная с таким именем уже есть",
        ));
    }
    next.variables.insert(id, Variable { name, default });
    let previous = ed.stories.catalog_revision.replace(revision);
    if let Err(e) = catalog::commit(&ed.root, &mut ed.stories, next) {
        ed.stories.catalog_revision = previous;
        return Err(e);
    }
    let version = assets::version(ed.stories.catalog_revision.unwrap());
    let mut r = Reply::ok(
        json!({"variable_id":id,"catalog_revision":version,"variable":ed.stories.catalog.variables[&id]}),
    );
    r.effects = json!({"written_files":[".dialogue-variables.json"]});
    Ok(r)
}

pub(super) fn run(ed: &mut Editor, cmd: &Command) -> Result<Reply> {
    use Command::*;
    match cmd {
        VariableList(_) | VariableCreate(_) | VariableSave(_) => variables(ed, cmd),
        CharacterGet(a) => {
            let t = tab(ed, a.tab_id)?;
            let Content::Character(c) = &t.content else {
                return Err(reject("wrong_tab", "Ожидался персонаж"));
            };
            let mut data = tabs::story(t);
            data["description"] = json!(c.description);
            data["portraits"] = Value::Array(
                c.portraits
                    .iter()
                    .enumerate()
                    .map(|(i, p)| json!({"index":i,"path":p.path,"label":p.label,"uid":p.uid}))
                    .collect(),
            );
            Ok(Reply::ok(data))
        }
        DialogueGet(a) => {
            let t = tab(ed, a.tab_id)?;
            let Content::Dialogue(d) = &t.content else {
                return Err(reject("wrong_tab", "Ожидался диалог"));
            };
            let mut data = tabs::story(t);
            let items = d
                .nodes
                .iter()
                .filter(|n| a.node_id.is_none_or(|id| id == n.id))
                .collect::<Vec<_>>();
            ensure!(a.node_id.is_none() || !items.is_empty(), "Узел не найден");
            let (items, next) = page(
                &items,
                &format!("{}:{}:{:?}", a.tab_id, t.draft_revision, a.node_id),
                a.cursor.as_deref(),
                a.limit,
            )?;
            data["next_cursor"] = json!(next);
            data["zoom"] = json!(t.graph.zoom);
            data["nodes"] = Value::Array(
                items
                    .iter()
                    .map(|n| {
                        let mut v = json!(n);
                        v["direct"] = json!(n.has_direct_output());
                        v["answer_count"] = json!(if n.kind == NodeKind::Line {
                            n.answers().len()
                        } else {
                            0
                        });
                        v["has_otherwise"] = json!(n.has_otherwise());
                        v
                    })
                    .collect(),
            );
            Ok(Reply::ok(data))
        }
        DialogueEdit(a) => batch::edit(ed, a),
        _ => unreachable!(),
    }
}
