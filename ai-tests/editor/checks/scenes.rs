use std::{fs, path::PathBuf};

use astrae_assets::authoring::{Document, Node};
use glam::Vec3;

use crate::editor::Editor;

use super::project;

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
    let steps = tab.undo_len();
    assert!(tree_order::place(tab, a, Drop::Inside(b)).unwrap());
    assert_eq!(tab.undo_len(), steps + 1);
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
