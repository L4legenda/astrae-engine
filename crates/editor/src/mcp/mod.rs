//! Editor-thread command dispatch. No rendering or game code depends on this module.
use crate::{app::Workspace, editor::Editor};
use anyhow::{Context, Result, ensure};
use api::{Command, Reply, Status};
use astrae_editor_protocol as api;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

mod assets;
mod bridge;
mod jobs;
mod narrative;
mod scene;
mod tabs;
mod testing;
#[cfg(test)]
#[path = "../../../../ai-tests/editor/checks/mcp.rs"]
mod tests;
pub(crate) use bridge::Bridge;
pub(crate) use testing::{Shot, Tests, inspect, worker};

#[derive(Debug)]
struct Rejected(&'static str, String, Value);
impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for Rejected {}

fn reject(code: &'static str, message: impl ToString) -> anyhow::Error {
    Rejected(code, message.to_string(), json!({})).into()
}
fn failure(error: anyhow::Error) -> Reply {
    let message = format!("{error:#}");
    if let Some(Rejected(code, _, details)) = error.downcast_ref::<Rejected>() {
        let mut reply = Reply::failed(code, message);
        reply.data = details.clone();
        reply
    } else {
        Reply::failed("invalid_operation", message)
    }
}
fn invalid_op(index: usize, err: anyhow::Error) -> anyhow::Error {
    let code = err
        .downcast_ref::<Rejected>()
        .map_or("invalid_operation", |e| e.0);
    Rejected(
        code,
        format!("ops[{index}]: {err:#}"),
        json!({"op_index":index}),
    )
    .into()
}
fn check(actual: u64, expected: u64) -> Result<()> {
    if actual != expected {
        return Err(Rejected(
            "conflict",
            "Версия вкладки изменилась".into(),
            json!({"revision":actual,"expected_revision":expected}),
        )
        .into());
    }
    Ok(())
}
fn checked_label(raw: &str) -> Result<String> {
    let value = raw.trim();
    ensure!(
        !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control),
        "Укажите непустое имя"
    );
    Ok(value.into())
}
fn rel(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn page<'a, T>(
    items: &'a [T],
    rev: &str,
    cursor: Option<&str>,
    limit: Option<u32>,
) -> Result<(&'a [T], Option<String>)> {
    let start = if let Some(cursor) = cursor {
        let (version, n) = cursor.rsplit_once(':').context("Invalid cursor")?;
        if rev != version {
            return Err(reject(
                "conflict",
                "Список изменился. Начните чтение заново",
            ));
        }
        n.parse()?
    } else {
        0usize
    };
    let count = limit.unwrap_or(100);
    ensure!(
        (1..=250).contains(&count) && start <= items.len(),
        "Недопустимая страница списка"
    );
    let end = (start + count as usize).min(items.len());
    Ok((
        &items[start..end],
        (end < items.len()).then(|| format!("{rev}:{end}")),
    ))
}

fn dispatch(work: &mut Workspace, cmd: &Command, busy: bool) -> Result<Reply> {
    use Command::*;
    if busy && cmd.access() == api::Access::Write {
        return Err(reject(
            "busy",
            "Редактор занят вводом, жестом или файловой операцией",
        ));
    }
    match cmd {
        EditorState(a) => tabs::state(&work.editor, a.tab_id, busy),
        TabOpen(_) | TabActivate(_) | TabClose(_) | TabHistory(_) | TabSave(_) => {
            tabs::run(&mut work.editor, cmd)
        }
        SceneTree(_) | SceneSelect(_) | SceneEdit(_) | SceneView(_) | ScenePlay(_) => {
            scene::run(work, cmd)
        }
        AssetCreate(_) | AssetRestore(_) => assets::run(&mut work.editor, cmd),
        DialogueGet(_) | DialogueEdit(_) | CharacterGet(_) | VariableList(_)
        | VariableCreate(_) | VariableSave(_) => narrative::run(&mut work.editor, cmd),
        _ => Err(reject("wrong_context", "Команда требует активной проверки")),
    }
}

fn busy(work: &Workspace, ctx: &egui::Context) -> bool {
    let ed = &work.editor;
    ed.exit
        || ed.dialog.is_some()
        || ed.deletion.is_busy()
        || ed.dragged_model.is_some()
        || ed.stories.show_variables
        || ed.stories.current().is_some_and(|s| {
            s.graph.text_edit.is_some()
                || s.graph.link.is_some()
                || s.popup.is_some()
                || s.graph.preview.is_some()
        })
        || work.view.gesture_active()
        || ctx.input(|i| i.pointer.any_down())
        || ctx.dragged_id().is_some()
        || ctx.egui_wants_keyboard_input()
        || egui::Popup::is_any_open(ctx)
}
