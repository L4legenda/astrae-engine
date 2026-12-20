use glam::Vec3;

use crate::editor::Editor;

use super::project;

#[test]
fn outliner_mouse_drags_and_eye_use_separate_actions() {
    use crate::{selection::Target, sidebar::Sidebar, view::View};
    use egui::{Context, Event, Modifiers, PointerButton, RawInput, Rect, pos2, vec2};

    let (project, _) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    let tab = editor.tab();
    tab.insert("Target".into(), None, Vec3::ZERO);
    let id = tab.document.nodes[0].id;
    tab.insert("Second".into(), None, Vec3::ZERO);
    let source = tab.document.nodes[1].id;
    tab.selection.replace(Some(Target::Node(id)));
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut sidebar = Sidebar::default();
    let mut view = View::default();
    let mut time = 0.0;
    let eye = pos2(979., 116.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let mut frame = |editor: &mut Editor, events| {
        time += 0.1;
        crate::checks::ui_frame(
            &ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000., 720.))),
                time: Some(time),
                events,
                ..RawInput::default()
            },
            |ui| sidebar.show(ui, editor, &mut view),
        );
    };
    frame(&mut editor, Vec::new());
    for expected in [false, true] {
        frame(&mut editor, vec![Event::PointerMoved(eye)]);
        frame(&mut editor, vec![button(eye, true)]);
        frame(&mut editor, vec![button(eye, false)]);
        assert_eq!(editor.tab().document.nodes[0].visible, expected);
        assert!(editor.tab().selection.contains(Target::Node(id)));
    }

    let second = pos2(820., 146.);
    let before_first = pos2(820., 104.);
    frame(&mut editor, vec![Event::PointerMoved(second)]);
    frame(&mut editor, vec![button(second, true)]);
    frame(&mut editor, vec![Event::PointerMoved(before_first)]);
    frame(&mut editor, vec![button(before_first, false)]);
    assert_eq!(editor.tab().document.nodes[0].id, source);
    assert_eq!(editor.tab().selected_node(), Some(source));

    let first = pos2(820., 116.);
    frame(&mut editor, vec![Event::PointerMoved(first)]);
    frame(&mut editor, vec![button(first, true)]);
    frame(&mut editor, vec![Event::PointerMoved(second)]);
    frame(&mut editor, vec![button(second, false)]);
    assert_eq!(editor.tab().document.nodes[1].parent, Some(id));
}

#[test]
fn picking_reveals_the_tree_row_and_visibility_updates_the_live_viewport() {
    use crate::{
        navigation::{SceneInput, aspect},
        preview::{PreviewScene, ViewportContent},
        selection::Target,
        sidebar::Sidebar,
        view::{View, project as project_point},
    };
    use egui::{Context, Event, Modifiers, PointerButton, RawInput, Rect, Shape, pos2, vec2};

    let (project, _) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    editor.tab().insert("Group".into(), None, Vec3::ZERO);
    let group = editor.tab().document.nodes[0].id;
    editor
        .add_model("models/crate.glb".into(), Vec3::ZERO)
        .unwrap();
    let tab = editor.tab();
    let mesh = tab.document.nodes[1].id;
    tab.document.nodes[1].parent = Some(group);
    tab.document.camera.position = [30., 20., 40.];
    tab.folded.insert(group);
    tab.selection.replace(None);

    let mut scene = PreviewScene::default();
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut sidebar = Sidebar::default();
    let mut view = View::default();
    let mut time = 0.0;
    let mut frame = |editor: &mut Editor, view: &mut View, events| {
        let doc = &editor.active_scene().unwrap().document;
        scene.sync(doc, &editor.root, false).unwrap();
        let preview = ViewportContent {
            scene: &scene,
            viewport: None,
            camera: None,
            placement: None,
        };
        time += 0.1;
        crate::checks::ui_frame(
            &ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000., 720.))),
                time: Some(time),
                events,
                ..RawInput::default()
            },
            |ui| {
                sidebar.show(ui, editor, view);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        view.show(ui, editor, preview, None, &SceneInput::default(), false);
                    });
            },
        )
        .shapes
    };
    let click = |point| {
        [
            vec![Event::PointerMoved(point)],
            vec![Event::PointerButton {
                pos: point,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
            vec![Event::PointerButton {
                pos: point,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        ]
    };
    let outlines = |shapes: &[egui::epaint::ClippedShape]| {
        shapes.iter().filter(|shape| {
        matches!(shape.shape, Shape::LineSegment { stroke, .. } if stroke.color == egui::Color32::from_rgb(255, 163, 43))
    }).count()
    };
    let first = frame(&mut editor, &mut view, Vec::new());
    assert_eq!(outlines(&first), 0);
    let point = project_point(
        view.camera().matrix(aspect(view.rect)),
        view.rect,
        Vec3::ZERO,
    )
    .unwrap();
    for events in click(point) {
        frame(&mut editor, &mut view, events);
    }
    let selected = frame(&mut editor, &mut view, Vec::new());
    assert_eq!(editor.tab().selection.active(), Some(Target::Node(mesh)));
    assert!(!editor.tab().folded.contains(&group));
    assert!(outlines(&selected) >= 20);

    for events in click(pos2(979., 146.)) {
        frame(&mut editor, &mut view, events);
    }
    assert!(!editor.tab().document.nodes[1].visible);
    assert_eq!(editor.tab().selection.active(), Some(Target::Node(mesh)));
    assert_eq!(outlines(&frame(&mut editor, &mut view, Vec::new())), 0);
    for events in click(point) {
        frame(&mut editor, &mut view, events);
    }
    assert!(editor.tab().selection.active().is_none());
}
