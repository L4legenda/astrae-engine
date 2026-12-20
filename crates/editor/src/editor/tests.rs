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
