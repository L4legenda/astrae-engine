use super::*;

#[test]
fn browser_failed_model_binding_keeps_the_scene_and_undo_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut tab = Tab::new(1, Document::new("Room".into()), None, None);
    tab.insert("Box".into(), None, Vec3::X);
    let before = tab.document.clone();
    let selected = tab.selection.active();
    let revision = tab.draft_revision();
    let history = tab.undo_len();
    std::fs::write(
        dir.path().join(astrae_assets::registry::FILE),
        b"broken registry",
    )
    .unwrap();
    assert!(
        tab.insert_model(dir.path(), "crate.glb".into(), Vec3::Y)
            .is_err()
    );
    assert!(tab.document == before);
    assert_eq!(tab.selection.active(), selected);
    assert_eq!(tab.draft_revision(), revision);
    assert_eq!(tab.undo_len(), history);
}

#[test]
fn editor_manifest_tracks_assets_and_scene_saves_bind_uids() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let assets = root.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/crate.glb");
    std::fs::copy(source, assets.join("move.glb")).unwrap();

    let mut editor = Editor::new(root, PathBuf::from("astrae")).unwrap();
    assert!(assets.join(astrae_assets::registry::FILE).is_file());
    let uid = astrae_assets::registry::index(&assets)
        .unwrap()
        .uid("move.glb")
        .unwrap()
        .to_owned();

    editor.tabs[0]
        .document
        .nodes
        .push(Node::new(1, "Crate".into(), Some("move.glb".into())));
    editor.save(0, PathBuf::from("bound.scene")).unwrap();
    let scene = native::read_source(&assets.join("bound.scene")).unwrap();
    assert!(
        scene
            .resources
            .values()
            .any(|resource| resource.uid.as_deref() == Some(uid.as_str()))
    );

    editor
        .move_file(Path::new("move.glb"), Path::new("moved.glb"))
        .unwrap();
    let index = astrae_assets::registry::index(&assets).unwrap();
    assert_eq!(index.uid("moved.glb"), Some(uid.as_str()));
}

fn preview_editor() -> (tempfile::TempDir, Editor) {
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(project.path().join("assets")).unwrap();
    let mut editor = Editor::new(project.path(), project.path().join("missing-player")).unwrap();
    editor.images.wake = Some(egui::Context::default());
    editor.tabs[0].insert("Box".into(), None, Vec3::X);
    (project, editor)
}

#[test]
fn web_build_does_not_start_with_unsaved_scenes_or_without_a_preview() {
    let (_project, mut editor) = preview_editor();
    assert!(
        editor
            .build_web()
            .unwrap_err()
            .to_string()
            .contains("Сохраните")
    );
    assert!(!editor.building_game());
    use crate::editor::WebOpen;
    for action in [WebOpen::Play, WebOpen::Stats, WebOpen::Folder] {
        assert!(editor.open_web(action).is_err());
    }
    assert!(editor.web_preview.is_none());
    assert!(!editor.web_directory().exists());
}

#[test]
fn play_active_scene_bypasses_menu_without_changing_f5() {
    use playback::LaunchMode;
    let (project, mut editor) = preview_editor();
    editor.player = None;
    let mut manifest = Manifest::read(&editor.manifest_path).unwrap();
    manifest.game = Some(uuid::Uuid::new_v4().to_string());
    manifest.settings.play_from_menu = true;
    std::fs::write(
        &editor.manifest_path,
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::write(project.path().join("Cargo.toml"), "invalid manifest").unwrap();

    for (mode, menu) in [
        (LaunchMode::Project, true),
        (LaunchMode::ActiveScene, false),
        (LaunchMode::RemoteScene, false),
    ] {
        let (tab, game, from_menu) = editor.launch_target(mode).unwrap();
        assert_eq!(tab.id, editor.active_scene().unwrap().id);
        assert_eq!(game, manifest.game);
        assert_eq!(from_menu, menu);
    }
    for result in [editor.toggle_play(), editor.toggle_active_scene()] {
        let error = result.unwrap_err().to_string();
        assert!(error.contains("Собрать игру"), "{error}");
    }
    assert!(!editor.playing() && !editor.building_game());
}

#[test]
fn play_uses_saved_scene_or_draft_without_preparing_assets() {
    let (project, mut editor) = preview_editor();
    editor.save(0, "saved.scene".into()).unwrap();
    let (tab, _, menu) = editor
        .launch_target(playback::LaunchMode::ActiveScene)
        .unwrap();
    assert!(!menu);
    assert_eq!(
        editor.play_scene_path(tab),
        Some(editor.root.join("saved.scene"))
    );
    editor.tabs[0].insert("Another box".into(), None, Vec3::Y);
    assert!(editor.play_scene_path(&editor.tabs[0]).is_none());
    std::fs::write(editor.root.join("broken.pastrae"), "invalid image").unwrap();
    let error = editor.toggle_play().unwrap_err();
    assert!(error.to_string().contains("missing-player"), "{error:#}");
    assert!(!project.path().join("assets/.astrae-engine/cooked").exists());
    assert!(!editor.playing());
}

#[cfg(unix)]
#[test]
fn game_build_runs_project_script_once_and_reports_failures() {
    let (project, mut editor) = preview_editor();
    let script = project.path().join("Build.command");
    std::fs::write(&script, "printf '    Building [==>   ] 3/8: game\\r' >&2; sleep 0.2; mkdir -p dist && echo ok >> dist/game").unwrap();
    assert!(editor.build_game().is_err());
    editor.tabs.clear();
    let run = |editor: &mut Editor| {
        editor.build_game().unwrap();
        assert!(editor.build_game().is_err());
        assert!(!editor.playing());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut saw_progress = false;
        while editor.building_game() {
            assert!(std::time::Instant::now() < deadline);
            if editor.game_progress().unwrap().contains("37%") {
                saw_progress = true;
            }
            editor.poll_game_build();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(editor.game_progress().is_none());
        if editor.dialog.is_none() {
            assert!(saw_progress);
            assert!(editor.status.contains("100%"));
        }
    };
    run(&mut editor);
    assert_eq!(
        std::fs::read_to_string(project.path().join("dist/game")).unwrap(),
        "ok\n"
    );
    assert!(editor.status.contains("dist"));
    std::fs::write(script, "echo broken >&2; exit 7").unwrap();
    run(&mut editor);
    assert!(
        matches!(&editor.dialog, Some(Dialog::BuildError(message)) if message.contains("broken"))
    );
}

#[cfg(unix)]
#[test]
fn f5_menu_skips_snapshot_and_scene_mode_preserves_unsaved_edits() {
    use std::os::unix::fs::PermissionsExt;
    let (project, editor) = preview_editor();
    let player = project.path().join("player");
    let args = project.path().join("player.args");
    std::fs::write(&player, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\n").unwrap();
    std::fs::set_permissions(&player, std::fs::Permissions::from_mode(0o755)).unwrap();
    for menu in [true, false] {
        let mut process =
            PreviewProcess::start(&player, &editor.root, &editor.tabs[0], None, menu).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !process.exited() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let arguments = std::fs::read_to_string(&args).unwrap();
        assert_eq!(process.source().2, !menu);
        assert_eq!(
            arguments.lines().next(),
            Some(if menu { "--play" } else { "--scene" })
        );
        assert!(arguments.contains("--asset-root"));
    }
}

#[test]
fn character_scene_selects_rig_and_preserves_outfit_history() {
    use astrae_assets::authoring::{Character, Garment};
    let mut doc = Document::new("Actor".into());
    let mut actor = Node::new(4, "Rig".into(), Some("actor.glb".into()));
    actor.character = Some(Box::new(Character {
        model_scene: 0,
        cloth_physics: true,
        body_inertia: Default::default(),
        hair: Default::default(),
        wardrobe: vec![Garment {
            node: "Jacket".into(),
            label: "Jacket".into(),
            worn: true,
        }],
    }));
    doc.nodes.push(actor);
    let mut tab = Tab::new(1, doc, None, None);
    assert_eq!(tab.selected_node(), Some(4));
    assert!(tab.free_view.is_some());
    let before = tab.document.clone();
    let actor = tab.document.nodes[0].character.as_mut().unwrap();
    actor.wardrobe[0].worn = false;
    actor.body_inertia.chest = 2000;
    actor.body_inertia.hips = 0;
    tab.checkpoint(before);
    let settings = |tab: &Tab| {
        let actor = tab.document.nodes[0].character.as_ref().unwrap();
        (
            actor.wardrobe[0].worn,
            actor.body_inertia.chest,
            actor.body_inertia.hips,
        )
    };
    assert_eq!(settings(&tab), (false, 2000, 0));
    assert!(tab.document.bytes().is_ok());
    tab.undo();
    assert_eq!(settings(&tab), (true, 100, 100));
    tab.redo();
    assert_eq!(settings(&tab), (false, 2000, 0));
    tab.insert("Room".into(), None, Vec3::ZERO);
    assert!(!tab.document.is_character_scene());
}
