//! Behaviour shared by the full translation page and its single-pane layout.
use std::{fs, path::Path};

use crate::{
    documents::Content,
    editor::{
        Editor,
        translations::{Filter, Form, Workspace},
    },
};
use astrae_assets::localization::{
    Catalog, FILE, Kind, Language, Locale, Source, Status, Translation,
};
use astrae_dialogue::{Character, Choice, Dialogue, NodeKind, conditions::Rule};

fn workspace() -> (tempfile::TempDir, Editor, Workspace) {
    let (dir, _) = super::project();
    let editor = Editor::new(dir.path(), "player".into()).unwrap();
    let mut ws = Workspace::load(&editor, "runtime", false).unwrap();
    ws.catalog.add(Language::new("en", "English")).unwrap();
    ws.catalog.add(Language::new("de", "Deutsch")).unwrap();
    for (key, text) in [
        ("draw.first", "Взять ластик"),
        ("draw.next", "Рисунок не сохранён"),
        ("draw.title", "Рисунок"),
        ("menu.start", "Начать"),
    ] {
        ws.catalog.ui.insert(key.into(), text.into());
    }
    ws.collect(&editor, "runtime");
    (dir, editor, ws)
}

#[test]
fn missing_rows_remain_selected_until_moving_and_stop_at_the_last_gap() {
    let (_dir, mut editor, mut ws) = workspace();
    ws.set_text(2, "Drawing".into());
    ws.kind = Some(Kind::Interface);
    ws.filter = Filter::Missing;
    ws.query = "DRAW.".into();
    ws.ensure_visible();
    assert_eq!(ws.visible(), [0, 1]);
    ws.set_text(0, "Take the eraser".into());
    assert_eq!(ws.translated(&ws.rows[0]), Ok("Take the eraser"));
    assert_eq!(ws.visible(), [0, 1]);
    assert_eq!(ws.next_index(), Some(1));
    assert!(!editor.root.join(FILE).exists());
    ws.save(&mut editor).unwrap();
    ws.collect(&editor, "runtime");
    assert_eq!(ws.visible(), [0, 1]);
    assert_eq!(ws.selected, Some(0));
    ws.next();
    assert!(ws.focus);
    assert_eq!(ws.selected, Some(1));
    assert_eq!(ws.visible(), [1]);
    ws.set_text(1, "Unsaved drawing".into());
    ws.next();
    assert_eq!(ws.next_index(), None);
    assert_eq!(ws.selected, Some(1));
    assert_eq!(ws.visible(), [1]);
    assert!(ws.has_matches());
    assert_eq!(ws.status(3), Status::Missing);
    ws.filter = Filter::All;
    ws.ensure_visible();
    assert_eq!(ws.visible(), [0, 1, 2]);
    ws.query = "unsaved".into();
    ws.ensure_visible();
    ws.set_text(1, "Drawing not saved".into());
    assert_eq!(ws.visible(), [1]);
    ws.query = "unknown field".into();
    ws.ensure_visible();
    assert_eq!(ws.selected, None);
    assert!(!ws.has_matches());
    assert_eq!(ws.next_index(), None);
    ws.query.clear();
    ws.ensure_visible();
    ws.select(Some(0));
    ws.set_target(1);
    assert_eq!(ws.status(0), Status::Missing);
    assert_eq!(ws.translated(&ws.rows[0]), Err(Status::Missing));
    assert_eq!(ws.catalog.default_language, "ru");
    assert_eq!(Locale::load(&editor.root).current().code, "ru");
}

fn stale(ws: &mut Workspace, i: usize, old: &str, text: &str) {
    let mut row = ws.rows[i].clone();
    row.original = old.to_owned();
    ws.catalog.languages[0].set(&row, text.into());
}

#[test]
fn only_an_actual_correction_or_confirmation_accepts_a_changed_original() {
    let (_dir, mut editor, mut ws) = workspace();
    stale(&mut ws, 0, "Взять карандаш", "Take a pencil");
    stale(&mut ws, 1, "Листок не сохранён", "Unsaved drawing");
    ws.filter = Filter::Review;
    ws.ensure_visible();
    ws.next();
    assert_eq!(ws.selected, Some(1));
    assert_eq!(ws.status(0), Status::Review);
    assert_eq!(ws.translated(&ws.rows[0]), Err(Status::Review));
    assert!(!ws.dirty);
    ws.next();
    ws.set_text(0, String::new());
    assert_eq!(ws.status(0), Status::Missing);
    assert_eq!(ws.previous(0), Some("Взять карандаш"));
    ws.set_text(0, "Take a pencil".into());
    ws.next();
    assert_eq!(ws.status(0), Status::Review);
    ws.select(Some(0));
    ws.set_text(0, "Take an eraser".into());
    ws.preview = false;
    ws.collect(&editor, "runtime");
    assert_eq!(ws.status(0), Status::Review);
    assert_eq!(ws.previous(0), Some("Взять карандаш"));
    assert_eq!(ws.translated(&ws.rows[0]), Ok("Take an eraser"));
    ws.next();
    assert_eq!(ws.status(0), Status::Ready);
    assert_eq!(ws.selected, Some(1));
    assert_eq!(ws.visible(), [1]);
    assert!(!editor.root.join(FILE).exists());
    ws.confirm(1);
    assert_eq!(ws.status(1), Status::Ready);
    assert_eq!(ws.next_index(), None);
    assert_eq!(ws.visible(), [1]);
    ws.save(&mut editor).unwrap();
    let saved = Catalog::read(&editor.root).unwrap().0;
    let en = saved.language("en").unwrap();
    assert_eq!(en.strings[&ws.rows[0].key].text, "Take an eraser");
    assert_eq!(en.strings[&ws.rows[1].key].text, "Unsaved drawing");
    assert_eq!(en.status(&ws.rows[1]), Status::Ready);
}

#[test]
fn invalid_variables_and_external_writes_keep_the_working_text() {
    let (_dir, mut editor, mut ws) = workspace();
    ws.rows[0] = Source::interface("draw.first", "Взять {n} из {total}");
    ws.catalog
        .ui
        .insert("draw.first".into(), ws.rows[0].original.clone());
    stale(&mut ws, 0, "Выбрать {n} из {total}", "Pick {n} of {total}");
    ws.set_text(0, "Take {typo} of {total}".into());
    assert_eq!(ws.status(0), Status::Invalid);
    assert_eq!(
        ws.variable_issue(0).as_deref(),
        Some("Добавьте {n} · Уберите {typo}")
    );
    assert_eq!(ws.translated(&ws.rows[0]), Err(Status::Invalid));
    ws.next();
    assert_eq!(ws.selected, Some(0));
    assert!(ws.save(&mut editor).is_err());
    assert!(!editor.root.join(FILE).exists());
    assert!(ws.dirty);
    assert_eq!(ws.text(&ws.rows[0]), "Take {typo} of {total}");
    assert_eq!(ws.previous(0), Some("Выбрать {n} из {total}"));
    assert_eq!(ws.status(0), Status::Invalid);
    ws.set_text(0, "Take {n} of {total}".into());
    ws.save(&mut editor).unwrap();
    let path = editor.root.join(FILE);
    let mut changed = fs::read(&path).unwrap();
    changed.push(b'\n');
    fs::write(&path, &changed).unwrap();
    ws.rows[0].original = "Подобрать {n} из {total}".into();
    ws.set_text(0, "Choose {n} of {total}".into());
    assert!(ws.save(&mut editor).is_err());
    assert_eq!(fs::read(&path).unwrap(), changed);
    assert!(ws.dirty);
    assert_eq!(ws.text(&ws.rows[0]), "Choose {n} of {total}");
    assert_eq!(ws.previous(0), Some("Взять {n} из {total}"));
    assert_eq!(ws.status(0), Status::Review);
}

#[test]
fn corrections_are_bound_to_the_source_and_language_seen_by_the_author() {
    let (_dir, mut editor, mut ws) = workspace();
    stale(&mut ws, 0, "Взять карандаш", "Take a pencil");
    ws.set_text(0, "Take an eraser".into());
    ws.set_target(1);
    assert_eq!(ws.status(0), Status::Missing);
    ws.set_target(0);
    assert_eq!(ws.status(0), Status::Ready);
    ws.form = Some(Form::Interface {
        edit: true,
        key: "draw.first".into(),
        original: "Взять бумагу".into(),
    });
    ws.apply_form().unwrap();
    assert_eq!(ws.status(0), Status::Review);
    ws.set_text(0, "Take paper".into());
    ws.catalog
        .ui
        .insert("draw.first".into(), "Взять кисть".into());
    ws.collect(&editor, "runtime");
    assert_eq!(ws.status(0), Status::Review);
    assert_eq!(ws.previous(0), Some("Взять бумагу"));
    assert_eq!(ws.text(&ws.rows[0]), "Take paper");
    ws.set_text(0, "Take a brush".into());
    ws.save(&mut editor).unwrap();
    let saved = Catalog::read(&editor.root).unwrap().0;
    assert_eq!(saved.languages[0].status(&ws.rows[0]), Status::Ready);
    assert_eq!(saved.languages[1].status(&ws.rows[0]), Status::Missing);
    assert_eq!(saved.default_language, "ru");
}

#[test]
fn complete_dialogue_context_uses_unsaved_sources_and_preserves_hidden_entries() {
    let (_dir, mut editor, mut ws) = workspace();
    let path = Path::new("intro.dialog");
    let person = Character {
        version: astrae_dialogue::VERSION,
        name: "Врач".into(),
        description: String::new(),
        portraits: vec![],
    };
    Content::Character(person)
        .save(&editor.root, Path::new("doc.dcharacter"))
        .unwrap();
    let mut story = Dialogue::new("Приём".into());
    let line = story.add(NodeKind::Line, 0);
    let end = story.add(NodeKind::End, line);
    let node = story.node_mut(line).unwrap();
    node.speaker = Some("doc.dcharacter".into());
    node.text = "Готовы?".into();
    node.choices = ["Начать", "Обсудить", "Вернуться", "Не сейчас"]
        .map(|text| Choice {
            text: text.into(),
            target: Some(end),
            ..Default::default()
        })
        .to_vec();
    Content::Dialogue(story).save(&editor.root, path).unwrap();
    editor.refresh().unwrap();
    editor.open(path.to_owned()).unwrap();
    let before = fs::read(editor.root.join(path)).unwrap();
    let Content::Dialogue(open) = &mut editor.stories.current_mut().unwrap().content else {
        panic!()
    };
    let node = open.node_mut(line).unwrap();
    node.text = "Готовы начать?".into();
    node.choices[1].text = "Спросить".into();
    node.choices[2].condition.rules.push(Rule {
        variable: 1,
        operator: Default::default(),
        value: Default::default(),
    });
    ws.collect(&editor, "runtime");
    let prefix = astrae_assets::localization::asset_id(&editor.root, "intro.dialog");
    let automatic = format!("dialogue/{prefix}/0/answer/{line}/1");
    let hidden = Translation {
        source: "Начать".into(),
        text: "Start".into(),
    };
    ws.catalog.languages[0]
        .strings
        .insert(automatic.clone(), hidden.clone());
    assert!(ws.rows.iter().all(|s| s.key != automatic));
    let find =
        |ws: &Workspace, name: &str| ws.rows.iter().position(|s| s.original == name).unwrap();
    ws.set_text(find(&ws, "Врач"), "Doctor".into());
    ws.set_text(find(&ws, "Готовы начать?"), "Ready to start?".into());
    ws.kind = Some(Kind::Answer);
    ws.ensure_visible();
    assert_eq!(ws.visible().len(), 4);
    let first = ws.visible()[0];
    ws.set_text(first, "Begin".into());
    ws.query = "Спросить".into();
    ws.filter = Filter::Missing;
    ws.ensure_visible();
    let i = ws.selected.unwrap();
    ws.set_text(i, "Ask".into());
    assert_eq!(ws.visible(), [i]);
    let group = ws.context(i).unwrap();
    assert_eq!(&*group.title, "Приём");
    assert_eq!(ws.translated(ws.speaker(group).unwrap()), Ok("Doctor"));
    assert_eq!(
        ws.translated(group.line.as_ref().unwrap()),
        Ok("Ready to start?")
    );
    assert_eq!(group.answers.len(), 4);
    assert_eq!(group.answers[1].0.key, ws.rows[i].key);
    assert_eq!(ws.translated(&group.answers[0].0), Ok("Begin"));
    assert_eq!(ws.translated(&group.answers[1].0), Ok("Ask"));
    assert!(group.answers[2].1);
    assert_eq!(ws.translated(&group.answers[3].0), Err(Status::Missing));
    ws.save(&mut editor).unwrap();
    let loaded = Workspace::load(&editor, "runtime", false).unwrap();
    assert_eq!(loaded.language().unwrap().strings[&automatic], hidden);
    assert!(!loaded.rows.iter().any(|r| r.key == automatic));
    assert_eq!(before, fs::read(editor.root.join(path)).unwrap());
}
