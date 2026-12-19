use std::{collections::BTreeSet, fs, path::Path};

use astrae_assets::{
    Assets,
    authoring::{Document, Node},
    files::ModelFormat,
};

#[test]
fn fbx_and_glb_share_the_static_scene_loader() {
    let folder = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"));
    std::fs::copy(
        fixtures.join("tests/fixtures/triangle.fbx"),
        folder.path().join("triangle.FBX"),
    )
    .unwrap();
    std::fs::copy(
        fixtures.join("../../assets/crate.glb"),
        folder.path().join("crate.glb"),
    )
    .unwrap();
    let mut assets = Assets::default();
    let fbx = assets
        .load_mesh(&folder.path().join("triangle.FBX"))
        .unwrap();
    assert_eq!(assets.mesh(fbx).indices.len(), 3);
    assert!(
        assets
            .mesh(fbx)
            .vertices
            .iter()
            .all(|vertex| vertex.position[0] >= 2.)
    );
    assert_eq!(
        assets
            .load_mesh(&folder.path().join("triangle.FBX"))
            .unwrap(),
        fbx
    );
    assert_eq!(
        ModelFormat::of_path(Path::new("triangle.FBX")),
        Some(ModelFormat::Fbx)
    );

    let mut scene = Document::new("Mixed".into());
    scene
        .nodes
        .push(Node::new(1, "FBX".into(), Some("triangle.FBX".into())));
    scene
        .nodes
        .push(Node::new(2, "GLB".into(), Some("crate.glb".into())));
    let (source, _) = astrae_assets::authoring::native::save(&scene, false).unwrap();
    let path = folder.path().join("mixed.scene");
    std::fs::write(&path, source).unwrap();
    let scene = Document::open(&path, folder.path())
        .unwrap()
        .load(folder.path(), &mut assets)
        .unwrap();
    assert_eq!(scene.objects.len(), 2);
    assert_eq!(scene.objects[0].mesh, fbx);
    assert!(assets.mesh(scene.objects[1].mesh).indices.len() > 3);
}

#[test]
fn static_glb_uses_the_default_scene_and_its_node_transforms() {
    let bytes = include_bytes!("../../../assets/crate.glb");
    let mut glb = gltf::binary::Glb::from_slice(bytes).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&glb.json).unwrap();
    json["nodes"] = serde_json::json!([
        {"translation": [5, 0, 0], "children": [1]},
        {"mesh": 0, "translation": [5, 0, 0]},
        {"mesh": 0, "translation": [-10, 0, 0]}
    ]);
    json["scenes"] = serde_json::json!([{"nodes": [0]}, {"nodes": [2]}]);
    json["scene"] = 0.into();
    glb.json = serde_json::to_vec(&json).unwrap().into();

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("multi-scene.glb");
    std::fs::write(&path, glb.to_vec().unwrap()).unwrap();
    let mut assets = Assets::default();
    let mesh = assets.load_mesh(&path).unwrap();
    assert!(
        assets
            .mesh(mesh)
            .vertices
            .iter()
            .all(|v| v.position[0] > 9.)
    );

    json["nodes"][1]["children"] = serde_json::json!([0]);
    glb.json = serde_json::to_vec(&json).unwrap().into();
    let path = folder.path().join("cyclic.glb");
    std::fs::write(&path, glb.to_vec().unwrap()).unwrap();
    assert!(assets.load_mesh(&path).is_err());
}

#[test]
fn deleting_and_restoring_an_external_texture_only_invalidates_its_model() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let plain = root.join("plain.glb");
    let textured = root.join("textured.glb");
    let texture = root.join("color.png");
    let bytes = include_bytes!("../../../assets/crate.glb");
    fs::write(&plain, bytes).unwrap();
    let mut glb = gltf::binary::Glb::from_slice(bytes).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&glb.json).unwrap();
    json["images"] = serde_json::json!([{"uri": "./color.png"}]);
    json["textures"] = serde_json::json!([{"source": 0}]);
    json["materials"] = serde_json::json!([{
        "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}
    }]);
    json["meshes"][0]["primitives"][0]["material"] = 0.into();
    glb.json = serde_json::to_vec(&json).unwrap().into();
    fs::write(&textured, glb.to_vec().unwrap()).unwrap();
    let write_texture = || {
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
            .save(&texture)
            .unwrap()
    };
    write_texture();

    let mut assets = Assets::default();
    let plain_mesh = assets.load_scene_mesh(&plain).unwrap();
    let initial = assets.load_scene_mesh(&textured).unwrap();
    let has_texture = |assets: &Assets, mesh| {
        assets.scene_model(mesh).is_some_and(|id| {
            assets
                .model(id)
                .nodes
                .iter()
                .flat_map(|node| &node.primitives)
                .any(|primitive| {
                    assets
                        .pbr_material(primitive.material)
                        .base_color_texture
                        .is_some()
                })
        })
    };
    assert!(has_texture(&assets, initial));

    fs::remove_file(&texture).unwrap();
    let changed = BTreeSet::from([texture.clone()]);
    let affected = assets.invalidate_files(&changed);
    assert_eq!(affected.len(), 1);
    assert!(affected.contains(&textured));
    let missing = assets.load_scene_mesh(&textured).unwrap();
    assert_ne!(missing, initial);
    assert!(!has_texture(&assets, missing));
    assert_eq!(assets.load_scene_mesh(&plain).unwrap(), plain_mesh);

    write_texture();
    assert!(assets.invalidate_files(&changed).contains(&textured));
    let restored = assets.load_scene_mesh(&textured).unwrap();
    assert!(has_texture(&assets, restored));
    assert_eq!(assets.load_scene_mesh(&plain).unwrap(), plain_mesh);
}
