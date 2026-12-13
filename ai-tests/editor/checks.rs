use std::{
    fs,
    path::{Path, PathBuf},
};

use astrae_assets::{
    Assets,
    authoring::{Document, Node},
};
use glam::Vec3;

use crate::{editor::Editor, files, import};

fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets");
    fs::create_dir(&assets).unwrap();
    fs::create_dir(assets.join("models")).unwrap();
    fs::write(
        assets.join("models/crate.glb"),
        include_bytes!("../../assets/crate.glb"),
    )
    .unwrap();
    (dir, assets)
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
fn scene_model_opens_in_one_read_only_tab_and_leaves_the_scene_intact() {
    let (project, root) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    let mesh = PathBuf::from("models/crate.glb");
    editor
        .add_model(mesh.clone(), Vec3::new(1., 2., 3.))
        .unwrap();
    let original = editor.tab().document.clone();
    let selected = editor.tab().selected_node();
    let asset = fs::read(root.join(&mesh)).unwrap();
    editor.create();
    editor.activate(0);

    editor.open_model(mesh.clone()).unwrap();
    editor.open_model(mesh.clone()).unwrap();
    assert_eq!(editor.tabs.len(), 3);
    assert!(editor.tab().is_model);
    assert!(!editor.tab().dirty());
    assert_eq!(editor.tab().path.as_ref(), Some(&mesh));
    assert_eq!(editor.tab().document.nodes.len(), 1);
    assert!(editor.preview_snapshot().is_err());
    assert!(editor.begin_save(2, false).is_err());
    assert!(editor.add_model(mesh.clone(), Vec3::ZERO).is_err());
    assert!(editor.dialog.is_none());

    editor.ask_close(2);
    assert!(editor.dialog.is_none());
    assert_eq!(editor.tab().document, original);
    assert_eq!(editor.tab().selected_node(), selected);
    assert_eq!(fs::read(root.join(mesh)).unwrap(), asset);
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
fn scene_hierarchy_composes_and_rejects_cycles() {
    let mut doc = Document::new("Hierarchy".into());
    let mut parent = Node::new(1, "Group".into(), None);
    parent.transform.translation = [8., 0., 0.];
    parent.transform.scale = 2.;
    let mut item = Node::new(2, "Object".into(), Some("model.glb".into()));
    item.parent = Some(1);
    item.transform.translation = [1., 0., 0.];
    doc.nodes = vec![item, parent];
    assert_eq!(doc.world_poses().unwrap()[&2].0.w_axis.x, 10.);
    doc.nodes[1].parent = Some(2);
    assert!(doc.bytes().is_err());
}

#[test]
fn import_legacy_and_modern_without_touching_source() {
    let (_source, assets) = project();
    let (_target, root) = project();
    let source_mesh = fs::read(assets.join("models/crate.glb")).unwrap();
    for (name, data) in [
        (
            "legacy.scene",
            r#"{"scene":{"label":"Imported"},"models":[{"asset":"models/crate.glb","pose":{"position":[1,2,3]}},{"asset":"missing.fbx"}]}"#,
        ),
        (
            "modern.scene",
            r#"{"format":"bevy_scene","version":1,"id":"example","name":"Imported","resources":{"cube":{"kind":"model","path":"models/crate.glb"}},"entities":[{"id":"obj","model":"cube","transform":{"translation":[1,2,3]}}]}"#,
        ),
    ] {
        let path = assets.join(name);
        fs::write(&path, data).unwrap();
        let (doc, warnings) = import::copy_scene(&path, &root).unwrap();
        assert!(!warnings.is_empty());
        assert_eq!(doc.nodes[0].transform.translation, [1., 2., 3.]);
        assert!(
            doc.nodes[0]
                .mesh
                .as_ref()
                .is_some_and(|p| root.join(p).exists())
        );
        assert_eq!(
            doc.load(&root, &mut Assets::default())
                .unwrap()
                .objects
                .len(),
            1
        );
        assert_eq!(fs::read(&path).unwrap(), data.as_bytes());
        assert_eq!(
            fs::read(assets.join("models/crate.glb")).unwrap(),
            source_mesh
        );
    }
}

#[test]
#[ignore = "set ASTRAE_BEVY_EDITOR to the source editor checkout"]
fn import_actual_bevy_editor_fixture() {
    let source = PathBuf::from(std::env::var_os("ASTRAE_BEVY_EDITOR").expect("ASTRAE_BEVY_EDITOR"));
    let file = source.join("tests/fixtures/native/assets/scenes/workshop.scene");
    let before = fs::read(&file).unwrap();
    let mesh = file
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("models/block.glb");
    let mesh_before = fs::read(&mesh).unwrap();
    let (_project, root) = project();
    let (doc, _) = import::copy_scene(&file, &root).unwrap();
    assert!(
        doc.nodes
            .iter()
            .any(|node| node.mesh.is_some() && node.transform.translation == [-2., 0., 0.])
    );
    assert!(
        !doc.load(&root, &mut Assets::default())
            .unwrap()
            .objects
            .is_empty()
    );
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(fs::read(&mesh).unwrap(), mesh_before);
}

#[test]
fn native_scenes_roundtrip_components_and_resource_ids() {
    use astrae_assets::authoring::native;
    let (dir, root) = project();
    let file = root.join("Roundtrip.scene");
    fs::write(&file, r#"{
        "format":"bevy_scene","version":1,"id":"93cb6f27-7a61-4a6f-a694-0ebcc2c0c026","name":"Native",
        "settings":{"environment":{"tonemapping":"ag_x"}},
        "resources":{
           "mesh":{"kind":"model","path":"models/crate.glb"},
           "movie":{"kind":"animation","data":{"clip":"Idle"}}
        },
        "entities":[{"id":"group","order":4},
            {"id":"cube","parent":"group","model":"mesh","transform":{"scale":[1,2,3]},
            "components":{"game.Animation.v1":{"clip":{"$resource":"movie"}}}}]
    }"#).unwrap();
    let original = native::read_source(&file).unwrap();
    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.open("Roundtrip.scene".into()).unwrap();
    let item = editor
        .tab()
        .document
        .nodes
        .iter_mut()
        .find(|node| node.mesh.is_some())
        .unwrap();
    item.transform.translation = [3.0, 1.0, -1.0];
    editor
        .save(editor.active, "Roundtrip.scene".into())
        .unwrap();
    let saved = native::read_source(&file).unwrap();
    let item = saved
        .entities
        .iter()
        .find(|entity| entity.id == "cube")
        .unwrap();
    assert_eq!(item.transform.scale, [1., 2., 3.]);
    assert_eq!(item.transform.translation, [3., 1., -1.]);
    assert_eq!(item.parent.as_deref(), Some("group"));
    assert_eq!(item.model.as_deref(), Some("mesh"));
    assert_eq!(
        item.components["game.Animation.v1"]["clip"]["$resource"],
        "movie"
    );
    assert_eq!(
        saved.settings["environment"],
        original.settings["environment"]
    );
    assert_eq!(saved.resources, original.resources);
    assert_eq!(saved.id, original.id);
    editor.save(editor.active, "Copy.scene".into()).unwrap();
    assert_ne!(
        native::read_source(&root.join("Copy.scene")).unwrap().id,
        original.id
    );
    editor
        .move_file(Path::new("models"), Path::new("meshes"))
        .unwrap();
    let saved = native::read_source(&file).unwrap();
    assert_eq!(
        saved.resources["mesh"].path.as_deref(),
        Some("meshes/crate.glb")
    );
}

#[test]
fn original_composition_matches_packed_scene() {
    use astrae_assets::authoring::native;
    let Some(editor_root) = std::env::var_os("ASTRAE_BEVY_EDITOR") else {
        return;
    };
    let (dir, root) = project();
    let examples = PathBuf::from(editor_root).join("examples/scene-format");
    for name in ["room.scene", "lamp.scene"] {
        fs::copy(examples.join(name), root.join(name)).unwrap();
    }
    let scene = root.join("room.scene");
    let before = fs::read(&scene).unwrap();
    let source = native::open(&scene, &root).unwrap();
    assert!(source.native.is_none());
    assert!(source.nodes.len() >= 4);
    let packed = root.join("room.sceneb");
    native::cook_to(&scene, &packed).unwrap();
    let runtime = native::open(&packed, &root).unwrap();
    assert_eq!(runtime.nodes, source.nodes);
    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.open("room.scene".into()).unwrap();
    assert!(editor.save(editor.active, "room.scene".into()).is_err());
    assert_eq!(fs::read(scene).unwrap(), before);
}

#[test]
fn grouped_hierarchy_duplicates_and_deletes_each_branch_once() {
    use crate::selection::Target;
    use egui::Modifiers;

    let (project, _) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    let tab = editor.tab();
    tab.insert("root".into(), None, Vec3::ZERO);
    tab.insert("child".into(), None, Vec3::X);
    tab.insert("grandchild".into(), None, Vec3::Y);
    let root = tab.document.nodes[0].id;
    let child = tab.document.nodes[1].id;
    tab.document.nodes[1].parent = Some(root);
    tab.document.nodes[2].parent = Some(child);
    tab.selection.replace(Some(Target::Node(root)));
    tab.selection
        .apply([Target::Node(child)], Modifiers::SHIFT, true);
    assert_eq!(tab.selected_node(), Some(child));

    let original = tab.document.clone();
    tab.clone_selected();
    assert_eq!(tab.document.nodes.len(), 6);
    let cloned = &tab.document.nodes[3..];
    assert_eq!(cloned[1].parent, Some(cloned[0].id));
    assert_eq!(cloned[2].parent, Some(cloned[1].id));
    assert_eq!(tab.selected_node(), Some(cloned[1].id));
    tab.delete_selected();
    assert_eq!(tab.document, original);
    assert!(tab.selection.active().is_none());
    tab.undo();
    assert_eq!(tab.document.nodes.len(), 6);
    tab.undo();
    assert_eq!(tab.document, original);
}

#[test]
fn scene_selection_keeps_active_order_and_gives_control_priority() {
    use crate::selection::{Selection, Target};
    use egui::Modifiers;

    let mut selection = Selection::default();
    let [a, b, c] = [Target::Node(1), Target::Node(2), Target::Camera];
    selection.apply([a, b], Modifiers::NONE, false);
    selection.apply([a, c], Modifiers::SHIFT, false);
    assert_eq!(selection.active(), Some(c));
    selection.apply([c], Modifiers::SHIFT, true);
    assert_eq!(selection.active(), Some(b));
    selection.apply([b, c], Modifiers::CTRL | Modifiers::SHIFT, false);
    assert_eq!(selection.active(), Some(a));
    assert!(!selection.contains(c));
}

#[test]
fn parent_space_rotation_preserves_orientation_with_signed_scales() {
    use crate::transform::{components, local_rotation};
    use glam::{EulerRot, Mat4, Quat};

    let parent = Mat4::from_scale_rotation_translation(
        Vec3::new(2., 0.7, -4.),
        Quat::from_euler(EulerRot::XYZ, 0.5, -0.4, 0.3),
        Vec3::new(-1., 2., 3.),
    );
    let authored_scale = Vec3::new(1.2, -0.75, 0.9);
    let expected = Quat::from_euler(EulerRot::XYZ, 0.2, -0.6, 0.4);
    let local = local_rotation(parent, expected, authored_scale);
    let world = parent * Mat4::from_scale_rotation_translation(authored_scale, local, Vec3::X);
    let (_, actual) = components(world, authored_scale);
    assert!(expected.dot(actual).abs() > 0.99999);
}

#[test]
fn tree_drop_reorders_and_reparents_without_moving_the_branch() {
    use crate::{
        selection::Target,
        tree_order::{self, Drop},
    };
    let (project, root) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    let tab = editor.tab();
    tab.insert("A".into(), None, Vec3::new(4., 1., 2.));
    tab.insert("B".into(), None, Vec3::new(-2., 2., 0.));
    tab.insert("Child".into(), None, Vec3::new(1., 2., 3.));
    tab.insert("C".into(), None, Vec3::ZERO);
    let [a, b, child, c] = std::array::from_fn(|i| tab.document.nodes[i].id);
    tab.document.nodes[2].parent = Some(a);
    tab.document.nodes[1].transform.rotation_degrees = [27., 44., 5.];
    tab.document.nodes[1].transform.scale = 2.;
    let before = tab.document.clone();

    assert!(tree_order::place(tab, c, Drop::Before(a)).unwrap());
    assert_eq!(tab.document.nodes[0].id, c);
    assert!(!tree_order::place(tab, c, Drop::Before(a)).unwrap());
    let steps = tab.undo.len();
    assert!(tree_order::place(tab, a, Drop::Inside(b)).unwrap());
    assert_eq!(tab.undo.len(), steps + 1);
    let world = tab.document.world_poses().unwrap();
    let original = before.world_poses().unwrap();
    for id in [a, child] {
        assert!(world[&id].0.abs_diff_eq(original[&id].0, 1e-5));
    }
    assert_eq!(tab.reveal_in_tree, Some(Target::Node(a)));
    assert!(tree_order::place(tab, b, Drop::Inside(child)).is_err());

    editor.save(0, "Tree.scene".into()).unwrap();
    let reopened = Document::read(&root.join("Tree.scene")).unwrap();
    let root_order: Vec<_> = reopened
        .nodes
        .iter()
        .filter(|n| n.parent.is_none())
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(root_order, ["C", "B"]);
    let parent = reopened
        .nodes
        .iter()
        .find(|node| node.name == "B")
        .unwrap()
        .id;
    let branch = reopened.nodes.iter().find(|node| node.name == "A").unwrap();
    assert_eq!(branch.parent, Some(parent));
    assert!(tree_order::place(editor.tab(), a, Drop::Root).unwrap());
    assert!(
        editor.tab().document.world_poses().unwrap()[&child]
            .0
            .abs_diff_eq(original[&child].0, 1e-5)
    );
    editor.tab().undo();
    assert!(
        editor
            .tab()
            .document
            .nodes
            .iter()
            .any(|node| node.id == a && node.parent == Some(b))
    );
}

#[test]
fn tree_order_updates_existing_native_sibling_ranks() {
    use crate::tree_order::{self, Drop};
    use astrae_assets::authoring::native;

    let (project, root) = project();
    let mut editor = Editor::new(project.path(), "astrae.exe".into()).unwrap();
    let tab = editor.tab();
    for name in ["Root", "A", "B", "C"] {
        tab.insert(name.into(), None, Vec3::ZERO);
    }
    let root_id = tab.document.nodes[0].id;
    for node in &mut tab.document.nodes[1..] {
        node.parent = Some(root_id);
    }
    editor.save(0, "Native.scene".into()).unwrap();
    let c = editor.tab().document.nodes[3].id;
    let a = editor.tab().document.nodes[1].id;
    assert!(tree_order::place(editor.tab(), c, Drop::Before(a)).unwrap());
    editor.save(0, "Native.scene".into()).unwrap();
    let path = root.join("Native.scene");
    let source = native::read_source(&path).unwrap();
    assert!(
        source
            .entities
            .iter()
            .any(|node| node.id == format!("astrae_{c}"))
    );
    let doc = Document::read(&path).unwrap();
    let names = doc
        .nodes
        .iter()
        .filter(|node| node.parent.is_some())
        .map(|n| n.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["C", "A", "B"]);
}

#[test]
fn selection_brackets_merge_visible_children_in_the_roots_axes() {
    use crate::selection_outline;
    use glam::{Mat4, Quat};
    use std::collections::HashMap;

    let root = Mat4::from_scale_rotation_translation(
        Vec3::new(2., 0.5, -3.),
        Quat::from_rotation_z(0.6),
        Vec3::new(3., 2., -4.),
    );
    let child = root
        * Mat4::from_rotation_translation(
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_4),
            Vec3::X * 4.,
        );
    let poses = HashMap::from([
        (1, (root, true)),
        (2, (child, true)),
        (3, (Mat4::from_translation(Vec3::splat(75.)), false)),
    ]);
    let children = HashMap::from([(1, vec![2, 3])]);
    let bounds = |id| (id == 2 || id == 3).then_some((-Vec3::ONE, Vec3::ONE));
    let (min, max, matrix) = selection_outline::bounds(1, &poses, &children, bounds).unwrap();
    let extent = Vec3::new(2.0_f32.sqrt(), 2.0_f32.sqrt(), 1.);
    assert!(min.abs_diff_eq(Vec3::X * 4. - extent, 1e-5));
    assert!(max.abs_diff_eq(Vec3::X * 4. + extent, 1e-5));
    assert_eq!(matrix, root);
}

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
        let _ = ctx.run_ui(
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
        selection::Target,
        sidebar::Sidebar,
        view::{Preview, View, project as project_point},
    };
    use astrae_render::{Gpu, vulkan_instance};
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

    let instance = vulkan_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false)).unwrap();
    let mut renderer = egui_wgpu::Renderer::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        Default::default(),
    );
    let mut preview = Preview::new(&gpu, &mut renderer);
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut sidebar = Sidebar::default();
    let mut view = View::default();
    let mut time = 0.0;
    let mut frame = |editor: &mut Editor, view: &mut View, events| {
        let doc = &editor.active_scene().unwrap().document;
        preview.sync(&gpu, doc, &editor.root, false).unwrap();
        time += 0.1;
        ctx.run_ui(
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
                    .show_inside(ui, |ui| {
                        view.show(ui, editor, &preview, None, &SceneInput::default(), false);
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
        let output = ctx.run_ui(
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
        (tab_rect, dot)
    };
    let (dirty_rect, dirty_dot) = capture(editor.tab(), None);
    assert!(dirty_dot);
    let (_, hovered_dot) = capture(editor.tab(), Some(dirty_rect.center()));
    assert!(!hovered_dot);
    let (_, outside_dot) = capture(editor.tab(), Some(Pos2::new(520., 95.)));
    assert!(outside_dot);
    editor.save(0, "Example.scene".into()).unwrap();
    let (saved_rect, saved_dot) = capture(editor.tab(), None);
    assert_eq!(dirty_rect, saved_rect);
    assert!(!saved_dot);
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
