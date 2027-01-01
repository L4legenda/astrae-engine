//! Project changes must never save, replace or reset the active document.
use std::{fs, path::Path};

use astrae_assets::project::{WindowMode, scene_project};
use astrae_render::EditorShading;
use glam::Vec3;

use crate::{
    app::Workspace,
    editor::{Dialog, Editor, settings::ProjectDialog},
    project_manager::Project,
    project_manifest::{
        CatalogItem, Manifest,
        settings::{Settings, Shading},
    },
};

fn example() -> (tempfile::TempDir, Project, Editor) {
    let (dir, _) = super::project();
    let mut project = Project::open(dir.path()).unwrap();
    project.manifest.catalog.push(CatalogItem {
        asset: "models/crate.glb".into(),
        uid: None,
        label: "Ящик".into(),
        category: "Реквизит".into(),
    });
    fs::write(&project.manifest_path, project.manifest.bytes().unwrap()).unwrap();
    let mut editor = Editor::for_project(&project, None).unwrap();
    for name in ["main.scene", "demo.scene", "intro.scene"] {
        editor.create();
        editor.save(editor.active, name.into()).unwrap();
    }
    editor.activate(0);
    (dir, project, editor)
}

#[test]
fn translations_follow_moves_preview_drafts_and_never_replace_sources() {
    use crate::editor::translations::{Filter, Form, Workspace as Translations};
    use astrae_assets::localization::{FILE, Kind, Locale, Status};
    use astrae_dialogue::{Content, Dialogue, NodeKind};

    let (_dir, project, mut editor) = example();
    let original_manifest = fs::read(&project.manifest_path).unwrap();
    let path = Path::new("opening.dialog");
    let mut dialogue = Dialogue::new("Начало".into());
    let id = dialogue.add(NodeKind::Line, 0);
    dialogue.node_mut(id).unwrap().text = "Привет".into();
    Content::Dialogue(dialogue)
        .save(&editor.root, path)
        .unwrap();
    editor.refresh().unwrap();
    let original_bytes = fs::read(editor.root.join(path)).unwrap();
    let mut ws = Translations::load(&editor, "runtime", false).unwrap();
    assert!(!editor.root.join(FILE).exists());
    ws.form = Some(Form::Language {
        source: false,
        code: "en".into(),
        name: "English".into(),
    });
    ws.apply_form().unwrap();
    ws.catalog.default_language = "en".into();
    ws.form = Some(Form::Interface {
        edit: false,
        key: "coins".into(),
        original: "Монеты · {count}".into(),
    });
    ws.apply_form().unwrap();
    ws.form = Some(Form::Interface {
        edit: true,
        key: "coins".into(),
        original: "Монеты".into(),
    });
    assert!(ws.apply_form().is_err());
    assert_eq!(ws.catalog.ui["coins"], "Монеты · {count}");
    ws.form = None;
    ws.set_text(0, "Coins".into());
    assert!(ws.save(&mut editor).is_err());
    assert!(!editor.root.join(FILE).exists());
    ws.set_text(0, "Coins · {count}".into());
    ws.kind = Some(Kind::Dialogue);
    ws.query = "пРиВет".into();
    ws.ensure_visible();
    let i = ws.selected.unwrap();
    let key = ws.rows[i].key.clone();
    ws.set_text(i, "Hello".into());
    ws.query.clear();
    ws.filter = Filter::Missing;
    ws.next();
    assert_eq!(ws.rows[ws.selected.unwrap()].original, "Начало");
    ws.set_text(ws.selected.unwrap(), "Opening".into());
    ws.save(&mut editor).unwrap();
    assert_eq!(original_manifest, fs::read(&project.manifest_path).unwrap());
    assert_eq!(original_bytes, fs::read(editor.root.join(path)).unwrap());
    assert_eq!(
        Locale::load(&editor.root).ui("coins", ""),
        "Coins · {count}"
    );
    let moved = Path::new("moved.dialog");
    editor.move_file(path, moved).unwrap();
    editor.open(moved.into()).unwrap();
    editor.preview_story().unwrap();
    let preview = editor
        .stories
        .current()
        .unwrap()
        .graph
        .preview
        .as_ref()
        .unwrap();
    assert_eq!(preview.player.plain_text(), "Hello");
    assert_eq!(preview.current_source().unwrap().0, "Opening");
    let tab = editor.stories.current_mut().unwrap();
    let crate::documents::Content::Dialogue(doc) = &mut tab.content else {
        unreachable!()
    };
    doc.node_mut(id).unwrap().text = "Здравствуйте".into();
    editor.open(FILE.into()).unwrap();
    let Some(Dialog::Project(project)) = &editor.dialog else {
        panic!("no translation page")
    };
    let ws = project.translations.as_ref().unwrap();
    assert!(ws.direct);
    let i = ws.rows.iter().position(|r| r.key == key).unwrap();
    assert_eq!(ws.rows[i].original, "Здравствуйте");
    assert_eq!(ws.status(i), Status::Review);
    assert_eq!(ws.language().unwrap().strings[&key].text, "Hello");
    assert_eq!(original_bytes, fs::read(editor.root.join(moved)).unwrap());
}

#[test]
fn localized_card_and_dataset_previews_leave_the_open_documents_intact() {
    use crate::{documents::Content, editor::translations::Workspace as Translations};
    use astrae_assets::{
        dataset::{Dataset, Record},
        localization::Language,
    };
    use astrae_dialogue::Character;

    let (_dir, _, mut editor) = example();
    let person = Path::new("host.dcharacter");
    let table = Path::new("cards.dataset");
    let character = Content::Character(Character {
        version: astrae_dialogue::VERSION,
        name: "Мария".into(),
        description: "Врач".into(),
        portraits: vec![],
    });
    let mut data = Dataset::new("Карты".into());
    let mut row = Record {
        id: "first".into(),
        ..Default::default()
    };
    row.set("name", "Первая".into());
    data.records.push(row);
    let source = Content::Dataset(data);
    character.save(&editor.root, person).unwrap();
    source.save(&editor.root, table).unwrap();
    editor.refresh().unwrap();
    let mut ws = Translations::load(&editor, "runtime", false).unwrap();
    ws.catalog.add(Language::new("en", "English")).unwrap();
    ws.catalog.default_language = "en".into();
    for (original, translated) in [
        ("Мария", "Maria"),
        ("Врач", "Doctor"),
        ("Карты", "Cards"),
        ("Первая", "First"),
    ] {
        let i = ws.rows.iter().position(|r| r.original == original).unwrap();
        ws.set_text(i, translated.into());
    }
    ws.save(&mut editor).unwrap();
    editor.open(person.into()).unwrap();
    editor.preview_story().unwrap();
    let tab = editor.stories.current().unwrap();
    let card = tab
        .graph
        .preview
        .as_ref()
        .unwrap()
        .character
        .as_ref()
        .unwrap();
    assert_eq!(card.name, "Maria");
    assert_eq!(card.description, "Doctor");
    assert_eq!(tab.content, character);
    assert!(!tab.dirty());
    editor.preview_story().unwrap();
    editor.open(table.into()).unwrap();
    editor.open_translation_page(true).unwrap();
    let Some(Dialog::Project(draft)) = editor.dialog.take() else {
        panic!("expected translations for the active table")
    };
    let ws_for_table = draft.translations.unwrap();
    assert_eq!(ws_for_table.query, "cards.dataset");
    assert_eq!(
        ws_for_table.rows[ws_for_table.selected.unwrap()].original,
        "Первая"
    );
    assert!(
        ws_for_table
            .visible()
            .iter()
            .all(|&i| ws_for_table.rows[i].path == "cards.dataset")
    );
    editor.preview_story().unwrap();
    let tab = editor.stories.current_mut().unwrap();
    tab.prepare_dataset_preview(&editor.root);
    let copy = &tab.data.preview.as_ref().unwrap().1;
    assert_eq!(copy.title, "Cards");
    assert_eq!(copy.record("first").unwrap().text("name"), Some("First"));
    ws.catalog.default_language = "ru".into();
    ws.save(&mut editor).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    assert!(tab.data.preview.is_none());
    tab.prepare_dataset_preview(&editor.root);
    assert_eq!(tab.data.preview.as_ref().unwrap().1.title, "Карты");
    editor.preview_story().unwrap();
    let tab = editor.stories.current_mut().unwrap();
    tab.prepare_dataset_preview(&editor.root);
    assert!(tab.data.preview.is_none());
    assert_eq!(tab.content, source);
    assert!(!tab.dirty());
    assert_eq!(Content::read(&editor.root, table).unwrap(), source);
}

#[test]
fn repeated_strings_and_language_changes_are_explicit_and_reversible() {
    use crate::editor::translations::{Form, Workspace as Translations};
    use astrae_assets::localization::{Kind, Source, Status};
    let (_dir, _, mut editor) = example();
    let mut ws = Translations::load(&editor, "runtime", false).unwrap();
    ws.form = Some(Form::Language {
        source: false,
        code: "en".into(),
        name: "English".into(),
    });
    ws.apply_form().unwrap();
    ws.catalog.default_language = "en".into();
    ws.rows = [
        "menu.start",
        "menu.other",
        "menu.next",
        "menu.previous",
        "title",
    ]
    .map(|key| Source::interface(key, "Начать"))
    .to_vec();
    ws.rows[4].kind = Kind::Dialogue;
    ws.set_text(0, "Start".into());
    ws.set_text(1, "Begin".into());
    ws.rows[3].original = "Раньше".into();
    ws.set_text(3, "Previously".into());
    ws.rows[3].original = "Начать".into();
    assert_eq!(ws.repetitions(0).collect::<Vec<_>>(), vec![2]);
    ws.fill_repetitions(0);
    assert_eq!(ws.status(2), Status::Ready);
    assert_eq!(ws.status(3), Status::Review);
    assert_eq!(ws.status(4), Status::Missing);
    assert_eq!(
        ws.language().unwrap().strings["ui/menu.other"].text,
        "Begin"
    );
    ws.form = Some(Form::EditLanguage {
        code: "en-GB".into(),
        name: "British English".into(),
    });
    ws.apply_form().unwrap();
    assert_eq!(ws.catalog.default_language, "en-gb");
    assert_eq!(ws.language().unwrap().strings["ui/menu.next"].text, "Start");
    ws.save(&mut editor).unwrap();
    ws.form = Some(Form::RemoveLanguage);
    ws.apply_form().unwrap();
    assert_eq!(ws.catalog.default_language, "ru");
    assert!(ws.language().is_none());
    let reopened = Translations::load(&editor, "runtime", false).unwrap();
    assert_eq!(reopened.language().unwrap().name, "British English");
}

#[test]
fn save_reopen_and_move_the_startup_scene_without_saving_the_current_one() {
    let (_dir, project, mut editor) = example();
    let main = project.asset_root.join("main.scene");
    let original = fs::read(&main).unwrap();
    editor.tab().insert("Unsaved".into(), None, Vec3::ZERO);
    let before = editor.tab().draft_revision();
    let mut draft = ProjectDialog::load(&editor).unwrap();
    assert!(!draft.changed());
    assert_eq!(draft.settings, Settings::default());
    let before_manifest = serde_json::to_value(&draft.original).unwrap();
    assert!(before_manifest.get("settings").is_none());
    draft.title = "  Миры  ".into();
    draft.startup = Some("intro.scene".into());
    draft.settings.restore_tabs = false;
    draft.settings.window.width = 960;
    draft.settings.window.height = 540;
    draft.settings.window.mode = WindowMode::Windowed;
    draft.settings.window.vsync = false;
    draft.settings.viewport.grid = false;
    draft.settings.viewport.snap = true;
    draft.settings.viewport.shading = Shading::Lit;
    draft.settings.viewport.steps.movement = 0.5;
    assert!(draft.changed());
    editor.save_settings(&draft).unwrap();
    assert_eq!(editor.project, "Миры");
    assert!(editor.tab().dirty());
    assert_eq!(editor.tab().draft_revision(), before);
    assert_eq!(editor.tab().source_path(), Some(Path::new("main.scene")));
    assert_eq!(fs::read(main).unwrap(), original);
    let saved = Manifest::read(&project.manifest_path).unwrap();
    let after = serde_json::to_value(&saved).unwrap();
    assert_eq!(saved.catalog, draft.original.catalog);
    assert!(saved.catalog[0].uid.is_some());
    assert!(before_manifest["scenes"][2]["uid"].is_string());
    for (i, old) in [2, 0, 1].into_iter().enumerate() {
        assert_eq!(after["scenes"][i], before_manifest["scenes"][old]);
    }
    let (temp, scene) = editor.preview_snapshot().unwrap();
    let f5 = scene_project(&scene, Some(&project.asset_root))
        .unwrap()
        .unwrap();
    assert_eq!(f5.window, draft.settings.window);
    drop(temp);
    editor
        .move_file(Path::new("intro.scene"), Path::new("welcome.scene"))
        .unwrap();
    let current = Project::open(&project.root).unwrap();
    assert_eq!(current.name, "Миры");
    assert_eq!(current.manifest.settings, draft.settings);
    let workspace = Workspace::open(&current, None, None).unwrap();
    assert_eq!(
        workspace.editor.active_scene().unwrap().source_path(),
        Some(Path::new("welcome.scene"))
    );
    assert!(!workspace.view.grid && workspace.view.snap);
    assert!(matches!(workspace.view.shading, EditorShading::Lit));
    assert_eq!(workspace.view.steps.movement, 0.5);
    let explicit = Workspace::open(&current, None, Some("demo.scene".into())).unwrap();
    assert_eq!(
        explicit.editor.active_scene().unwrap().source_path(),
        Some(Path::new("demo.scene"))
    );
}

#[test]
fn drafts_and_conflicts_preserve_the_manifest_and_active_editor() {
    let (_dir, project, mut editor) = example();
    let name = editor.project.clone();
    let before = fs::read(&project.manifest_path).unwrap();
    editor.open_settings();
    let Some(Dialog::Project(mut draft)) = editor.dialog.take() else {
        panic!("project dialog expected")
    };
    draft.title = " ".into();
    assert!(editor.save_settings(&draft).is_err());
    draft.title = "Other".into();
    draft.game = "../app".into();
    assert!(editor.save_settings(&draft).is_err());
    draft.game = "game_1".into();
    draft.startup = Some("unknown.scene".into());
    assert!(editor.save_settings(&draft).is_err());
    draft.startup = Some("intro.scene".into());
    draft.settings.viewport.steps.rotation = f32::NAN;
    assert!(editor.save_settings(&draft).is_err());
    draft.settings = Settings::default();
    draft.settings.window.width = 0;
    assert!(editor.save_settings(&draft).is_err());
    draft.settings = Settings::default();
    assert_eq!(fs::read(&project.manifest_path).unwrap(), before);
    let mut other = draft.original.clone();
    other.title = "External".into();
    let external = other.bytes().unwrap();
    fs::write(&project.manifest_path, &external).unwrap();
    assert!(editor.save_settings(&draft).is_err());
    assert_eq!(fs::read(&project.manifest_path).unwrap(), external);
    assert_eq!(editor.project, name);
    fs::write(&project.manifest_path, b"{broken").unwrap();
    editor.open_settings();
    assert!(matches!(editor.dialog, Some(Dialog::ProjectError(_))));
    assert_eq!(fs::read(&project.manifest_path).unwrap(), b"{broken");
}

#[test]
fn empty_project_and_session_only_viewport_changes() {
    let (dir, _) = super::project();
    let project = Project::open(dir.path()).unwrap();
    let mut workspace = Workspace::open(&project, None, None).unwrap();
    workspace.view.local_space = true;
    let mut draft = ProjectDialog::load(&workspace.editor).unwrap();
    assert!(draft.startup.is_none());
    draft.game = "  demo-player  ".into();
    draft.settings.viewport.steps.rotation = 30.;
    draft.settings.viewport.grid = false;
    workspace.editor.save_settings(&draft).unwrap();
    workspace
        .view
        .update_defaults(draft.original.settings.viewport, draft.settings.viewport);
    assert!(!workspace.view.grid && workspace.view.local_space);
    assert_eq!(workspace.view.steps.rotation, 30.);
    let mut draft = ProjectDialog::load(&workspace.editor).unwrap();
    assert_eq!(draft.game, "demo-player");
    assert!(!draft.settings.viewport.local_space);
    draft.settings = Settings::default();
    draft.game.clear();
    workspace.editor.save_settings(&draft).unwrap();
    let restored = Manifest::read(&project.manifest_path).unwrap();
    assert_eq!(restored, project.manifest);
}
