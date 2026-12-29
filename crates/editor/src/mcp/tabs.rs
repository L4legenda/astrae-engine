use super::*;
use crate::documents::Content;
use crate::{
    editor::{CloseRequest, Tab, narrative::StoryTab},
    selection::Target,
};
use bevy_scene_format::Revision;

pub fn active(ed: &Editor) -> Option<u64> {
    ed.stories.active.or_else(|| ed.active_tab().map(|t| t.id))
}

pub fn revision(ed: &Editor, id: u64) -> Result<u64> {
    ed.tabs
        .iter()
        .find(|t| t.id == id)
        .map(Tab::draft_revision)
        .or_else(|| ed.stories.get(id).map(|t| t.draft_revision))
        .ok_or_else(|| reject("tab_closed", "Вкладка закрыта"))
}
pub fn target(t: Target) -> Value {
    match t {
        Target::Node(id) => json!(id),
        Target::Camera => json!("camera"),
        Target::Environment => json!("environment"),
    }
}
fn scene(t: &Tab) -> Value {
    json!({"tab_id":t.id,"kind":if t.is_model{"model"}else if t.is_image(){"image"}else{"scene"},"name":t.document.name,
        "path":t.source_path().map(rel),"dirty":t.dirty_for_display(),"revision":t.draft_revision(),
        "requires_save_as":t.projected()||t.path.is_none(),"undo":t.has_history(false),"redo":t.has_history(true),
        "selection":t.selection.targets().map(target).collect::<Vec<_>>()})
}
pub fn story(t: &StoryTab) -> Value {
    let kind = match &t.content {
        Content::Dataset(data) => {
            return json!({"tab_id":t.id,"kind":"dataset","name":data.title,
            "path":rel(&t.path),"dirty":t.dirty(),"revision":t.draft_revision,
            "undo":t.has_history(false),"redo":t.has_history(true),
            "selected_record":data.records.get(t.selected as usize).map(|row| &row.id),
            "records":data.records.len(),"fields":data.fields.len(),
            "preview":t.data.mode == crate::editor::narrative::dataset::Mode::Preview});
        }
        Content::Dialogue(_) => "dialogue",
        Content::Character(_) => "character",
    };
    json!({"tab_id":t.id,"kind":kind,
        "name":t.content.title(),"path":rel(&t.path),"dirty":t.dirty(),"revision":t.draft_revision,
        "undo":t.has_history(false),"redo":t.has_history(true),"selected_node":t.selected,
        "text_edit":t.graph.text_edit.is_some(),"preview":t.graph.preview.is_some()})
}
pub fn summary(ed: &Editor, id: u64) -> Result<Value> {
    ed.tabs
        .iter()
        .find(|t| t.id == id)
        .map(scene)
        .or_else(|| ed.stories.get(id).map(story))
        .ok_or_else(|| reject("tab_closed", "Вкладка закрыта"))
}
pub fn snapshot(ed: &Editor) -> Vec<Value> {
    ed.tabs
        .iter()
        .map(scene)
        .chain(ed.stories.tabs.iter().map(story))
        .collect()
}
pub fn state(ed: &Editor, id: Option<u64>, busy: bool) -> Result<Reply> {
    let selected = id
        .or_else(|| active(ed))
        .map(|id| summary(ed, id))
        .transpose()?;
    Ok(Reply::ok(
        json!({"project":ed.project,"asset_root":ed.root,"active_tab":active(ed),"tab":selected,"tabs":snapshot(ed),
        "playing":ed.playing(),"busy":busy,"status_text":ed.status,"file_manager":{"open":ed.browser.visible,"folder":rel(&ed.browser.folder)},
        "last_deletion":ed.deletion.history.last().map(|f|json!({"path":rel(&f.file.original),"deletion_id":f.id}))}),
    ))
}
fn activate(ed: &mut Editor, id: u64) -> Result<()> {
    if let Some(index) = ed.tab_index(id) {
        ed.activate(index)
    } else if ed.stories.get(id).is_some() {
        ed.stories.active = Some(id)
    } else {
        return Err(reject("tab_closed", "Вкладка закрыта"));
    }
    Ok(())
}
pub fn run(ed: &mut Editor, cmd: &Command) -> Result<Reply> {
    let id = match cmd {
        Command::TabOpen(a) => {
            let path = assets::existing(&ed.root, &a.path)?;
            ensure!(ed.root.join(&path).is_file(), "Укажите документ");
            if let Some(id) = ed
                .tabs
                .iter()
                .find(|t| t.source_path() == Some(path.as_path()))
                .map(|t| t.id)
            {
                activate(ed, id)?;
            } else {
                ed.open(path)?;
            }
            active(ed).context("Вкладка не открыта")?
        }
        Command::TabActivate(a) => {
            activate(ed, a.tab_id)?;
            a.tab_id
        }
        Command::TabClose(a) => {
            check(revision(ed, a.tab_id)?, a.expected_revision)?;
            if summary(ed, a.tab_id)?["dirty"] == true && !a.discard.unwrap_or(false) {
                return Err(reject(
                    "unsaved_changes",
                    "Сохраните документ или явно укажите discard",
                ));
            }
            ed.continue_close(CloseRequest::Tab(a.tab_id));
            return Ok(Reply::ok(
                json!({"closed":a.tab_id,"active_tab":active(ed)}),
            ));
        }
        Command::TabHistory(a) => {
            check(revision(ed, a.tab_id)?, a.expected_revision)?;
            let redo = matches!(a.action, api::History::Redo);
            if let Some(i) = ed.tab_index(a.tab_id) {
                let tab = &mut ed.tabs[i];
                ensure!(tab.has_history(redo), "История пуста");
                if redo {
                    tab.redo()
                } else {
                    tab.undo()
                }
                tab.reveal_in_tree = tab.selection.active();
            } else {
                let t = ed
                    .stories
                    .tabs
                    .iter_mut()
                    .find(|t| t.id == a.tab_id)
                    .context("Вкладка закрыта")?;
                ensure!(t.has_history(redo), "История пуста");
                t.history(redo);
            }
            a.tab_id
        }
        Command::TabSave(a) => return save(ed, a, || Ok(None)),
        _ => unreachable!(),
    };
    Ok(Reply::ok(summary(ed, id)?))
}

pub(super) fn save(
    ed: &mut Editor,
    a: &api::TabSave,
    validate: impl FnOnce() -> Result<Option<crate::files::transfer::PreparedMove>>,
) -> Result<Reply> {
    let id = a.tab_id;
    check(revision(ed, id)?, a.expected_revision)?;
    let before = summary(ed, id)?;
    let old = before["path"].as_str().map(PathBuf::from);
    let result = if let Some(i) = ed.tab_index(id) {
        let tab = &ed.tabs[i];
        ensure!(!tab.is_preview(), "Ресурс доступен только для просмотра");
        let path = match &a.path {
            Some(path) => assets::checked(&ed.root, path)?,
            None if tab.projected() || tab.path.is_none() => {
                return Err(reject("save_as_required", "Нужен новый путь .scene"));
            }
            None => old.clone().unwrap(),
        };
        ensure!(
            astrae_assets::files::is_native_scene(&path)
                && !astrae_assets::authoring::native::is_packed(&path),
            "Укажите путь .scene"
        );
        if old.as_ref() != Some(&path) {
            assets::vacant(&ed.root, &path)?
        } else {
            assets::existing(&ed.root, &rel(&path))?;
            tab.check_disk(&ed.root)
                .map_err(|e| reject("conflict", e))?;
        }
        ed.save(i, path)
    } else {
        ensure!(
            a.path.is_none(),
            "Для изменения имени диалога или персонажа укажите заголовок документа"
        );
        let tab = ed.stories.get(id).unwrap();
        assets::existing(&ed.root, &rel(&tab.path))?;
        if Revision::read(&ed.root.join(&tab.path))? != tab.revision {
            return Err(reject("conflict", "Файл изменён на диске"));
        }
        ed.save_story_checked(id, validate)
    };
    let after = summary(ed, id)?;
    let moved = before["path"] != after["path"] && old.is_some() && ed.stories.get(id).is_some();
    let mut reply = match result {
        Ok(()) => Reply::ok(after.clone()),
        Err(err) if moved => Reply {
            status: Status::Partial,
            data: after.clone(),
            ..Reply::failed("partial", err)
        },
        Err(err) => return Err(err),
    };
    reply.effects = json!({"written_files":[after["path"]],"renamed_from":moved.then_some(old),"references":[],"status":ed.status});
    Ok(assets::index_status(ed, reply))
}
