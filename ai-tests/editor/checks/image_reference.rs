use super::*;
use astrae_assets::{
    Assets,
    authoring::{Document, Node, native},
    model::AlphaMode,
};

#[test]
fn plane_survives_a_move_and_scene_save_but_is_absent_from_runtime_and_packed_scenes() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let source = Path::new("narrow.png");
    let input = root.join(source);
    image::RgbaImage::from_pixel(12, 48, image::Rgba([33, 55, 200, 128]))
        .save(&input)
        .unwrap();
    let (path, name) = prepare(root, source).unwrap();
    assert_eq!(name, "Референс · narrow");
    assert_eq!(prepare(root, source).unwrap().0, path);
    fs::remove_file(input).unwrap();
    let mut scene = Document::new("Test".into());
    scene.nodes.push(Node::new(1, name, Some(path.clone())));
    let mut child = Node::new(2, "Child".into(), None);
    child.parent = Some(1);
    scene.nodes.push(child);
    let file = root.join("test.scene");
    fs::write(&file, native::save(&scene, true).unwrap().0).unwrap();
    let doc = Document::open(&file, root).unwrap();
    let reference = doc
        .nodes
        .iter()
        .find(|node| node.mesh.as_ref() == Some(&path))
        .unwrap();
    let mut assets = Assets::default();
    let id = reference.load_mesh(root, &mut assets).unwrap().unwrap();
    let mesh = assets.mesh(id);
    assert_eq!(mesh.indices.len(), 6);
    let top = mesh.vertices.iter().find(|v| v.position[1] > 1.9).unwrap();
    assert_eq!(top.position[0].abs(), 0.25);
    let model = assets.model(assets.scene_model(id).unwrap());
    let material = assets.pbr_material(
        model
            .nodes
            .iter()
            .find_map(|n| n.primitives.first())
            .unwrap()
            .material,
    );
    assert!(material.double_sided && material.unlit);
    assert!(material.base_color_texture.is_some());
    assert_eq!(material.alpha_mode, AlphaMode::Blend);
    fs::remove_file(root.join(path)).unwrap();
    assert!(
        doc.load(root, &mut Assets::default())
            .unwrap()
            .objects
            .is_empty()
    );
    let runtime = native::resolve_runtime_scene(native::read_source(&file).unwrap(), root).unwrap();
    assert!(runtime.resources.is_empty());
    assert!(runtime.entities.iter().all(|e| e.model.is_none()));
    assert_eq!(runtime.entities.len(), 2);
    let packed = root.join("test.sceneb");
    fs::write(&packed, native::cook(&file, root).unwrap()).unwrap();
    assert!(native::external_references(&packed).unwrap().is_empty());
    assert!(
        Document::open(&packed, root)
            .unwrap()
            .nodes
            .iter()
            .all(|node| node.mesh.is_none())
    );
}
