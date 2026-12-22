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
        material: None,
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

fn textured_quad(assets: &mut Assets) -> ModelMeshId {
    use astrae_assets::model::{ModelMesh, ModelVertex};
    assets.add_model_mesh(ModelMesh {
        vertices: [
            [-0.75, -0.75, 0.5],
            [0.75, -0.75, 0.5],
            [0.75, 0.75, 0.5],
            [-0.75, 0.75, 0.5],
        ]
        .map(|position| ModelVertex {
            position,
            normal: [0., 0., 1.],
            uv: [position[0] + 0.5, position[1] + 0.5],
            color: [1.; 4],
            ..Default::default()
        })
        .into(),
        indices: vec![0, 1, 2, 0, 2, 3],
        radius: 2.,
        morph_targets: vec![],
        default_weights: vec![],
    })
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn cloth_weave_resolves_up_close_and_fades_below_a_pixel() -> Result<()> {
    use crate::Capture;
    use astrae_assets::model::PbrMaterial;
    let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
    let capture = Capture::new(&gpu, 64, 64);
    let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, 64, 64);
    let mut assets = Assets::default();
    let mesh = textured_quad(&mut assets);
    let mut contrast = |cloth_threads| -> Result<u8> {
        let material = assets.add_pbr_material(PbrMaterial {
            cloth_threads,
            roughness: 1.0,
            base_color: [0.3, 0.3, 0.3, 1.0],
            ..Default::default()
        });
        let frame = PbrFrame {
            view_projection: Mat4::IDENTITY,
            camera_position: Vec3::Z * 10.0,
            ambient: [1.0; 3],
            clear: wgpu::Color::BLACK,
            lights: &[],
            objects: &[PbrObject::new(mesh, material, Mat4::IDENTITY)],
            viewport: [64.0; 2],
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            time: 0.0,
            post: PostProcess {
                tonemap: Tonemap::Linear,
                ..Default::default()
            },
            environment: [0.0; 2],
        };
        let mut encoder = gpu.encoder();
        renderer.render_into(&gpu, &assets, &mut encoder, &capture.view, &frame)?;
        capture.copy(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        let pixels = capture.rgba(&gpu)?;
        let row = (12..52).map(|x| pixels[4 * (32 * 64 + x)]);
        let min = row.clone().min().unwrap();
        assert!(min > 0);
        Ok(row.max().unwrap() - min)
    };
    assert!(contrast(0.0)? <= 1);
    assert!(contrast(5.0)? > 8);
    assert!(contrast(57.0)? <= 1);
    Ok(())
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn surface_material_gpu_edits_update_pixels_without_replacing_handles() {
    use astrae_assets::materials::*;
    let instance = crate::platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false)).unwrap();
    let capture = crate::Capture::new(&gpu, 32, 32);
    let mut renderer = PbrRenderer::new(&gpu, crate::Capture::FORMAT, 32, 32);
    let mut assets = Assets::default();
    let mesh = textured_quad(&mut assets);
    assets.set_secondary_uvs(mesh, vec![[0.9, 0.6]; 4]);
    let directory = std::env::temp_dir().join(format!(
        "astrae-material-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&directory).unwrap();
    image::RgbaImage::from_fn(8, 4, |x, _| {
        image::Rgba(if x >= 6 {
            [12, 0, 255, 255]
        } else {
            [255, 0, 0, 255]
        })
    })
    .save(directory.join("detail.png"))
    .unwrap();
    let mut prepared = PreparedMaterials::default();
    let mut previous = None;
    let mut render = |base: Material3d| {
        let fog = astrae_assets::lighting::DistanceFog {
            enabled: base.name == "Fog",
            color: [0., 1., 0.],
            density: 50.,
            ..Default::default()
        };
        let check_shadow = base.transparency == Transparency::Scissor || base.point_size.is_some();
        let casts = base.cast_shadows;
        let lights = [Light::directional(-Vec3::Z, Vec3::ONE, 1.).with_shadows()];
        let slots = MaterialSlots {
            all: Some(MaterialStack {
                file: None,
                base,
                passes: vec![],
            }),
            ..Default::default()
        };
        assets
            .prepare_surfaces(&directory, &slots, None, &mut prepared)
            .unwrap();
        let id = prepared.surface(0)[0];
        assert_eq!(*previous.get_or_insert(id), id);
        let objects = [PbrObject::new(mesh, id, Mat4::IDENTITY)];
        let frame = PbrFrame {
            view_projection: Mat4::IDENTITY,
            camera_position: Vec3::Z * 2.,
            ambient: [1.; 3],
            clear: wgpu::Color::BLACK,
            lights: if check_shadow { &lights } else { &[] },
            objects: &objects,
            viewport: [32., 32.],
            clip_plane: [0., 0., 0., 1.],
            time: 0.,
            post: PostProcess {
                tonemap: Tonemap::Linear,
                fog,
                ..Default::default()
            },
            environment: [0.; 2],
        };
        let mut encoder = gpu.encoder();
        renderer
            .render_into(&gpu, &assets, &mut encoder, &capture.view, &frame)
            .unwrap();
        if check_shadow {
            assert_eq!(
                renderer.shadow_faces[DIRECTIONAL_SHADOW_LAYER]
                    .casters
                    .len(),
                usize::from(casts)
            );
        }
        capture.copy(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        let bytes = capture.rgba(&gpu).unwrap();
        let at = 4 * (16 * 32 + 16);
        <[u8; 4]>::try_from(&bytes[at..at + 4]).unwrap()
    };
    let mut mat = Material3d {
        albedo: [1., 0., 0.],
        shading: Shading::Unshaded,
        cull: Cull::Disabled,
        ..Default::default()
    };
    let red = render(mat.clone());
    assert!(red[0] > 240 && red[1] < 4, "{red:?}");
    let mut fogged = mat.clone();
    fogged.name = "Fog".into();
    assert!(render(fogged.clone())[1] > 240);
    fogged.fog = false;
    assert_eq!(render(fogged), red);
    let mut points = mat.clone();
    points.point_size = Some(2.);
    assert!(render(points.clone())[0] < 4);
    points.point_size = Some(32.);
    assert_eq!(render(points), red);
    let mut program = mat.clone();
    program.shader.enabled = true;
    program.shader.code = "m.color = tint * k.x;".into();
    program.shader.tint = [0., 0., 1.];
    let custom = render(program.clone());
    assert!(custom[2] > 245 && custom[0] < 5, "shader {custom:?}");
    program.shader.parameters[0] = 0.15;
    let scaled = render(program.clone());
    assert!((95..=119).contains(&scaled[2]), "shader values {scaled:?}");
    program.shader.code = "m.color = mask.bgr;".into();
    program.maps.insert(
        Map::ShaderMask,
        TextureSource::File {
            path: "detail.png".into(),
            uid: None,
        },
    );
    let masked_custom = render(program.clone());
    assert!(
        masked_custom[2] > 230 && masked_custom[0] < 12,
        "shader mask {masked_custom:?}"
    );
    program.shader.code = "bad WGSL!".into();
    assert_eq!(render(program), red);
    let mut stencil = mat.clone();
    stencil.stencil = StencilMode::Custom;
    stencil.stencil_read = true;
    stencil.stencil_compare = StencilCompare::Equal;
    assert!(render(stencil.clone())[0] < 4);
    stencil.stencil_reference = 0;
    assert_eq!(render(stencil.clone()), red);
    stencil.stencil = StencilMode::Outline;
    stencil.stencil_reference = 1;
    assert_eq!(render(stencil.clone()), red);
    stencil.stencil = StencilMode::Xray;
    assert_eq!(render(stencil), red);
    mat.albedo = [0., 1., 0.];
    let green = render(mat.clone());
    assert!(green[1] > 240 && green[0] < 4, "{green:?}");
    let mut detail = mat.clone();
    detail.detail_enabled = true;
    detail.maps.insert(
        Map::DetailAlbedo,
        TextureSource::File {
            path: "detail.png".into(),
            uid: None,
        },
    );
    detail.maps.insert(
        Map::Roughness,
        TextureSource::File {
            path: "detail.png".into(),
            uid: None,
        },
    );
    let blue = render(detail.clone());
    assert!(blue[2] > 220 && blue[0] < 20, "UV2 + array {blue:?}");
    detail.detail_uv2 = false;
    let main_uv = render(detail);
    assert!(
        main_uv[0] > 220 && main_uv[2] < 20,
        "UV1 + array {main_uv:?}"
    );
    mat.transparency = Transparency::Scissor;
    mat.opacity = 0.1;
    let masked = render(mat.clone());
    assert!(masked[1] < 4, "{masked:?}");
    mat.cast_shadows = false;
    assert_eq!(render(mat.clone()), masked);
    mat.cast_shadows = true;
    mat.transparency = Transparency::DepthPrepass;
    mat.opacity = 0.5;
    let glass = render(mat.clone());
    assert!((175..=195).contains(&glass[1]), "{glass:?}");
    mat.shading = Shading::PerPixel;
    mat.emission_enabled = true;
    mat.emission = [0., 0., 1.];
    let glow = render(mat.clone());
    assert!(glow[2] > 160, "{glow:?}");
    mat.transparency = Transparency::Alpha;
    mat.refraction_enabled = true;
    mat.proximity_fade = Some(0.1);
    mat.emission_enabled = false;
    let refracted = render(mat.clone());
    assert!(refracted[1] > 0 && refracted[1] < green[1], "{refracted:?}");
    mat.refraction_enabled = false;
    mat.proximity_fade = None;
    mat.transparency = Transparency::Opaque;
    mat.ambient_light = false;
    let dark = render(mat);
    std::fs::remove_file(directory.join("detail.png")).unwrap();
    std::fs::remove_dir(directory).unwrap();
    assert!(dark[1] < 4, "{dark:?}");
}
