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
