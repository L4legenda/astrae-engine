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

fn drain_build(editor: &mut Editor) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while editor.build.is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "asset build timed out"
        );
        editor.poll_build();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn pending_play_active_scene_bypasses_menu_without_changing_f5() {
    let (_project, mut editor) = preview_editor();
    editor.player = None;
    let mut manifest = Manifest::read(&editor.manifest_path).unwrap();
    manifest.game = Some("demo".into());
    manifest.settings.play_from_menu = true;
    std::fs::write(
        &editor.manifest_path,
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    editor.toggle_active_scene().unwrap();
    let tab = editor.active_scene().unwrap();
    assert_eq!(
        editor.playing_scene(),
        Some((tab.id, tab.draft_revision(), true))
    );
    editor.toggle_play().unwrap();
    drain_build(&mut editor);

    editor.toggle_play().unwrap();
    assert!(!editor.playing_scene().unwrap().2);
    editor.toggle_play().unwrap();
    drain_build(&mut editor);
}

#[test]
fn pending_play_tracks_its_source_and_can_be_cancelled_from_another_tab() {
    let (_project, mut editor) = preview_editor();
    let source = (editor.tabs[0].id, editor.tabs[0].draft_revision(), true);
    editor.toggle_play().unwrap();
    editor.create();
    assert_ne!(editor.active_scene().unwrap().id, source.0);
    assert_eq!(editor.playing_scene(), Some(source));
    assert!(editor.playing() && editor.preparing_play());

    editor.toggle_play().unwrap();
    assert!(!editor.playing() && !editor.preparing_play());
    assert_eq!(editor.playing_scene(), None);
    drain_build(&mut editor);
    assert!(
        !editor.playing() && editor.dialog.is_none(),
        "{}",
        editor.status
    );
}

#[test]
fn pending_play_rejects_an_edit_made_while_building() {
    let (_project, mut editor) = preview_editor();
    editor.save(0, "saved.scene".into()).unwrap();
    editor.toggle_play().unwrap();
    let source = (editor.tabs[0].id, editor.tabs[0].draft_revision(), false);
    editor.tabs[0].insert("Another box".into(), None, Vec3::Y);
    assert_eq!(editor.playing_scene(), Some(source));
    drain_build(&mut editor);
    assert!(!editor.playing());
    assert!(
        editor.status.contains("Сцена изменилась"),
        "{}",
        editor.status
    );
}

#[test]
fn building_assets_alone_does_not_claim_a_playing_tab() {
    let (_project, mut editor) = preview_editor();
    editor.build_images().unwrap();
    assert!(!editor.playing() && !editor.preparing_play());
    assert!(editor.toggle_play().is_err());
    drain_build(&mut editor);
    assert!(
        !editor.playing() && editor.dialog.is_none(),
        "{}",
        editor.status
    );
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
            editor.poll_build();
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
