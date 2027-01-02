use super::*;

mod benchmark;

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
        capture.copy_from(&mut encoder, renderer.textures[id.0].view.texture(), 0);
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
    use ShadowUpdate::*;
    assert_eq!(layer.update(projection, 1, &mut vec![caster]), Redraw);
    assert_eq!(layer.update(projection, 1, &mut vec![caster]), Unchanged);
    assert_eq!(layer.update(moved, 1, &mut vec![caster]), Redraw);
    caster.transform = Mat4::from_translation(Vec3::X);
    assert_eq!(layer.update(moved, 1, &mut vec![caster]), Redraw);
    caster.version += 1;
    assert_eq!(layer.update(moved, 1, &mut vec![caster]), Redraw);
    let mut animated = caster;
    animated.instance = 4;
    assert_eq!(layer.update(moved, 1, &mut vec![caster, animated]), Animate);
    assert_eq!(layer.update(moved, 1, &mut vec![caster, animated]), Animate);
    assert_eq!(layer.update(moved, 1, &mut vec![caster]), Animate);
    assert_eq!(layer.update(moved, 1, &mut vec![caster]), Unchanged);
    assert_eq!(layer.update(moved, 0, &mut vec![]), Redraw);
    assert_eq!(layer.update(moved, 0, &mut vec![]), Unchanged);
}

#[test]
fn static_shadow_maps_follow_geometry_and_light_changes() {
    let point = Light::point(Vec3::ZERO, Vec3::ONE, 1., 10.).with_shadows();
    let mut next = ShadowKey {
        revision: 1,
        lights: lights::prepare(&[point], &mut Vec::new()).0,
    };
    let cached = ShadowKey {
        revision: next.revision,
        lights: next.lights,
    };
    assert!(shadow_maps_dirty(None, Some(&next)));
    assert!(!shadow_maps_dirty(Some(&cached), Some(&next)));
    assert!(shadow_maps_dirty(Some(&cached), None));
    next.revision += 1;
    assert!(shadow_maps_dirty(Some(&cached), Some(&next)));
    next.revision = cached.revision;
    next.lights.point[0] = Some((Vec3::X, point.range));
    assert!(shadow_maps_dirty(Some(&cached), Some(&next)));
    next.lights = cached.lights;
    next.lights.directional = Some(Vec3::NEG_Y);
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

fn render_quads(
    gpu: &Gpu,
    renderer: &mut PbrRenderer,
    assets: &Assets,
    objects: &[PbrObject<'_>],
    lights: &[Light],
    post: PostProcess,
) -> Result<Vec<u8>> {
    let [width, height] = renderer.size;
    let capture = crate::Capture::new(gpu, width, height);
    let frame = PbrFrame {
        view_projection: Mat4::IDENTITY,
        camera_position: Vec3::Z * 10.0,
        ambient: [0.0; 3],
        clear: wgpu::Color::BLACK,
        lights,
        objects,
        viewport: [width as f32, height as f32],
        clip_plane: [0.0, 0.0, 0.0, 1.0],
        time: 0.0,
        post: PostProcess {
            tonemap: Tonemap::Linear,
            ..post
        },
        environment: [0.0; 2],
    };
    let mut encoder = gpu.encoder();
    renderer.render_into(gpu, assets, &mut encoder, &capture.view, &frame)?;
    capture.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    capture.rgba(gpu)
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn rectangular_light_samples_and_following_lights_match_point_sources() -> Result<()> {
    use crate::Capture;
    let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
    // The centre pixel of an odd-sized target lies exactly at (0, 0, 0.5).
    let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, 65, 65);
    let mut assets = Assets::default();
    let mesh = textured_quad(&mut assets);
    let material = assets.add_pbr_material(Default::default());
    let objects = [PbrObject::new(mesh, material, Mat4::IDENTITY)];
    let mut centre = |lights: &[Light]| -> Result<[u8; 3]> {
        let pixels = render_quads(
            &gpu,
            &mut renderer,
            &assets,
            &objects,
            lights,
            PostProcess::default(),
        )?;
        let index = 4 * (32 * 65 + 32);
        Ok(std::array::from_fn(|c| pixels[index + c]))
    };

    let position = Vec3::new(0.35, -0.2, 1.5);
    let axes = [Vec3::X * 0.8, Vec3::Y * 0.6];
    let panel = Light::rect(position, -Vec3::Z, Vec3::X, 2.0, 4.0, axes);
    let away = Light::spot(position, Vec3::Z, Vec3::Y, 5.0, 4.0, [15.0, 25.0]);
    let blue = Light::point(position, Vec3::Z, 1.0, 4.0);
    let actual = centre(&[panel, away, blue])?;
    // A fully excluded prefix must advance to the rectangular light and
    // still evaluate all its corners and the local light beyond the mask.
    let far = Light::point(Vec3::X * 10., Vec3::ONE, 5., 1.);
    let mut prefixed = vec![far; 28];
    prefixed.extend([panel, away, blue]);
    assert_eq!(centre(&prefixed)?, actual);
    // Move a light into range without changing the receiver.
    prefixed[0] = Light::point(position, Vec3::Y, 1., 4.);
    assert!(centre(&prefixed)?[1] > actual[1]);

    // Integrate the four Gaussian samples independently at the receiver.
    let mut reference = Vec::new();
    for y in [-1.0, 1.0] {
        for x in [-1.0, 1.0] {
            let p = position + (axes[0] * x + axes[1] * y) / 3.0_f32.sqrt();
            let cosine = (p - Vec3::Z * 0.5).normalize().z;
            reference.push(Light::point(p, Vec3::X, 0.5 * cosine, 4.0));
        }
    }
    reference.push(blue);
    let expected = centre(&reference)?;
    assert!(expected[0] > 32 && expected[2] > 32 && expected[1] == 0);
    for (a, b) in actual.into_iter().zip(expected) {
        assert!(a.abs_diff(b) <= 1, "{actual:?} vs {expected:?}");
    }
    Ok(())
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn point_and_spot_contacts_match_mixed_lights_across_clear_and_blocked_samples() -> Result<()> {
    let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
    let mut renderer = PbrRenderer::new(&gpu, crate::Capture::FORMAT, 181, 97);
    let mut assets = Assets::default();
    let mesh = textured_quad(&mut assets);
    // Depth increases along +Z in this orthographic test. Cast towards -Z.
    assets.edit_model_vertices(mesh, |vertices| {
        for v in vertices {
            v.normal = [0., 0., -1.];
        }
    });
    let material = assets.add_pbr_material(Default::default());
    let receiver = PbrObject::new(mesh, material, Mat4::IDENTITY);
    let blocker = PbrObject::new(
        mesh,
        material,
        Mat4::from_translation(Vec3::new(0.15, 0., -0.05))
            * Mat4::from_scale(Vec3::new(0.05, 0.4, 1.)),
    );
    let p = Vec3::new(1.4, 0., 0.22);
    let mut point = Light::point(p, Vec3::X, 5., 4.);
    let mut spot = Light::spot(p, Vec3::Z * 0.5 - p, Vec3::Y, 5., 4., [20., 30.]);
    point.contact_shadows = true;
    spot.contact_shadows = true;
    let dark = Light::directional(-Vec3::Z, Vec3::ZERO, 0.);
    for steps in [11, 12, 32] {
        let post = PostProcess {
            contact_shadows: Some(ContactShadows {
                length: 0.30,
                thickness: 0.06,
                steps,
            }),
            ..Default::default()
        };
        let mut draw = |objects: &[PbrObject<'_>], lights: &[Light]| {
            render_quads(&gpu, &mut renderer, &assets, objects, lights, post)
        };
        let clear = draw(&[receiver], &[point, spot])?;
        let blocked = draw(&[receiver, blocker], &[point, spot])?;
        let reference = draw(&[receiver, blocker], &[point, spot, dark])?;
        assert!(
            blocked == reference,
            "light classification changed the image at {steps} steps"
        );
        let centre = 4 * (48 * 181 + 90);
        for c in [centre, centre + 1] {
            assert!(
                clear[c] > 32 && blocked[c] < 5,
                "steps={steps}: {} -> {}",
                clear[c],
                blocked[c]
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn static_shadow_depth_tracks_moving_casters_lights_and_mesh_edits() -> Result<()> {
    let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
    let mut renderer = PbrRenderer::new(&gpu, crate::Capture::FORMAT, 97, 97);
    let mut assets = Assets::default();
    let mesh = textured_quad(&mut assets);
    let occluder = textured_quad(&mut assets);
    let material = assets.add_pbr_material(Default::default());
    let quad = |x, y, size| {
        PbrObject::new(
            occluder,
            material,
            Mat4::from_translation(Vec3::new(x, y, 0.32))
                * Mat4::from_scale(Vec3::new(size, size, 1.)),
        )
    };
    let draw = |renderer: &mut PbrRenderer, assets: &Assets, lamp, moving: Option<f32>| {
        let mut objects = vec![PbrObject::new(mesh, material, Mat4::IDENTITY)];
        for i in 0..16 {
            objects.push(quad(i as f32 * 0.06 - 0.45, -0.35, 0.035));
        }
        if let Some(x) = moving {
            let mut object = quad(x, 0.1, 0.14);
            object.paper_motion = Some(PaperMotion {
                elapsed_seconds: 0.,
                strength: 0.,
            });
            objects.push(object);
        }
        let light = Light::point(Vec3::new(lamp, 0., 2.), Vec3::ONE, 3., 5.).with_shadows();
        render_quads(
            &gpu,
            renderer,
            assets,
            &objects,
            &[light],
            PostProcess::default(),
        )
    };
    let frames = [
        (0., Some(-0.2)),
        (0., Some(-0.2)),
        (0., Some(0.2)),
        (0., None),
        (0., None),
        (0., Some(-0.2)),
        (0.3, Some(-0.2)),
        (0.3, Some(0.2)),
    ];
    renderer.cache_static_depth = false;
    let mut reference = Vec::new();
    for (lamp, moving) in frames {
        renderer.shadow_faces.fill_with(ShadowLayer::default);
        reference.push(draw(&mut renderer, &assets, lamp, moving)?);
    }
    assert!(reference[0] != reference[2] && reference[2] != reference[3]);
    renderer.cache_static_depth = true;
    renderer.shadow_faces.fill_with(ShadowLayer::default);
    for (i, (lamp, moving)) in frames.into_iter().enumerate() {
        let result = draw(&mut renderer, &assets, lamp, moving)?;
        assert!(result == reference[i], "shadow cache mismatch on frame {i}");
        if i == 1 || i == 7 {
            assert!(
                renderer
                    .shadow_faces
                    .iter()
                    .any(|face| face.static_depth.is_some())
            );
        }
    }
    assets.edit_model_vertices(occluder, |vertices| {
        for v in vertices {
            v.position[1] += 1.5;
        }
    });
    let changed = draw(&mut renderer, &assets, 0.3, Some(0.2))?;
    assert!(changed != reference[7]);
    renderer.shadow_faces.fill_with(ShadowLayer::default);
    assert!(changed == draw(&mut renderer, &assets, 0.3, Some(0.2))?);
    Ok(())
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn opaque_depth_preserves_coplanar_order_and_translucency() -> Result<()> {
    use astrae_assets::model::PbrMaterial;
    let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
    let mut renderer = PbrRenderer::new(&gpu, crate::Capture::FORMAT, 64, 64);
    let mut assets = Assets::default();
    let mesh = textured_quad(&mut assets);
    let [red, green, blue] = [Vec3::X, Vec3::Y, Vec3::Z].map(|color| {
        assets.add_pbr_material(PbrMaterial {
            base_color: color.extend(1.0).to_array(),
            unlit: true,
            ..Default::default()
        })
    });
    let quad = |material, z, size| {
        let transform =
            Mat4::from_translation(Vec3::Z * z) * Mat4::from_scale(Vec3::new(size, size, 1.0));
        PbrObject::new(mesh, material, transform)
    };
    let mut background = quad(red, 0.2, 1.0);
    background.transform *= Mat4::from_rotation_z(0.3);
    let objects = [
        background,
        quad(green, 0.0, 0.8),
        quad(blue, 0.0, 0.6),
        quad(red, 0.1, 0.5),
        quad(green, -0.1, 0.3).with_opacity(0.5),
    ];
    let mut light = Light::point(Vec3::Z, Vec3::ONE, 1.0, 3.0);
    light.contact_shadows = true;
    let post = PostProcess {
        contact_shadows: Some(ContactShadows {
            length: 0.08,
            thickness: 0.035,
            steps: 12,
        }),
        anti_aliasing: AntiAliasing::Smaa,
        ..Default::default()
    };
    let draw = |renderer: &mut PbrRenderer| {
        render_quads(&gpu, renderer, &assets, &objects, &[light], post)
    };
    let result = draw(&mut renderer)?;
    renderer.opaque_depth = None;
    let reference = draw(&mut renderer)?;
    assert!(
        result == reference,
        "depth priming changed the visible layers"
    );
    let pixel = |x: usize| &result[4 * (32 * 64 + x)..][..3];
    assert_eq!(pixel(43), &[0, 0, 255]);
    assert!(pixel(32)[1] > 150 && pixel(32)[2] > 150);
    // A slanted outer edge should still blend red into the black background.
    assert!(
        result
            .chunks_exact(4)
            .any(|px| { (1..255).contains(&px[0]) && px[1] == 0 && px[2] == 0 })
    );
    Ok(())
}

#[test]
#[ignore = "requires a headless GPU adapter"]
fn packed_bloom_matches_the_five_tap_kernel_on_even_and_odd_targets() -> Result<()> {
    use astrae_assets::model::PbrMaterial;
    let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
    let mut renderer = PbrRenderer::new(&gpu, crate::Capture::FORMAT, 64, 64);
    let mut assets = Assets::default();
    let mesh = textured_quad(&mut assets);
    let white = assets.add_pbr_material(PbrMaterial {
        base_color: [1.0; 4],
        unlit: true,
        ..Default::default()
    });
    let post = PostProcess {
        bloom_threshold: 0.0,
        bloom_intensity: 1.0,
        ..Default::default()
    };
    for side in [64, 65] {
        renderer.resize(&gpu, side, side);
        // A white 2x2 patch produces one bright texel at (15, 15) after extraction.
        let pixel = 2.0 / side as f32;
        let centre = 31.0 * pixel - 1.0;
        let transform = Mat4::from_translation(Vec3::new(centre, -centre, 0.0))
            * Mat4::from_scale(Vec3::new(pixel / 0.75, pixel / 0.75, 1.0));
        let objects = [PbrObject::new(mesh, white, transform)];
        let image = render_quads(&gpu, &mut renderer, &assets, &objects, &[], post)?;
        // Evaluate the original five bilinear samples directly, without packing.
        let kernel = [0.2865048, 0.7316156, 1.0, 0.7316156, 0.2865048];
        let response = |i: u32| {
            let mut sum = 0.0;
            for (k, weight) in kernel.iter().enumerate() {
                let x = (i as f32 + 0.5 + 2.0 * (k as f32 - 2.0)) * 32.0 / side as f32;
                sum += weight * (1.0 - (x - 15.5).abs()).max(0.0);
            }
            sum / kernel.iter().sum::<f32>()
        };
        for y in 24..38 {
            for x in 24..38 {
                if (30..32).contains(&x) && (30..32).contains(&y) {
                    continue;
                }
                let expected = response(x) * response(y);
                let value = image[(4 * (y * side + x)) as usize] as f32 / 255.0;
                let linear = if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                };
                assert!(
                    (linear - expected).abs() < 0.003,
                    "{side} ({x}, {y}): {linear} vs {expected}"
                );
            }
        }
    }
    Ok(())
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
fn surface_variants_follow_each_view_and_reset_between_asset_stores() -> Result<()> {
    use astrae_assets::materials::{
        Cull, Material3d, MaterialSlots, MaterialStack, PreparedMaterials, Shading,
    };
    let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
    let mut renderer = PbrRenderer::new(&gpu, crate::Capture::FORMAT, 32, 32);
    let capture = crate::Capture::new(&gpu, 32, 32);
    let scene = |albedo| -> Result<_> {
        let mut assets = Assets::default();
        let mesh = textured_quad(&mut assets);
        let slots = MaterialSlots {
            all: Some(MaterialStack {
                file: None,
                base: Material3d {
                    albedo,
                    shading: Shading::Unshaded,
                    cull: Cull::Disabled,
                    ..Default::default()
                },
                passes: vec![],
            }),
            ..Default::default()
        };
        let mut prepared = PreparedMaterials::default();
        assets.prepare_surfaces(std::path::Path::new("."), &slots, None, &mut prepared)?;
        Ok((assets, mesh, prepared.surface(0)[0]))
    };
    let (red, mesh, material) = scene([1., 0., 0.])?;
    let object = PbrObject::new(mesh, material, Mat4::IDENTITY);
    let objects = [
        object,
        object.with_opacity(0.5),
        object.mirror(),
        PbrObject::new(mesh, material, Mat4::from_translation(2. * Vec3::X)),
    ];
    let frame = PbrFrame {
        view_projection: Mat4::IDENTITY,
        camera_position: Vec3::Z * 2.,
        ambient: [1.; 3],
        clear: wgpu::Color::BLACK,
        lights: &[],
        objects: &objects,
        viewport: [32., 32.],
        clip_plane: [0., 0., 0., 1.],
        time: 0.,
        post: PostProcess::default(),
        environment: [0.; 2],
    };
    let reflected = PbrFrame {
        view_projection: Mat4::from_translation(-0.5 * Vec3::X),
        ..frame
    };
    for _ in 0..2 {
        let mut encoder = gpu.encoder();
        renderer.render_with_reflection(
            &gpu,
            &red,
            &mut encoder,
            &capture.view,
            &frame,
            &reflected,
        )?;
        gpu.wait(Some(gpu.queue.submit([encoder.finish()])))?;
        assert_eq!(renderer.main_queue.visible, [true, true, true, false]);
        assert_eq!(renderer.reflection_queue.visible, [true, true, false, true]);
    }
    assert!(renderer.main_queue.pending.is_empty());
    assert!(renderer.reflection_queue.pending.is_empty());
    let surface = renderer.materials[material.0].surface.as_ref().unwrap();
    for reflected in [false, true] {
        for opacity in [1., 0.5] {
            assert!(
                surface
                    .resolved(surface::Variant::new(opacity, reflected))
                    .is_some()
            );
        }
    }
    let (blue, other_mesh, other_material) = scene([0., 0., 1.])?;
    assert_eq!((mesh, material), (other_mesh, other_material));
    for (assets, channel) in [(&blue, 2), (&red, 0)] {
        let pixels = render_quads(
            &gpu,
            &mut renderer,
            assets,
            &[object],
            &[],
            PostProcess::default(),
        )?;
        let center = (16 * 32 + 16) * 4;
        assert!(pixels[center + channel] > 240);
        assert!(pixels[center + 2 - channel] < 4);
        let surface = renderer.materials[material.0].surface.as_ref().unwrap();
        assert!(surface.resolved(surface::Variant::new(0.5, true)).is_none());
    }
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
