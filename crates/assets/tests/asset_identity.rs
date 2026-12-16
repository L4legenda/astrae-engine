use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use astrae_assets::{
    Assets,
    authoring::{Document, Node, native, resolve_asset},
    registry::{self, Scanner},
};

fn write(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn initial_scan_creates_a_portable_manifest_and_the_cache_avoids_rehash() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "models/chair.glb", b"chair model");
    write(root, "texture.png", b"pixels");

    let mut scanner = Scanner::new(root).unwrap();
    let first = scanner.run(None).unwrap();
    assert_eq!(first.hashed, 17);
    let manifest = fs::read(root.join(registry::FILE)).unwrap();
    let uid = registry::index(root)
        .unwrap()
        .uid("models/chair.glb")
        .unwrap()
        .to_owned();

    let mut scanner = Scanner::new(root).unwrap();
    let second = scanner.run(None).unwrap();
    assert_eq!(second.hashed, 0);
    assert_eq!(fs::read(root.join(registry::FILE)).unwrap(), manifest);
    assert_eq!(
        registry::index(root)
            .unwrap()
            .uid("models/chair.glb")
            .unwrap(),
        uid
    );
}

#[test]
fn rename_keeps_the_uid_and_old_paths_stay_resolvable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "old.fbx", b"model");
    let mut scanner = Scanner::new(root).unwrap();
    scanner.run(None).unwrap();
    let uid = registry::index(root)
        .unwrap()
        .uid("old.fbx")
        .unwrap()
        .to_owned();

    fs::rename(root.join("old.fbx"), root.join("new.fbx")).unwrap();
    let scope = BTreeSet::from(["old.fbx".into(), "new.fbx".into()]);
    scanner
        .events(Some(&scope), &[("old.fbx".into(), "new.fbx".into())])
        .unwrap();

    let index = registry::index(root).unwrap();
    assert_eq!(index.uid("new.fbx"), Some(uid.as_str()));
    assert_eq!(index.resolve("old.fbx", None), "new.fbx");
    assert_eq!(index.resolve("old.fbx", Some(&uid)), "new.fbx");
}

#[test]
fn clean_checkout_recovers_moves_and_requires_relink_for_ambiguous_copies() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "t.png", b"same");
    write(root, "chair.glb", b"unique");
    let mut scanner = Scanner::new(root).unwrap();
    scanner.run(None).unwrap();
    let index = registry::index(root);
    let texture = index.as_ref().unwrap().uid("t.png").unwrap().to_owned();
    let model = index.as_ref().unwrap().uid("chair.glb").unwrap().to_owned();
    drop(index);

    fs::rename(root.join("chair.glb"), root.join("c.glb")).unwrap();
    fs::rename(root.join("t.png"), root.join("one.png")).unwrap();
    fs::copy(root.join("one.png"), root.join("two.png")).unwrap();
    fs::remove_file(root.join(registry::CACHE)).unwrap();

    let mut scanner = Scanner::new(root).unwrap();
    scanner.run(None).unwrap();
    let index = registry::index(root).unwrap();
    assert_eq!(index.uid("c.glb"), Some(model.as_str()));
    assert_ne!(index.uid("one.png"), Some(texture.as_str()));
    assert_ne!(index.uid("two.png"), Some(texture.as_str()));
    assert_eq!(index.missing().count(), 1);
    assert!(
        index
            .resolve("t.png", Some(&texture))
            .starts_with(".astrae-engine/missing/")
    );

    scanner.relink(&texture, "two.png").unwrap();
    let index = registry::index(root).unwrap();
    assert_eq!(index.resolve("t.png", Some(&texture)), "two.png");
    assert_eq!(index.resolve("t.png", None), "two.png");
}

#[test]
fn native_scene_stores_and_reopens_uids_across_a_move() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/crate.glb");
    fs::copy(source, root.join("crate.glb")).unwrap();

    let mut scanner = Scanner::new(root).unwrap();
    scanner.run(None).unwrap();
    let uid = registry::index(root)
        .unwrap()
        .uid("crate.glb")
        .unwrap()
        .to_owned();

    let mut document = Document::new("Test".into());
    let mut node = Node::new(1, "Crate".into(), Some("crate.glb".into()));
    node.mesh_uid = Some(uid.clone());
    document.nodes.push(node);
    let (bytes, _) = native::save(&document, false).unwrap();
    let scene_path = root.join("test.scene");
    fs::write(&scene_path, bytes).unwrap();
    let source = native::read_source(&scene_path).unwrap();
    assert!(
        source
            .resources
            .values()
            .any(|resource| resource.uid.as_deref() == Some(uid.as_str()))
    );

    fs::rename(root.join("crate.glb"), root.join("moved.glb")).unwrap();
    let scope = BTreeSet::from(["crate.glb".into(), "moved.glb".into()]);
    scanner
        .events(Some(&scope), &[("crate.glb".into(), "moved.glb".into())])
        .unwrap();

    let reopened = native::open(&scene_path, root).unwrap();
    assert_eq!(
        reopened.nodes[0].mesh.as_deref(),
        Some(Path::new("moved.glb"))
    );
    assert_eq!(reopened.nodes[0].mesh_uid.as_deref(), Some(uid.as_str()));

    // A stale path hint still loads through the stored UID.
    let mut stale = reopened.clone();
    stale.nodes[0].mesh = Some("crate.glb".into());
    let scene = stale.load(root, &mut Assets::default()).unwrap();
    assert_eq!(scene.objects.len(), 1);
    assert_eq!(
        resolve_asset(root, Path::new("crate.glb")).unwrap(),
        root.canonicalize().unwrap().join("moved.glb")
    );
}

#[test]
fn scenes_are_indexed_while_other_json_keeps_path_identity() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "levels/room.scene", b"scene source");
    write(root, "levels/room.sceneb", b"packed scene");
    write(root, "scene.json", b"{\"version\":1}");
    write(root, "materials/ivory.json", b"{}");
    write(root, "levels/room.json", b"{}");

    let mut scanner = Scanner::new(root).unwrap();
    scanner.run(None).unwrap();
    let index = registry::index(root).unwrap();
    assert!(index.uid("levels/room.scene").is_some());
    assert!(index.uid("levels/room.sceneb").is_some());
    assert!(index.uid("scene.json").is_some());
    assert!(index.uid("materials/ivory.json").is_none());
    assert!(index.uid("levels/room.json").is_none());
}

#[test]
fn a_moved_scene_keeps_its_uid_and_nested_references_still_open() {
    use bevy_scene_format::{Entity, Instance, Resource, Scene};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut child = Scene::new("Child");
    child.entities.push(Entity::new("child_group"));
    fs::write(root.join("child.scene"), child.to_source().unwrap()).unwrap();

    let mut scanner = Scanner::new(root).unwrap();
    scanner.run(None).unwrap();
    let uuid = registry::index(root)
        .unwrap()
        .uid("child.scene")
        .unwrap()
        .to_owned();

    let mut parent = Scene::new("Parent");
    let mut resource = Resource::external("scene", "child.scene");
    resource.uid = Some(uuid.clone());
    parent.resources.insert("child".into(), resource);
    let mut entity = Entity::new("instance");
    entity.instance = Some(Instance {
        resource: "child".into(),
        overrides: Default::default(),
    });
    parent.entities.push(entity);
    let parent_path = root.join("parent.scene");
    fs::write(&parent_path, parent.to_source().unwrap()).unwrap();

    fs::create_dir_all(root.join("levels")).unwrap();
    fs::rename(root.join("child.scene"), root.join("levels/child.scene")).unwrap();
    let scope = BTreeSet::from(["child.scene".into(), "levels/child.scene".into()]);
    scanner
        .events(
            Some(&scope),
            &[("child.scene".into(), "levels/child.scene".into())],
        )
        .unwrap();

    let index = registry::index(root).unwrap();
    assert_eq!(index.uid("levels/child.scene"), Some(uuid.as_str()));
    assert_eq!(index.resolve("child.scene", None), "levels/child.scene");
    let document = native::open(&parent_path, root).unwrap();
    assert!(!document.nodes.is_empty());
}
