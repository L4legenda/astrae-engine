//! Test the same saved scene in authoring, packed form and the game loader.
use super::*;
use astrae_assets::{
    authoring::{CameraLens, Document, Node, native},
    lighting::{LightKind, SceneLight, imported_exposure, imported_intensity},
};

#[path = "assets/animated.rs"]
mod animated;

#[test]
fn animation_morphs_match_the_editor_pose_and_return_to_rest() {
    use astrae_assets::model::ModelPose;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("actor.glb");
    std::fs::write(&file, animated::animated_glb()).unwrap();
    let mut assets = Assets::default();
    let mut prop = prop::ModelProp::spawn(&mut assets, &file, Mat4::IDENTITY, None).unwrap();
    assert!(prop.set_animation(&assets, "morph", false));
    let mut pose = ModelPose::new(&assets, prop.model);
    let source = assets.model(prop.model).nodes[0].primitives[0].mesh;
    let mesh = prop.parts()[0].mesh;
    let initial = assets.model_mesh(mesh).vertices.as_ptr();
    for step in 1..=4 {
        prop.advance(0.25, &mut assets);
        pose.sample(&mut assets, 1, step as f32 / 4.);
        let runtime = assets.model_mesh(mesh);
        let editor = assets.model_mesh(pose.mesh(0, source));
        assert_eq!(runtime.vertices.as_ptr(), initial);
        assert_eq!(runtime.vertices[0].position, editor.vertices[0].position);
        assert_eq!(runtime.radius, editor.radius);
    }
    let version = assets.model_mesh_version(mesh);
    prop.advance(0., &mut assets);
    assert_eq!(assets.model_mesh_version(mesh), version);
    assert!(prop.set_animation(&assets, "test", false));
    prop.advance(0., &mut assets);
    assert_eq!(assets.model_mesh(mesh).vertices[0].position[1], 0.);
    assert_eq!(assets.model_mesh(source).vertices[0].position[1], 0.);
}

#[test]
fn editor_components_and_parent_visibility_reach_both_level_formats() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("assets");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("level.scene");
    let packed = root.join("level.sceneb");
    std::fs::write(
        root.join("crate.glb"),
        include_bytes!("../assets/crate.glb"),
    )
    .unwrap();
    let mut d = Document::new("Переключатель".into());
    let mut group = Node::new(1, "Group".into(), None);
    group.transform.translation = [1., 0., 0.];
    let mut mesh = Node::new(2, "Model".into(), Some("crate.glb".into()));
    mesh.parent = Some(1);
    let mut lamp = Node::new(3, "Lamp".into(), None);
    lamp.parent = Some(1);
    let mut light = SceneLight::new(LightKind::Rect);
    light.intensity = 7.5;
    lamp.light = Some(light);
    let mut camera = Node::new(4, "Wide".into(), None);
    camera.transform.translation = [0., 2., 0.];
    camera.parent = Some(1);
    camera.camera = Some(CameraLens {
        fov_degrees: 75.,
        near: 0.1,
        far: 100.,
    });
    d.nodes = vec![group, mesh, lamp, camera];
    d.environment.exposure = -1.5;
    d.environment.ambient = 0.5;
    let mut assets = Assets::default();
    for visible in [true, false] {
        d.nodes[0].visible = visible;
        std::fs::write(&path, native::save(&d, true).unwrap().0).unwrap();
        std::fs::write(&packed, native::cook(&path, &root).unwrap()).unwrap();
        for file in [&path, &packed] {
            let level = load_with_pivots(file, &root, &mut assets, &["Group"]).unwrap();
            assert_eq!(!level.objects.is_empty(), visible);
            assert_eq!(level.pivot_parts["Group"].len(), level.objects.len());
            assert_eq!(!level.lights.is_empty(), visible);
            assert_eq!(level.cameras.contains_key("Wide"), visible);
            assert!((imported_exposure(level.environment.exposure_ev100) + 1.5).abs() < 0.0001);
            if visible {
                assert_eq!(level.lights[0].intensity, 7.5);
                assert_eq!(level.cameras["Wide"].lens_degrees, 75.);
                assert_eq!(level.cameras["Wide"].position, Vec3::new(1., 2., 0.));
            }
        }
    }
}

#[test]
fn bevy_photometric_units_match_the_level_renderer() {
    assert!((imported_intensity(17_684.) - 17.684).abs() < 0.001);
    // The editor and the level renderer use EV100 6 as their neutral point.
    assert_eq!(imported_exposure(6.0), 0.0);
    let exposure = imported_exposure(5.65).exp2();
    assert!((exposure - 0.35_f32.exp2()).abs() < 0.0001);
    assert!((imported_exposure(6.65).exp2() - exposure * 0.5).abs() < 0.0001);
}

#[test]
fn material_overrides_and_fog_reach_the_game_in_pass_order() {
    use astrae_assets::materials::{
        Material3d, MaterialFile, MaterialSlots, MaterialStack, ProjectMaterial, Transparency,
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("orb.glb"), include_bytes!("../assets/orb.glb")).unwrap();
    let mut document = Document::new("Материалы".into());
    document.environment.fog.enabled = true;
    document.environment.fog.density = 0.8;
    let mut node = Node::new(1, "Орбита".into(), Some("orb.glb".into()));
    let base = Material3d {
        name: "Каркас".into(),
        metallic: 0.91,
        roughness: 0.17,
        ..Default::default()
    };
    let detail = Material3d {
        name: "Линии".into(),
        transparency: Transparency::Scissor,
        cast_shadows: false,
        ..Default::default()
    };
    let overlay = Material3d {
        name: "Напыление".into(),
        transparency: Transparency::Alpha,
        opacity: 0.15,
        ..Default::default()
    };
    let file = MaterialFile::new(std::path::Path::new("finish.material3d")).unwrap();
    std::fs::write(
        root.join(&file.path),
        ProjectMaterial::encode(MaterialStack {
            base: overlay.clone(),
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    node.material = Some(Box::new(MaterialSlots {
        all: Some(MaterialStack {
            file: None,
            base: base.clone(),
            passes: vec![detail.clone()],
        }),
        overlay: Some(MaterialStack::follow(file)),
        ..Default::default()
    }));
    document.nodes.push(node);
    let scene = root.join("test.scene");
    let packed = root.join("test.sceneb");
    std::fs::write(&scene, native::save(&document, true).unwrap().0).unwrap();
    std::fs::write(&packed, native::cook(&scene, root).unwrap()).unwrap();
    for file in [scene, packed] {
        let mut assets = Assets::default();
        let level = load(&file, root, &mut assets).unwrap();
        assert_eq!(level.environment.fog, document.environment.fog);
        assert!(!level.objects.is_empty());
        assert!(level.objects.len().is_multiple_of(3));
        for passes in level.objects.chunks_exact(3) {
            for (draw, material) in passes.iter().zip([&base, &detail, &overlay]) {
                assert_eq!(draw.mesh, passes[0].mesh);
                assert_eq!(
                    &assets.surface_data(draw.material).unwrap().params,
                    material
                );
            }
        }
    }
}
