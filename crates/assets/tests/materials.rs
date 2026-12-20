use astrae_assets::{
    Assets,
    authoring::{Document, Node, native},
    materials::{Map, Material3d, MaterialSlots, MaterialStack, TextureSource},
    registry::Scanner,
};
use std::{fs, path::Path};

fn scene(root: &Path) -> Document {
    fs::write(
        root.join("crate.glb"),
        include_bytes!("../../../assets/crate.glb"),
    )
    .unwrap();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([70, 120, 170, 255]))
        .save(root.join("blue.png"))
        .unwrap();
    Scanner::new(root).unwrap().run(None).unwrap();
    let mut scene = Document::new("Материалы".into());
    scene.environment.fog.enabled = true;
    scene.environment.fog.start = 3.;
    scene.environment.fog.density = 0.1;
    let mut node = Node::new(1, "Медь".into(), Some("crate.glb".into()));
    let mut slots = MaterialSlots::default();
    let mut mat = Material3d {
        metallic: 1.,
        roughness: 0.21,
        clearcoat_enabled: true,
        stencil: astrae_assets::materials::StencilMode::Outline,
        stencil_reference: 14,
        fog: false,
        shader: astrae_assets::materials::MaterialShader {
            enabled: true,
            code: "m.color *= tint;".into(),
            tint: [1., 0.85, 0.7],
            ..Default::default()
        },
        ..Default::default()
    };
    mat.maps.insert(
        Map::Albedo,
        TextureSource::File {
            path: "blue.png".into(),
            uid: None,
        },
    );
    slots.surfaces.insert(
        0,
        MaterialStack {
            file: None,
            base: mat,
            passes: vec![Material3d::default()],
        },
    );
    node.material = Some(Box::new(slots));
    scene.nodes.push(node);
    scene
        .nodes
        .push(Node::new(2, "Исходный".into(), Some("crate.glb".into())));
    scene.bind_assets_for_save(root).unwrap();
    scene
}

#[test]
fn surface_overrides_roundtrip_native_packed_and_legacy() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let before = scene(root);
    let bytes = serde_json::to_vec(&before).unwrap();
    assert_eq!(serde_json::from_slice::<Document>(&bytes).unwrap(), before);
    let path = root.join("test.scene");
    fs::write(&path, native::save(&before, false).unwrap().0).unwrap();
    let packed = root.join("test.sceneb");
    fs::write(&packed, native::cook(&path, root).unwrap()).unwrap();
    for file in [&path, &packed] {
        let refs = native::external_references(file).unwrap();
        assert!(refs.iter().any(|(p, uid)| p == "blue.png" && uid.is_some()));
        let after = Document::open(file, root).unwrap();
        assert_eq!(after.nodes[0].material, before.nodes[0].material);
        assert_eq!(after.environment.fog, before.environment.fog);
        assert!(after.nodes[1].material.is_none());
        let mut assets = Assets::default();
        let loaded = after.load(root, &mut assets).unwrap();
        assert_eq!(loaded.objects[0].mesh, loaded.objects[1].mesh);
        let surface = assets
            .prepared_materials(loaded.objects[0].material)
            .unwrap()
            .surface(0);
        assert_eq!(surface.len(), 2);
        assert_eq!(assets.pbr_material(surface[0]).metallic, 1.);
        assert!(
            assets
                .prepared_materials(loaded.objects[1].material)
                .is_none()
        );
    }
}

#[test]
fn repeated_edits_reuse_private_handles_and_append_remaps_every_texture() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut doc = scene(root);
    let mut assets = Assets::default();
    let obj = doc.load(root, &mut assets).unwrap().objects.remove(0);
    let source = assets
        .surface_sources(assets.surface_model(obj.mesh).unwrap())
        .next()
        .unwrap();
    let original = assets.pbr_material(source).clone();
    let id = assets.prepared_materials(obj.material).unwrap().surface(0)[0];
    let count = assets.pbr_material_ids().len();
    let version = assets.surface_data(id).unwrap().version;
    for i in 0..100 {
        let node = &mut doc.nodes[0];
        node.material
            .as_mut()
            .unwrap()
            .surfaces
            .get_mut(&0)
            .unwrap()
            .base
            .metallic = i as f32 * 0.01;
        assert_eq!(
            assets
                .node_material(root, node, obj.mesh, Some(obj.material))
                .unwrap(),
            obj.material
        );
        assert_eq!(
            assets.prepared_materials(obj.material).unwrap().surface(0)[0],
            id
        );
    }
    assert!(assets.surface_data(id).unwrap().version > version);
    assert_eq!(assets.pbr_material_ids().len(), count);
    assert_eq!(assets.pbr_material(source), &original);
    let mut target = Assets::default();
    doc.load(root, &mut target).unwrap();
    let offsets = target.append(assets);
    let appended = astrae_assets::model::PbrMaterialId(id.0 + offsets.pbr_material);
    let tex = target.surface_data(appended).unwrap().textures[&Map::Albedo];
    assert!(tex.0 >= offsets.texture);
    assert_eq!(target.pbr_material(appended).base_color_texture, Some(tex));
}

#[test]
fn invalid_material_data_cannot_escape_project_or_poison_gpu() {
    let mut mat = Material3d::default();
    mat.maps.insert(
        Map::Normal,
        TextureSource::File {
            path: "../secret.png".into(),
            uid: None,
        },
    );
    assert!(mat.validate().is_err());
    mat.maps.clear();
    mat.roughness = f32::NAN;
    assert!(mat.validate().is_err());
    mat.roughness = 0.6;
    mat.max_layers = u32::MAX;
    assert!(mat.validate().is_err());
}

#[test]
fn missing_map_does_not_partially_update_an_existing_material_stack() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut document = scene(root);
    let mut assets = Assets::default();
    let object = document.load(root, &mut assets).unwrap().objects.remove(0);
    let passes = assets
        .prepared_materials(object.material)
        .unwrap()
        .surface(0)
        .to_vec();
    let original = assets.surface_data(passes[0]).unwrap().clone();
    let node = &mut document.nodes[0];
    let stack = node
        .material
        .as_mut()
        .unwrap()
        .surfaces
        .get_mut(&0)
        .unwrap();
    stack.base.metallic = 0.04;
    stack.passes[0].maps.insert(
        Map::Normal,
        TextureSource::File {
            path: "gone.png".into(),
            uid: None,
        },
    );
    assert!(
        assets
            .node_material(root, node, object.mesh, Some(object.material))
            .is_err()
    );
    assert_eq!(assets.surface_data(passes[0]), Some(&original));
    assert_eq!(
        assets
            .prepared_materials(object.material)
            .unwrap()
            .surface(0),
        passes
    );
    fs::copy(root.join("blue.png"), root.join("gone.png")).unwrap();
    assets
        .node_material(root, node, object.mesh, Some(object.material))
        .unwrap();
    assert_eq!(
        assets.surface_data(passes[0]).unwrap().params.metallic,
        0.04
    );
}

#[test]
fn instance_material_can_be_overridden_removed_and_reset_without_editing_source() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let child = scene(root);
    let original = native::save(&child, false).unwrap().0;
    fs::write(root.join("part.scene"), &original).unwrap();
    Scanner::new(root).unwrap().run(None).unwrap();
    let (mut parent, _) = native::instantiate(
        &Document::new("Выставка".into()),
        root,
        Path::new("part.scene"),
        glam::Vec3::ZERO,
    )
    .unwrap();
    let copper = |doc: &Document| doc.nodes.iter().position(|n| n.name == "Медь").unwrap();
    let save = |doc: &Document| {
        let path = root.join("showcase.scene");
        fs::write(&path, native::save(doc, false).unwrap().0).unwrap();
        Document::open(&path, root).unwrap()
    };
    let node = copper(&parent);
    let inherited = parent.nodes[node].material.clone().unwrap();
    assert_eq!(inherited.surfaces[&0].base.roughness, 0.21);
    let mut edited = inherited.clone();
    edited.surfaces.get_mut(&0).unwrap().base.roughness = 0.91;
    parent.nodes[node].material = Some(edited.clone());
    let mut reopened = save(&parent);
    let node = copper(&reopened);
    assert_eq!(reopened.nodes[node].material, Some(edited));
    reopened.nodes[node].material = None;
    let bare = save(&reopened);
    let node = &bare.nodes[copper(&bare)];
    assert!(node.material.is_none());
    let reset = save(&native::reset_override(&bare, root, node.id).unwrap());
    assert_eq!(reset.nodes[copper(&reset)].material, Some(inherited));
    assert_eq!(fs::read(root.join("part.scene")).unwrap(), original);
}

#[test]
fn sample_reads_assigned_texture_even_if_all_primitives_have_other_overrides() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let doc = scene(root);
    let copper = &doc.nodes[0].material.as_ref().unwrap().surfaces[&0].base;
    let assets = Assets::default();
    let mut preview = astrae_assets::materials::SurfaceSample::default();
    let id = preview.sync(&assets, root, copper, None, &[]);
    let image = preview.assets.pbr_material(id).base_color_texture.unwrap();
    assert_eq!(preview.assets.texture(image).rgba[..4], [70, 120, 170, 255]);
    let store = preview.assets.pbr_id();
    let mut next = copper.clone();
    next.roughness = 0.45;
    assert_eq!(preview.sync(&assets, root, &next, None, &[]), id);
    assert_eq!(preview.assets.pbr_id(), store);
    assert_eq!(preview.assets.pbr_material(id).roughness, 0.45);
}

#[test]
fn two_scenes_follow_the_same_file_but_local_edits_take_priority() {
    use astrae_assets::materials::{MaterialFile, ProjectMaterial};
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut left = scene(root);
    let mut source = left.nodes[0].material.as_ref().unwrap().surfaces[&0].clone();
    let file = MaterialFile::new(Path::new("copper.material3d")).unwrap();
    let target = root.join(&file.path);
    fs::write(&target, ProjectMaterial::encode(source.clone()).unwrap()).unwrap();
    Scanner::new(root).unwrap().run(None).unwrap();
    left.nodes[0].material = Some(Box::new(MaterialSlots {
        all: Some(MaterialStack::follow(file.clone())),
        ..Default::default()
    }));
    left.bind_assets_for_save(root).unwrap();
    let mut right = left.clone();
    right.name = "Правая сцена".into();
    let mut assets = Assets::default();
    let roughness = |doc: &Document, assets: &mut Assets| {
        let loaded = doc.load(root, assets).unwrap();
        let prepared = assets
            .prepared_materials(loaded.objects[0].material)
            .unwrap();
        assert_eq!(prepared.surface(0).len(), 2);
        assert!(prepared.linked_maps().any(|(path, _)| path == "blue.png"));
        let id = prepared.surface(0)[0];
        assets.pbr_material(id).roughness
    };
    for (doc, path) in [(&left, "left.scene"), (&right, "right.scene")] {
        let path = root.join(path);
        fs::write(&path, native::save(doc, true).unwrap().0).unwrap();
        let refs = native::external_references(&path).unwrap();
        assert!(
            refs.iter()
                .any(|(name, uid)| name == "copper.material3d" && uid.is_some())
        );
        let loaded = Document::open(&path, root).unwrap();
        assert_eq!(roughness(&loaded, &mut assets), 0.21);
    }
    let mut draft = source.clone();
    let revision = ProjectMaterial::read(root, &file).unwrap().revision;
    draft.file = Some(MaterialFile {
        edited_from: Some(revision),
        ..file.clone()
    });
    draft.base.roughness = 0.17;
    left.nodes[0].material.as_mut().unwrap().all = Some(draft);
    source.base.roughness = 0.84;
    fs::write(&target, ProjectMaterial::encode(source.clone()).unwrap()).unwrap();
    assets.invalidate_files(&[target.canonicalize().unwrap()].into_iter().collect());
    let moved = root.join("draft.scene");
    fs::write(&moved, native::save(&left, false).unwrap().0).unwrap();
    let refs = native::external_references(&moved).unwrap();
    for name in ["blue.png", "copper.material3d"] {
        assert!(refs.iter().any(|(p, _)| p == name));
    }
    let left = Document::open(&moved, root).unwrap();
    let local = left.load(root, &mut assets).unwrap();
    let prepared = assets
        .prepared_materials(local.objects[0].material)
        .unwrap();
    assert_eq!(assets.pbr_material(prepared.surface(0)[0]).roughness, 0.17);
    assert_eq!(roughness(&right, &mut assets), 0.84);
    let mut scanner = Scanner::new(root).unwrap();
    scanner.run(None).unwrap();
    fs::rename(&target, root.join("finish.material3d")).unwrap();
    fs::rename(root.join("blue.png"), root.join("moved.png")).unwrap();
    scanner.run(None).unwrap();
    let reopened = Document::open(&root.join("right.scene"), root).unwrap();
    let stack = reopened.nodes[0]
        .material
        .as_ref()
        .unwrap()
        .all
        .as_ref()
        .unwrap();
    assert_eq!(stack.file.as_ref().unwrap().path, "finish.material3d");
    let mut fresh = Assets::default();
    let draw = reopened.load(root, &mut fresh).unwrap();
    let current = fresh.prepared_materials(draw.objects[0].material).unwrap();
    assert!(
        current
            .linked_maps()
            .any(|(path, uid)| path == "moved.png" && uid.is_some())
    );
    assert_eq!(fresh.pbr_material(current.surface(0)[0]).roughness, 0.84);
    assert!(MaterialFile::new(Path::new("../outside.material3d")).is_err());
    assert!(
        ProjectMaterial::decode(
            br#"{"version":1,"material":{"file":{"path":"copper.material3d"}}}"#
        )
        .is_err()
    );
}
