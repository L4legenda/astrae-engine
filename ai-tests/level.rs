//! Test the same saved scene in authoring, packed form and the game loader.
use super::*;
use astrae_assets::{
    authoring::{CameraLens, Document, Node, native},
    lighting::{LightKind, SceneLight, imported_exposure, imported_intensity},
};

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
