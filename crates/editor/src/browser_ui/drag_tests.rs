#[derive(Debug)]
struct DropPath(PathBuf);
impl egui::DroppedFile for DropPath {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}
use super::*;

#[test]
fn explorer_files_are_copied_once_to_the_open_folder_without_overwriting() {
    let project = tempfile::tempdir().unwrap();
    let assets = project.path().join("assets");
    let folder = assets.join("Архив");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("test.txt"), b"existing").unwrap();
    let source = project.path().join("test.txt");
    let model = project.path().join("Куб.glb");
    std::fs::write(&source, b"new").unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/crate.glb"),
        &model,
    )
    .unwrap();
    let mut editor = Editor::new(project.path(), PathBuf::new()).unwrap();
    editor.browser.visible = true;
    editor.browser.enter("Архив".into());
    editor.browser.query = "hidden".into();
    let ctx = egui::Context::default();
    let mut drawer = Drawer::default();
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900., 400.))),
            events: vec![egui::Event::PointerMoved(pos2(820., 310.))],
            dropped_files: [source.clone(), model.clone()]
                .into_iter()
                .map(|path| {
                    std::sync::Arc::new(DropPath(path))
                        as std::sync::Arc<dyn egui::DroppedFile + Send + Sync>
                })
                .collect(),
            ..Default::default()
        },
        |ui| drawer.show(ui, &mut editor, &View::default()),
    )
    .drop_without_applying_deltas();
    editor.wait_for_imports();
    assert_eq!(std::fs::read(&source).unwrap(), b"new");
    assert_eq!(std::fs::read(folder.join("test.txt")).unwrap(), b"existing");
    assert_eq!(
        std::fs::read(folder.join("test — копия.txt")).unwrap(),
        b"new"
    );
    assert_eq!(
        std::fs::read(folder.join("Куб.glb")).unwrap(),
        std::fs::read(model).unwrap()
    );
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 3);
    assert!(editor.browser.query.is_empty());
    assert_eq!(
        editor.browser.selected.as_deref(),
        Some(Path::new("Архив/Куб.glb"))
    );
    assert!(
        editor
            .browser
            .entries
            .iter()
            .any(|e| e.path == Path::new("Архив/Куб.glb"))
    );
    assert!(
        astrae_assets::registry::index(&editor.root)
            .unwrap()
            .uid("Архив/Куб.glb")
            .is_some()
    );
}

#[test]
fn external_folder_drop_takes_priority_and_reports_invalid_sources() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().join("assets");
    std::fs::create_dir_all(root.join("Art")).unwrap();
    let source = project.path().join("notes.txt");
    std::fs::write(&source, b"asset").unwrap();
    let mut editor = Editor::new(project.path(), PathBuf::new()).unwrap();
    let ctx = egui::Context::default();
    let mut action = None;
    ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::PointerMoved(pos2(35., 22.))],
            dropped_files: [source, root.clone()]
                .into_iter()
                .map(|path| {
                    std::sync::Arc::new(DropPath(path))
                        as std::sync::Arc<dyn egui::DroppedFile + Send + Sync>
                })
                .collect(),
            ..Default::default()
        },
        |ui| {
            let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(100., 50.));
            let response = ui.interact(rect, ui.scope_id().with("folder"), Sense::click());
            folder_drop(&response, Path::new("Art"), &mut action);
            external_drop(ui.ctx(), rect, Path::new(""), &mut action);
        },
    )
    .drop_without_applying_deltas();
    action.unwrap().apply(&mut editor, &View::default());
    editor.wait_for_imports();
    assert!(!root.join("notes.txt").exists());
    assert_eq!(std::fs::read(root.join("Art/notes.txt")).unwrap(), b"asset");
    assert_eq!(editor.browser.folder, Path::new(""));
    assert!(
        matches!(&editor.dialog, Some(crate::editor::Dialog::Report(errors)) if errors.len() == 1)
    );
}

#[test]
fn dropping_a_file_on_a_folder_moves_it() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().join("assets");
    std::fs::create_dir_all(root.join("Archive")).unwrap();
    std::fs::write(root.join("notes.txt"), b"test asset").unwrap();
    let mut editor = Editor::new(project.path(), PathBuf::new()).unwrap();
    let ctx = egui::Context::default();
    let position = pos2(24., 24.);
    let frame = |pressed, action: &mut Option<Action>| {
        let events = vec![
            egui::Event::PointerMoved(position),
            egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        crate::checks::ui_frame(
            &ctx,
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320., 240.))),
                events,
                ..Default::default()
            },
            |ui| {
                let response = ui.interact(
                    Rect::from_min_size(egui::Pos2::ZERO, vec2(112., 48.)),
                    ui.scope_id().with("folder"),
                    Sense::click(),
                );
                folder_drop(&response, Path::new("Archive"), action);
            },
        );
    };
    let mut action = None;
    frame(true, &mut action);
    assert!(action.is_none());
    egui::DragAndDrop::set_payload(&ctx, PathBuf::from("notes.txt"));
    frame(false, &mut action);
    let action = action.expect("folder drop should produce an action");
    assert!(matches!(action, Action::DropIn(..)));
    action.apply(&mut editor, &View::default());
    assert!(!root.join("notes.txt").exists());
    assert_eq!(
        std::fs::read(root.join("Archive/notes.txt")).unwrap(),
        b"test asset"
    );
}
