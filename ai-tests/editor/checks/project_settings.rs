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
