use std::{
    fs,
    path::{Path, PathBuf},
};

use astrae_assets::{
    Assets,
    authoring::{Document, Node},
};
use glam::Vec3;

use crate::{editor::Editor, files};

use super::project;

#[test]
fn asset_copies_get_distinct_scene_ids_and_referenced_files_cannot_be_deleted() {
    use astrae_assets::authoring::native;
    let (project, root) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    let mesh = Path::new("models/crate.glb");
    editor.add_model(mesh.into(), Vec3::ZERO).unwrap();
    editor.request_delete_file(mesh).unwrap();
    assert!(
        matches!(editor.dialog.take(), Some(crate::editor::Dialog::DeleteFile(check, _))
        if check.references.values().any(|open| *open))
    );
    assert!(root.join(mesh).is_file());
    editor.save(editor.active, "Child.scene".into()).unwrap();
    editor.duplicate_file(Path::new("Child.scene")).unwrap();
    let copy = editor.browser.selected.clone().unwrap();
    let original = native::read_source(&root.join("Child.scene")).unwrap();
    let duplicated = native::read_source(&root.join(&copy)).unwrap();
    assert_ne!(original.id, duplicated.id);
    assert_eq!(original.resources, duplicated.resources);
    assert_eq!(original.entities, duplicated.entities);
    editor.duplicate_file(Path::new("Child.scene")).unwrap();
    let second_copy = editor.browser.selected.clone().unwrap();
    assert_ne!(second_copy, copy);

    editor.create();
    editor
        .add_scene_instance(Path::new("Child.scene"), Vec3::ZERO)
        .unwrap();
    editor.save(editor.active, "Parent.scene".into()).unwrap();
    let mut reopened = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    reopened
        .request_delete_file(Path::new("Child.scene"))
        .unwrap();
    assert!(
        matches!(reopened.dialog.take(), Some(crate::editor::Dialog::DeleteFile(check, _))
        if check.references.contains_key("Parent.scene"))
    );
    assert!(root.join("Child.scene").is_file());
    reopened.request_delete_file(&copy).unwrap();
    let ctx = egui::Context::default();
    reopened.advance_browser_deletion(0., &ctx);
    reopened.advance_browser_deletion(0., &ctx);
    assert!(!root.join(copy).exists());
    assert!(root.join(second_copy).is_file());
}

#[test]
fn edit_save_and_reopen_a_scene() {
    let (project, root) = project();
    let mut editor = Editor::new(project.path(), PathBuf::from("astrae.exe")).unwrap();
    editor
        .add_model("models/crate.glb".into(), Vec3::new(1., 2., 3.))
        .unwrap();
    assert!(editor.tab().dirty());
    editor.tab().undo();
    assert!(editor.tab().document.nodes.is_empty());
    editor.tab().redo();
    editor.save(0, "Room".into()).unwrap();
    assert!(!editor.tab().dirty());
    let scene = Document::read(&root.join("Room.scene")).unwrap();
    assert_eq!(scene.nodes[0].transform.translation, [1., 2., 3.]);
    let mut assets = Assets::default();
    assert_eq!(scene.load(&root, &mut assets).unwrap().objects.len(), 1);
    editor.tab().document.nodes[0].visible = false;
    let (_temporary, preview) = editor.preview_snapshot().unwrap();
    assert!(!Document::read(&preview).unwrap().nodes[0].visible);
    assert!(Document::read(&root.join("Room.scene")).unwrap().nodes[0].visible);
    editor.ask_close(0);
    assert!(matches!(
        editor.dialog,
        Some(crate::editor::Dialog::ConfirmClose {
            request: crate::editor::CloseRequest::Tab(0),
            ..
        })
    ));
}

#[test]
fn save_as_preserves_an_existing_file_and_keeps_the_edited_tab() {
    let (project, root) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    editor.save(editor.active, "Original.scene".into()).unwrap();
    editor
        .tab()
        .insert("Unsaved group".into(), None, Vec3::ZERO);
    let snapshot = editor.tab().document.clone();
    let destination = root.join("Existing.scene");
    fs::write(&destination, b"existing contents").unwrap();
    assert!(editor.save(editor.active, "Existing.scene".into()).is_err());
    assert_eq!(fs::read(destination).unwrap(), b"existing contents");
    assert_eq!(editor.tab().document, snapshot);
    assert_eq!(
        editor.tab().path.as_deref(),
        Some(Path::new("Original.scene"))
    );
    assert!(editor.tab().dirty());
}

#[test]
fn close_the_last_scene_and_reopen_it_from_an_empty_workspace() {
    let (project, _) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    let scene = PathBuf::from("Room.scene");
    editor.save(0, scene.clone()).unwrap();
    editor.open(scene.clone()).unwrap();
    editor.create();
    editor.ask_close(1);
    assert!(matches!(
        editor.dialog.take(),
        Some(crate::editor::Dialog::ConfirmClose {
            request: crate::editor::CloseRequest::Tab(1),
            ..
        })
    ));
    editor.close(1);
    assert_eq!(editor.active_tab().unwrap().path.as_ref(), Some(&scene));

    editor.ask_close(0);
    assert!(editor.tabs.is_empty());
    assert!(editor.active_tab().is_none());
    assert!(editor.dialog.is_none());
    assert!(editor.preview_snapshot().is_err());
    assert!(
        editor
            .add_model("models/crate.glb".into(), Vec3::ZERO)
            .is_err()
    );

    editor.open(scene.clone()).unwrap();
    assert_eq!(editor.tabs.len(), 1);
    assert_eq!(editor.active_tab().unwrap().path.as_ref(), Some(&scene));
}

#[test]
fn folder_move_updates_open_and_closed_scenes() {
    let (project, root) = project();
    let mut editor = Editor::new(project.path(), PathBuf::from("astrae.exe")).unwrap();
    editor
        .add_model("models/crate.glb".into(), Vec3::ZERO)
        .unwrap();
    editor.save(0, "First.astrae.scene".into()).unwrap();
    let second = editor.tab().document.bytes().unwrap();
    files::atomic_write(&root.join("Second.astrae.scene"), &second).unwrap();
    let old = Path::new("models");
    let new = Path::new("meshes");
    editor.move_file(old, new).unwrap();
    assert!(root.join("meshes/crate.glb").exists());
    for name in ["First", "Second"] {
        let path = root.join(format!("{name}.astrae.scene"));
        let doc = Document::read(&path).unwrap();
        assert_eq!(
            doc.nodes[0].mesh.as_deref(),
            Some(Path::new("meshes/crate.glb"))
        );
    }
    assert_eq!(
        editor.tab().document.nodes[0].mesh.as_deref(),
        Some(Path::new("meshes/crate.glb"))
    );
    assert!(!editor.tab().dirty());
}

#[test]
fn move_preflight_keeps_every_file_on_conflict_or_invalid_scene() {
    let (_project, root) = project();
    let original = fs::read(root.join("models/crate.glb")).unwrap();
    fs::write(root.join("existing.glb"), b"reserved").unwrap();
    assert!(
        files::move_entry(
            &root,
            Path::new("models/crate.glb"),
            Path::new("existing.glb")
        )
        .is_err()
    );
    assert_eq!(fs::read(root.join("existing.glb")).unwrap(), b"reserved");

    fs::write(root.join("Broken.astrae.scene"), b"{broken}").unwrap();
    assert!(
        files::move_entry(&root, Path::new("models/crate.glb"), Path::new("Moved.glb")).is_err()
    );
    assert_eq!(fs::read(root.join("models/crate.glb")).unwrap(), original);
    assert!(!root.join("Moved.glb").exists());
}

#[test]
fn move_rolls_back_after_one_scene_was_already_rewritten() {
    let (_project, root) = project();
    let mut doc = Document::new("Linked".into());
    doc.nodes
        .push(Node::new(1, "Cube".into(), Some("models/crate.glb".into())));
    let original = doc.bytes().unwrap();
    for path in ["A.astrae.scene", "B.astrae.scene"] {
        fs::write(root.join(path), &original).unwrap();
    }
    let result = files::move_entry_using(
        &root,
        Path::new("models"),
        Path::new("moved"),
        |file, content| {
            if file.ends_with("B.astrae.scene") {
                anyhow::bail!("simulated write error");
            }
            files::atomic_write(file, content)
        },
    );
    assert!(result.is_err());
    assert!(root.join("models/crate.glb").exists() && !root.join("moved").exists());
    for path in ["A.astrae.scene", "B.astrae.scene"] {
        assert_eq!(fs::read(root.join(path)).unwrap(), original);
    }
}

#[test]
fn dirty_tab_uses_a_stable_close_slot_and_shows_the_cross_on_hover() {
    use egui::{Context, Event, Pos2, RawInput, Rect, Shape, vec2};

    let (project, _) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    editor.tab().document.name = "Длинное имя сцены для проверки ширины вкладки".into();
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut tab_rect = Rect::NOTHING;
    let mut capture = |tab: &crate::editor::Tab, pointer: Option<Pos2>| {
        let output = crate::checks::ui_frame(
            &ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 120.))),
                events: pointer.into_iter().map(Event::PointerMoved).collect(),
                ..RawInput::default()
            },
            |ui| {
                let (open, close) = crate::ui::scene_tab(ui, tab, true);
                tab_rect = open.rect.union(close.rect);
            },
        );
        let dot = output.shapes.iter().any(|entry| {
            matches!(&entry.shape, Shape::Circle(circle) if circle.radius == 2.5 && circle.fill == crate::theme::FOCUS)
        });
        if pointer.is_some_and(|point| tab_rect.expand2(vec2(6., 4.)).contains(point)) {
            assert!(
                output.shapes.iter().any(|entry| {
                    matches!(&entry.shape, Shape::Rect(rect)
                    if rect.fill == crate::theme::HOVER && rect.rect.contains_rect(tab_rect))
                }),
                "hover must cover the label and close button together"
            );
        }
        (tab_rect, dot)
    };
    let (dirty_rect, dirty_dot) = capture(editor.tab(), None);
    assert!(dirty_dot);
    for point in [
        dirty_rect.center(),
        dirty_rect.right_center() - vec2(12., 0.),
        dirty_rect.left_center() - vec2(4., 0.),
        dirty_rect.center_top() - vec2(0., 2.),
    ] {
        let (_, hovered_dot) = capture(editor.tab(), Some(point));
        assert!(!hovered_dot);
    }
    let (_, outside_dot) = capture(editor.tab(), Some(Pos2::new(520., 95.)));
    assert!(outside_dot);
    editor.save(0, "Example.scene".into()).unwrap();
    let (saved_rect, saved_dot) = capture(editor.tab(), None);
    assert_eq!(dirty_rect, saved_rect);
    assert!(!saved_dot);
}

#[cfg(debug_assertions)]
#[test]
fn closing_a_scene_does_not_flash_a_red_outline_on_the_next_tab() {
    let (project, _) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    editor.create();
    let ctx = egui::Context::default();
    crate::theme::style(&ctx);
    let draw = |editor: &Editor| {
        crate::checks::ui_frame(&ctx, Default::default(), |ui| {
            ui.horizontal(|ui| {
                for (index, tab) in editor.tabs.iter().enumerate() {
                    let _ = crate::ui::scene_tab(ui, tab, index == editor.active);
                }
            });
        })
    };
    let _ = draw(&editor);
    editor.close(0);
    let output = draw(&editor);
    assert!(!output.shapes.iter().any(|entry| {
        matches!(&entry.shape, egui::Shape::Rect(rect) if rect.stroke.color == egui::Color32::RED)
    }));
    assert!(ctx.options(|options| options.warn_on_id_clash));
}

#[test]
fn undo_to_saved_content_clears_the_native_dirty_marker_after_save_as() {
    let (project, _) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    editor.tab().insert("Object".into(), None, Vec3::ZERO);
    editor.save(0, "Original.scene".into()).unwrap();
    let initial_source = editor.tab().document.native.clone();
    for x in [1., 0.] {
        let tab = editor.tab();
        let before = tab.document.clone();
        tab.document.nodes[0].transform.translation[0] = x;
        tab.checkpoint(before);
    }
    editor.save(0, "Copy.scene".into()).unwrap();
    assert_ne!(editor.tab().document.native, initial_source);
    editor.tab().undo();
    assert!(editor.tab().dirty());
    editor.tab().undo();
    assert_eq!(editor.tab().document.native, initial_source);
    assert!(!editor.tab().dirty());
    editor.tab().redo();
    assert!(editor.tab().dirty());
}

#[test]
fn closing_an_inactive_dirty_scene_waits_for_a_successful_save_as() {
    use crate::editor::{CloseRequest, Dialog};

    let (project, root) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    editor.tab().insert("Object".into(), None, Vec3::ONE);
    let tab = editor.tab().id;
    editor.create();
    editor.save(1, "Existing.scene".into()).unwrap();
    let existing = fs::read(root.join("Existing.scene")).unwrap();

    editor.ask_close(0);
    assert_eq!(editor.active_tab().unwrap().id, tab);
    let request = CloseRequest::Tab(tab);
    assert!(
        matches!(editor.dialog.take(), Some(Dialog::ConfirmClose { request: current, .. }) if current == request)
    );
    editor.save_before_close(request).unwrap();
    assert!(
        matches!(editor.dialog.take(), Some(Dialog::Save { tab: target, after: Some(current), .. })
        if target == tab && current == request)
    );
    assert!(
        editor
            .complete_save(tab, "Existing.scene".into(), Some(request))
            .is_err()
    );
    assert_eq!(fs::read(root.join("Existing.scene")).unwrap(), existing);
    assert!(editor.active_tab().unwrap().dirty());
    assert_eq!(editor.tabs.len(), 2);

    editor
        .complete_save(tab, "New.scene".into(), Some(request))
        .unwrap();
    assert_eq!(editor.tabs.len(), 1);
    assert_eq!(
        editor.active_tab().unwrap().path.as_deref(),
        Some(Path::new("Existing.scene"))
    );
    assert_eq!(
        Document::read(&root.join("New.scene")).unwrap().nodes[0].name,
        "Object"
    );
}

#[test]
fn exit_prompts_for_each_dirty_tab_and_cancel_preserves_discarded_edits_in_memory() {
    use crate::editor::{CloseRequest, Dialog};
    let (project, root) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    editor.save(0, "First.scene".into()).unwrap();
    editor.tab().insert("First change".into(), None, Vec3::ZERO);
    let first = editor.tab().id;
    editor.create();
    editor
        .tab()
        .insert("Second change".into(), None, Vec3::ZERO);
    let second = editor.tab().id;

    editor.request_exit();
    let second_request = CloseRequest::Exit(second);
    let first_request = CloseRequest::Exit(first);
    assert!(
        matches!(editor.dialog.take(), Some(Dialog::ConfirmClose { request, .. }) if request == second_request)
    );
    editor.continue_close(second_request);
    assert!(
        matches!(editor.dialog.take(), Some(Dialog::ConfirmClose { request, .. }) if request == first_request)
    );
    editor.cancel_close();
    assert!(!editor.exit);
    assert_eq!(editor.tabs.len(), 2);
    assert!(editor.tabs.iter().all(crate::editor::Tab::dirty));

    editor.request_exit();
    assert!(
        matches!(editor.dialog.take(), Some(Dialog::ConfirmClose { request, .. }) if request == first_request)
    );
    editor.save_before_close(first_request).unwrap();
    assert!(
        matches!(editor.dialog.take(), Some(Dialog::ConfirmClose { request, .. }) if request == second_request)
    );
    editor.continue_close(second_request);
    assert!(editor.exit);
    assert_eq!(
        Document::read(&root.join("First.scene"))
            .unwrap()
            .nodes
            .len(),
        1
    );
    assert!(
        editor
            .tabs
            .iter()
            .find(|tab| tab.id == second)
            .unwrap()
            .path
            .is_none()
    );
}
