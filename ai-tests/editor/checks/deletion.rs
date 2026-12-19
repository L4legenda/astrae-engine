use std::{
    fs,
    path::{Path, PathBuf},
};

use astrae_assets::registry;
use egui::{Context, Pos2, Rect, vec2};

use crate::{editor::Editor, files::trash};

use super::project;

fn card_rect() -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(160., 190.))
}

#[test]
fn browser_delete_protects_open_files_and_restores_from_session_trash() {
    let (project, root) = project();
    let root = root.canonicalize().unwrap();
    let mut editor = Editor::new(project.path(), PathBuf::from("astrae")).unwrap();

    let ctx = Context::default();
    editor.save(0, "Room.scene".into()).unwrap();
    editor.assets_changed = false;
    editor.request_delete_file(Path::new("Room.scene")).unwrap();
    assert!(root.join("Room.scene").is_file());
    assert!(editor.deletion.blocked.is_some());
    assert!(editor.status.contains("Нельзя удалить"));

    let file = PathBuf::from("models/crate.glb");
    let bytes = fs::read(root.join(&file)).unwrap();
    let uid = registry::index(&root)
        .unwrap()
        .uid("models/crate.glb")
        .unwrap()
        .to_owned();
    editor.request_delete_file(&file).unwrap();
    assert!(editor.deletion.pending.is_some());

    editor.note_browser_card_rects(&[(file.clone(), card_rect())]);
    editor.advance_browser_deletion(0., &ctx);
    editor.advance_browser_deletion(0., &ctx);
    let request = editor
        .browser_capture_request()
        .expect("the card should request a snapshot");
    editor.receive_browser_snapshot(request.id + 1, None);
    assert!(root.join(&file).exists());
    editor.receive_browser_snapshot(request.id, None);
    assert!(!root.join(&file).exists());
    assert_eq!(editor.deletion.history.len(), 1);

    editor.advance_browser_deletion(0., &ctx);
    editor.advance_browser_deletion(1., &ctx);
    editor.wait_for_trash_update(&ctx);
    assert!(
        registry::index(&root)
            .unwrap()
            .missing()
            .any(|(id, _)| id == uid)
    );
    assert!(!editor.assets_changed);
    assert!(editor.changed_files.contains(&root.join(&file)));
    assert!(editor.deletion.pending.is_none());
    assert!(
        editor
            .browser
            .entries
            .iter()
            .all(|entry| entry.path != file)
    );

    editor.restore_last_deleted_file(&ctx).unwrap();
    editor.wait_for_trash_update(&ctx);
    assert_eq!(
        registry::index(&root)
            .unwrap()
            .resolve("models/crate.glb", Some(&uid)),
        "models/crate.glb"
    );
    assert_eq!(fs::read(root.join(&file)).unwrap(), bytes);
    assert!(editor.deletion.history.is_empty());
    assert!(editor.deletion.restoring.is_some());
    editor.advance_browser_deletion(2., &ctx);
    editor.advance_browser_deletion(3., &ctx);
    assert!(editor.deletion.restoring.is_none());

    drop(editor);
    assert!(!root.join(".astrae-engine/trash").exists());
}

#[test]
fn restore_interrupts_an_in_flight_deletion() {
    let (project, root) = project();
    let root = root.canonicalize().unwrap();
    let mut editor = Editor::new(project.path(), PathBuf::from("astrae")).unwrap();
    let file = PathBuf::from("models/crate.glb");
    let bytes = fs::read(root.join(&file)).unwrap();
    let ctx = Context::default();

    editor.request_delete_file(&file).unwrap();
    editor.note_browser_card_rects(&[(file.clone(), card_rect())]);
    editor.advance_browser_deletion(0., &ctx);
    editor.advance_browser_deletion(0., &ctx);
    let request = editor.browser_capture_request().unwrap();
    editor.receive_browser_snapshot(request.id, None);
    assert!(!root.join(&file).exists());
    assert!(editor.deletion.pending.is_some());

    editor.restore_last_deleted_file(&ctx).unwrap();
    assert!(editor.deletion.pending.is_none());
    assert_eq!(fs::read(root.join(&file)).unwrap(), bytes);
    assert!(editor.deletion.restoring.is_some());
}

#[test]
fn undo_waits_for_the_pending_index_write_and_restores_the_file() {
    let (project, root) = project();
    let mut editor = Editor::new(project.path(), "astrae".into()).unwrap();
    let file = PathBuf::from("models/crate.glb");
    let ctx = Context::default();

    editor.request_delete_file(&file).unwrap();
    editor.note_browser_card_rects(&[(file.clone(), card_rect())]);
    editor.advance_browser_deletion(0., &ctx);
    editor.advance_browser_deletion(0., &ctx);
    let request = editor.browser_capture_request().unwrap();
    editor.receive_browser_snapshot(request.id, None);
    editor.advance_browser_deletion(0., &ctx);
    editor.advance_browser_deletion(1., &ctx);

    editor.restore_last_deleted_file(&ctx).unwrap();
    assert!(!root.join(&file).exists());
    editor.wait_for_trash_update(&ctx);
    assert!(root.join(&file).exists());
    assert!(
        editor
            .browser
            .entries
            .iter()
            .any(|entry| entry.path == file)
    );
    assert!(editor.deletion.restoring.is_some());
}

#[test]
fn trash_roundtrip_and_empty_are_safe() {
    let (_project, root) = project();
    let root = root.canonicalize().unwrap();
    let file = PathBuf::from("models/crate.glb");
    let bytes = fs::read(root.join(&file)).unwrap();

    for invalid in ["", "../outside.png", "models", ".astrae-engine/trash/file"] {
        assert!(trash::remove(&root, Path::new(invalid)).is_err());
    }

    let removed = trash::remove(&root, &file).unwrap();
    assert!(!root.join(&file).exists());
    assert!(root.join(".astrae-engine/trash").is_dir());

    fs::write(root.join(&file), b"new").unwrap();
    assert!(trash::restore(&root, &removed).is_err());
    assert_eq!(fs::read(root.join(&file)).unwrap(), b"new");
    fs::remove_file(root.join(&file)).unwrap();
    trash::restore(&root, &removed).unwrap();
    assert_eq!(fs::read(root.join(&file)).unwrap(), bytes);

    trash::remove(&root, &file).unwrap();
    trash::empty(&root).unwrap();
    assert!(!root.join(".astrae-engine/trash").exists());
    trash::empty(&root).unwrap();
    assert!(!root.join(&file).exists());
}
