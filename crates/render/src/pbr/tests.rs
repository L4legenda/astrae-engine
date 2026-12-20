use super::*;

#[test]
#[ignore = "requires a headless GPU adapter"]
fn texture_sync_preserves_untouched_rows_and_recovers_skipped_frames_and_new_stores() {
    let instance = crate::platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false)).unwrap();
    // An unaligned pitch and a nonzero origin exercise both row offsets.
    let capture = crate::Capture::new(&gpu, 3, 4);
    let mut renderer = PbrRenderer::new(&gpu, crate::Capture::FORMAT, 3, 4);
    let image = |rgba| astrae_assets::model::Texture {
        label: "Changing rows".into(),
        width: 3,
        height: 4,
        srgb: true,
        rgba,
    };
    let mut assets = Assets::default();
    let id = assets.add_texture(image((0..48).collect()));
    let mut check = |assets: &Assets| {
        renderer.sync_assets(&gpu, assets);
        let mut encoder = gpu.encoder();
        capture.copy_from(&mut encoder, renderer.textures[&id].view.texture(), 0);
        gpu.queue.submit([encoder.finish()]);
        assert_eq!(capture.rgba(&gpu).unwrap(), assets.texture(id).rgba);
    };
    check(&assets);
    assets.edit_texture_rows(id, 1..3).unwrap().fill(132);
    check(&assets);
    assets.edit_texture_rows(id, 0..1).unwrap().fill(77);
    assets.edit_texture_rows(id, 3..4).unwrap().fill(99);
    check(&assets);

    // The same index and revision in another room must not reuse stale pixels.
    let mut other = Assets::default();
    assert_eq!(other.add_texture(image(vec![254; 48])), id);
    for _ in 0..3 {
        other.edit_texture_rows(id, 2..3).unwrap().fill(19);
    }
    assert_eq!(assets.pbr_revision(), other.pbr_revision());
    check(&other);
}

#[test]
fn instance_runs_preserve_culling_material_boundaries_and_blend_order() {
    let source = [(0, 0), (0, 1), (0, 3), (1, 4), (1, 5), (0, 6)];
    let mut draws = source.into_iter().peekable();
    let runs: Vec<_> = std::iter::from_fn(|| next_instance_run(&mut draws, true)).collect();
    assert_eq!(runs, [(0, 0..2), (0, 3..4), (1, 4..6), (0, 6..7)]);
    let mut draws = source.into_iter().peekable();
    let runs: Vec<_> = std::iter::from_fn(|| next_instance_run(&mut draws, false)).collect();
    assert_eq!(runs, source.map(|(key, index)| (key, index..index + 1)));
}

#[test]
fn a_shadow_face_is_reused_only_while_its_projection_and_casters_are_unchanged() {
    let mut layer = ShadowLayer::default();
    let mut caster = ShadowCaster {
        mesh: ModelMeshId(2),
        version: 1,
        transform: Mat4::IDENTITY,
        instance: 3,
    };
    let projection = point_face_matrix(Vec3::ZERO, 8.0, 1);
    let moved = point_face_matrix(Vec3::X, 8.0, 1);
    assert!(layer.update(projection, false, &mut vec![caster]));
    assert!(!layer.update(projection, false, &mut vec![caster]));
    assert!(layer.update(moved, false, &mut vec![caster]));
    caster.transform = Mat4::from_translation(Vec3::X);
    assert!(layer.update(moved, false, &mut vec![caster]));
    caster.version += 1;
    assert!(layer.update(moved, false, &mut vec![caster]));
    assert!(layer.update(moved, true, &mut vec![caster]));
    assert!(layer.update(moved, true, &mut vec![caster]));
    assert!(layer.update(moved, false, &mut vec![caster]));
    assert!(layer.update(moved, false, &mut vec![]));
    assert!(!layer.update(moved, false, &mut vec![]));
}

#[test]
fn static_shadow_maps_follow_geometry_and_light_changes() {
    let point = Light::point(Vec3::ZERO, Vec3::ONE, 1., 10.).with_shadows();
    let mut next = ShadowKey {
        revision: 1,
        point: vec![(0, point)],
        directional: None,
    };
    let cached = ShadowKey {
        revision: next.revision,
        point: next.point.clone(),
        directional: None,
    };
    assert!(shadow_maps_dirty(None, Some(&next)));
    assert!(!shadow_maps_dirty(Some(&cached), Some(&next)));
    assert!(shadow_maps_dirty(Some(&cached), None));
    next.revision += 1;
    assert!(shadow_maps_dirty(Some(&cached), Some(&next)));
    next.revision = cached.revision;
    next.point[0].1.position = Vec3::X;
    assert!(shadow_maps_dirty(Some(&cached), Some(&next)));
    next.point = cached.point.clone();
    next.directional = Some((
        1,
        Light::directional(Vec3::NEG_Y, Vec3::ONE, 1.).with_shadows(),
    ));
    assert!(shadow_maps_dirty(Some(&cached), Some(&next)));
}

#[test]
fn a_point_shadow_face_can_include_casters_outside_the_camera() {
    let caster = Vec3::new(3., 0., 0.);
    let camera = Frustum::new(Mat4::IDENTITY);
    let face = Frustum::new(point_face_matrix(Vec3::ZERO, 10., 0));
    assert!(!camera.contains_sphere(caster, 0.25));
    assert!(face.contains_sphere(caster, 0.25));
    assert!(!face.contains_sphere(-caster, 0.25));
}
