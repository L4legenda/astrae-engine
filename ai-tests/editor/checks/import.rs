use std::{
    fs,
    path::{Path, PathBuf},
};

use astrae_assets::{Assets, authoring::bevy};

use crate::editor::Editor;

use super::project;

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
        let (doc, warnings) = bevy::copy_scene(&path, &root).unwrap();
        assert_eq!(warnings.is_empty(), name == "modern.scene");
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
fn importing_a_native_bevy_scene_copies_the_graph_and_preserves_instances() {
    use astrae_assets::authoring::native;
    use bevy_scene_format::{Entity, EntityPatch, Instance, Resource, Scene};
    let (_source, assets) = project();
    let (target, root) = project();
    let mut child = Scene::new("Workshop");
    child.resources.insert(
        "mesh".into(),
        Resource::external("model", "models/crate.glb"),
    );
    let mut prop = Entity::new("prop");
    prop.model = Some("mesh".into());
    child.entities.push(prop);
    let mut entry = Scene::new("Scene");
    entry
        .resources
        .insert("child".into(), Resource::external("scene", "Child.scene"));
    for (id, label) in [("a", "Near"), ("b", "Far")] {
        let mut mount = Entity::new(id);
        mount.instance = Some(Instance {
            resource: "child".into(),
            overrides: [(
                "prop".into(),
                EntityPatch {
                    name: Some(label.into()),
                    ..Default::default()
                },
            )]
            .into(),
        });
        entry.entities.push(mount);
    }
    for (name, scene) in [("Root.scene", &entry), ("Child.scene", &child)] {
        fs::write(assets.join(name), scene.to_source().unwrap()).unwrap();
    }
    let mut editor = Editor::new(target.path(), "astrae.exe".into()).unwrap();
    editor.import(&assets.join("Root.scene")).unwrap();
    editor.save(editor.active, "Imported.scene".into()).unwrap();
    let file = root.join("Imported.scene");
    let saved = native::read_source(&file).unwrap();
    assert_ne!(saved.id, entry.id);
    assert_eq!(
        saved
            .entities
            .iter()
            .filter(|entity| entity.instance.is_some())
            .count(),
        2
    );
    let link = &saved.resources["child"];
    assert!(link.uid.is_some());
    let copied = native::read_source(&root.join(link.path.as_deref().unwrap())).unwrap();
    assert_ne!(copied.id, child.id);
    assert!(
        root.join(copied.resources["mesh"].path.as_deref().unwrap())
            .is_file()
    );
    assert_eq!(
        native::read_source(&assets.join("Child.scene")).unwrap(),
        child
    );
    let reopened = native::open(&file, &root).unwrap();
    assert!(reopened.nodes.iter().any(|node| node.name == "Near"));
    assert!(reopened.nodes.iter().any(|node| node.name == "Far"));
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
    let (doc, _) = bevy::copy_scene(&file, &root).unwrap();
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
    assert!(doc.nodes.iter().any(|node| node.camera.is_some()));
    assert!(doc.environment.background);
    assert!(
        doc.environment
            .map
            .as_ref()
            .is_some_and(|path| root.join(path).is_file())
    );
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
    assert_eq!(saved.resources["movie"], original.resources["movie"]);
    assert_eq!(
        saved.resources["mesh"].kind,
        original.resources["mesh"].kind
    );
    assert_eq!(
        saved.resources["mesh"].path,
        original.resources["mesh"].path
    );
    let mesh_uid = saved.resources["mesh"]
        .uid
        .clone()
        .expect("saved model resource must carry a stable UID");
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
    assert_eq!(
        saved.resources["mesh"].uid.as_deref(),
        Some(mesh_uid.as_str())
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
    assert!(source.native.is_some());
    assert!(source.nodes.len() >= 4);
    let packed = root.join("room.sceneb");
    native::cook_to(&scene, &packed).unwrap();
    let runtime = native::open(&packed, &root).unwrap();
    assert_eq!(runtime.nodes, source.nodes);
    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.open("room.scene".into()).unwrap();
    editor.save(editor.active, "room.scene".into()).unwrap();
    assert_eq!(native::open(&scene, &root).unwrap().nodes, source.nodes);
    let before = bevy_scene_format::Scene::from_slice(&before).unwrap();
    assert_eq!(native::read_source(&scene).unwrap().id, before.id);
}

#[test]
fn nested_scene_saves_overrides_and_survives_file_moves() {
    use astrae_assets::authoring::native;
    use bevy_scene_format::{Entity, Scene};

    let (dir, root) = project();
    let file = root.join("Child.scene");
    let mut child = Scene::new("Child");
    child.entities.push(Entity::new("shape"));
    fs::write(&file, child.to_source().unwrap()).unwrap();
    let original = fs::read(&file).unwrap();

    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.create();
    editor
        .add_scene_instance(Path::new("Child.scene"), glam::Vec3::X)
        .unwrap();
    let id = editor
        .tab()
        .document
        .nodes
        .iter()
        .find(|node| node.name == "shape")
        .unwrap()
        .id;
    let node = editor
        .tab()
        .document
        .nodes
        .iter_mut()
        .find(|node| node.id == id)
        .unwrap();
    node.name = "Local name".into();
    node.visible = false;
    editor.save(editor.active, "Parent.scene".into()).unwrap();
    assert_eq!(fs::read(&file).unwrap(), original);
    let saved = native::read_source(&root.join("Parent.scene")).unwrap();
    assert_eq!(saved.entities.len(), 1);
    assert_eq!(
        saved.entities[0].instance.as_ref().unwrap().overrides["shape"]
            .name
            .as_deref(),
        Some("Local name")
    );
    assert!(
        saved
            .resources
            .values()
            .any(|resource| resource.kind == "scene" && resource.uid.is_some())
    );

    editor
        .move_file(Path::new("Child.scene"), Path::new("Renamed.scene"))
        .unwrap();
    let parent = native::open(&root.join("Parent.scene"), &root).unwrap();
    assert!(
        parent
            .nodes
            .iter()
            .any(|node| node.name == "Local name" && !node.visible)
    );
    editor.reset_scene_override(id).unwrap();
    assert!(
        editor
            .tab()
            .document
            .nodes
            .iter()
            .any(|node| node.id == id && node.name == "shape" && node.visible)
    );
    editor.save(editor.active, "Parent.scene".into()).unwrap();
    assert!(
        native::read_source(&root.join("Parent.scene"))
            .unwrap()
            .entities[0]
            .instance
            .as_ref()
            .unwrap()
            .overrides
            .is_empty()
    );
}

#[test]
fn nested_order_is_saved_and_instance_reset_restores_the_source() {
    use astrae_assets::authoring::native;
    use bevy_scene_format::{Entity, Scene};

    let (dir, root) = project();
    let mut child = Scene::new("Child");
    child.entities.extend([Entity::new("a"), Entity::new("b")]);
    fs::write(root.join("Child.scene"), child.to_source().unwrap()).unwrap();
    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.create();
    editor
        .add_scene_instance(Path::new("Child.scene"), glam::Vec3::ZERO)
        .unwrap();
    let mount = editor.tab().selected_node().unwrap();
    let (a, b) = {
        let nodes = &editor.tab().document.nodes;
        (
            nodes.iter().find(|node| node.name == "a").unwrap().id,
            nodes.iter().find(|node| node.name == "b").unwrap().id,
        )
    };
    crate::tree_order::place(editor.tab(), b, crate::tree_order::Drop::Before(a)).unwrap();
    editor.save(editor.active, "Parent.scene".into()).unwrap();
    let path = root.join("Parent.scene");
    let visible_children = |document: &astrae_assets::authoring::Document| {
        document
            .nodes
            .iter()
            .filter(|node| node.parent.is_some())
            .map(|node| node.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        visible_children(&native::open(&path, &root).unwrap()),
        ["b", "a"]
    );
    editor.reset_scene_override(mount).unwrap();
    editor.save(editor.active, "Parent.scene".into()).unwrap();
    assert_eq!(
        visible_children(&native::open(&path, &root).unwrap()),
        ["a", "b"]
    );
}

#[test]
fn local_objects_can_attach_to_inherited_nodes_in_source_and_packed_scenes() {
    use crate::tree_order::{Drop, place};
    use astrae_assets::authoring::native;
    use bevy_scene_format::{Entity, Scene};

    let (dir, root) = project();
    let mut child = Scene::new("Child");
    let mut group = Entity::new("group");
    group.transform.translation = [2., 3., 4.];
    child.entities.push(group);
    fs::write(root.join("Child.scene"), child.to_source().unwrap()).unwrap();

    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.create();
    editor
        .add_scene_instance(Path::new("Child.scene"), glam::Vec3::X)
        .unwrap();
    let tab = editor.tab();
    let group = tab
        .document
        .nodes
        .iter()
        .find(|node| node.name == "group")
        .unwrap()
        .id;
    let position = glam::Vec3::new(5., 6., 7.);
    tab.insert("Local".into(), None, position);
    let local = tab.selected_node().unwrap();
    assert!(place(tab, local, Drop::Inside(group)).unwrap());
    assert_eq!(
        tab.document.world_poses().unwrap()[&local]
            .0
            .w_axis
            .truncate(),
        position
    );
    assert!(place(tab, group, Drop::Inside(local)).is_err());
    editor.save(editor.active, "Parent.scene".into()).unwrap();
    let path = root.join("Parent.scene");
    let source = native::read_source(&path).unwrap();
    let authored = source
        .entities
        .iter()
        .find(|entity| entity.name.as_deref() == Some("Local"))
        .unwrap();
    assert!(authored.parent.as_deref().unwrap().ends_with("/group"));
    let packed = root.join("Parent.sceneb");
    native::cook_to(&path, &packed).unwrap();
    for file in [path, packed] {
        let document = native::open(&file, &root).unwrap();
        let local = document
            .nodes
            .iter()
            .find(|node| node.name == "Local")
            .unwrap();
        let parent = document
            .nodes
            .iter()
            .find(|node| Some(node.id) == local.parent)
            .unwrap();
        assert_eq!(parent.name, "group");
        assert_eq!(
            document.world_poses().unwrap()[&local.id]
                .0
                .w_axis
                .truncate(),
            position
        );
    }
}

#[test]
fn duplicate_preserves_links_and_unpack_preserves_attachments_and_components() {
    use crate::{
        selection::Target,
        tree_order::{Drop, place},
    };
    use astrae_assets::authoring::native;
    use bevy_scene_format::{Entity, Resource, Scene};

    let (dir, root) = project();
    let mut child = Scene::new("Child");
    child.resources.insert(
        "mesh".into(),
        Resource::external("model", "models/crate.glb"),
    );
    let mut group = Entity::new("group");
    group.model = Some("mesh".into());
    let mut part = Entity::new("part");
    part.parent = Some("group".into());
    part.components
        .insert("partner".into(), serde_json::json!({"$entity": "group"}));
    child.entities.extend([group, part]);
    let child_path = root.join("Child.scene");
    let original_bytes = child.to_source().unwrap();
    fs::write(&child_path, &original_bytes).unwrap();

    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.create();
    editor
        .add_scene_instance(Path::new("Child.scene"), glam::Vec3::ZERO)
        .unwrap();
    let original_mount = editor.tab().selected_node().unwrap();
    let group = editor
        .tab()
        .document
        .nodes
        .iter_mut()
        .find(|node| node.name == "group")
        .unwrap();
    group.name = "Override".into();
    let group_id = group.id;
    editor
        .tab()
        .insert("Attachment".into(), None, glam::Vec3::Y);
    let attachment = editor.tab().selected_node().unwrap();
    place(editor.tab(), attachment, Drop::Inside(group_id)).unwrap();

    editor
        .tab()
        .selection
        .replace(Some(Target::Node(original_mount)));
    editor.duplicate_selection().unwrap();
    let copy_mount = editor.tab().selected_node().unwrap();
    assert_ne!(copy_mount, original_mount);
    let copy_group = editor
        .tab()
        .document
        .nodes
        .iter()
        .find(|node| node.parent == Some(copy_mount) && node.name == "Override")
        .unwrap()
        .id;
    assert!(
        editor
            .tab()
            .document
            .nodes
            .iter()
            .any(|node| node.name == "Attachment" && node.parent == Some(copy_group))
    );
    editor.save(editor.active, "Parent.scene".into()).unwrap();
    let parent_path = root.join("Parent.scene");
    let parent = native::read_source(&parent_path).unwrap();
    let links: Vec<_> = parent
        .entities
        .iter()
        .filter_map(|entity| entity.instance.as_ref())
        .collect();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0], links[1]);

    editor.unpack_scene_instance(copy_mount).unwrap();
    let tab = editor.tab();
    assert!(
        tab.document
            .native
            .as_ref()
            .unwrap()
            .instance_path(copy_mount)
            .is_none()
    );
    assert!(
        !tab.document
            .native
            .as_ref()
            .unwrap()
            .is_inherited(copy_group)
    );
    editor.save(editor.active, "Parent.scene".into()).unwrap();
    let parent = native::read_source(&parent_path).unwrap();
    assert_eq!(
        parent
            .entities
            .iter()
            .filter(|entity| entity.instance.is_some())
            .count(),
        1
    );
    let flattened = parent
        .entities
        .iter()
        .find(|entity| entity.name.as_deref() == Some("part"))
        .unwrap();
    let target = flattened.components["partner"]["$entity"].as_str().unwrap();
    let group = parent
        .entities
        .iter()
        .find(|entity| entity.id == target)
        .unwrap();
    assert_eq!(group.name.as_deref(), Some("Override"));
    assert_eq!(
        parent.resources[group.model.as_ref().unwrap()]
            .path
            .as_deref(),
        Some("models/crate.glb")
    );
    assert!(
        parent
            .entities
            .iter()
            .any(|entity| entity.name.as_deref() == Some("Attachment")
                && entity.parent.as_deref() == Some(target))
    );
    assert_eq!(fs::read(child_path).unwrap(), original_bytes);
}

#[test]
fn saving_a_linked_scene_refreshes_open_instances_and_keeps_local_edits() {
    use bevy_scene_format::{Entity, Scene};
    let (dir, root) = project();
    let mut child = Scene::new("Child");
    child.entities.push(Entity::new("shape"));
    fs::write(root.join("Child.scene"), child.to_source().unwrap()).unwrap();
    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.create();
    editor
        .add_scene_instance(Path::new("Child.scene"), glam::Vec3::ZERO)
        .unwrap();
    let parent = editor.active;
    editor.save(parent, "Parent.scene".into()).unwrap();
    let inherited = editor
        .tab()
        .document
        .nodes
        .iter_mut()
        .find(|node| node.name == "shape")
        .unwrap();
    inherited.visible = false;
    let id = inherited.id;

    editor.open("Child.scene".into()).unwrap();
    editor.tab().document.nodes[0].transform.translation = [2., 1., 0.];
    editor.save(editor.active, "Child.scene".into()).unwrap();
    let tab = &editor.tabs[parent];
    let inherited = tab
        .document
        .nodes
        .iter()
        .find(|node| node.id == id)
        .unwrap();
    assert_eq!(inherited.transform.translation, [2., 1., 0.]);
    assert!(!inherited.visible);
    assert!(tab.dirty());
}

#[test]
fn scene_lighting_survives_native_save_and_player_loading() {
    use astrae_assets::authoring::Document;
    use astrae_assets::lighting::LightKind;

    let (dir, root) = project();
    fs::write(root.join("Sky.hdr"), b"fixture for asset reference").unwrap();
    let mut editor = Editor::new(dir.path(), "astrae.exe".into()).unwrap();
    editor.create();
    editor
        .tab()
        .insert_light("Lamp".into(), LightKind::Point, glam::Vec3::new(1., 2., 3.));
    editor.tab().document.environment.exposure = -1.5;
    editor.tab().document.environment.ambient = 0.12;
    editor.tab().document.environment.map = Some("Sky.hdr".into());
    editor.save(editor.active, "Lighting.scene".into()).unwrap();

    let document = Document::open(&root.join("Lighting.scene"), &root).unwrap();
    let authored = document.load(&root, &mut Assets::default()).unwrap();
    assert_eq!(authored.lighting.lights.len(), 1);
    assert_eq!(
        authored.lighting.lights[0].position,
        glam::Vec3::new(1., 2., 3.)
    );
    assert_eq!(authored.lighting.lights[0].light.kind, LightKind::Point);
    assert_eq!(authored.lighting.environment.exposure, -1.5);
    assert_eq!(authored.lighting.environment.ambient, 0.12);
    assert!(authored.lighting.needs_pbr());
    editor
        .move_file(Path::new("Sky.hdr"), Path::new("NewSky.hdr"))
        .unwrap();
    let updated = Document::open(&root.join("Lighting.scene"), &root).unwrap();
    assert_eq!(
        updated.environment.map.as_deref(),
        Some(Path::new("NewSky.hdr"))
    );
    assert_eq!(updated.environment.map_uid, document.environment.map_uid);
}
