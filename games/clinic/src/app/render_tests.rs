//! Regression checks on the same game objects and display pipeline as the window.
use super::*;
use crate::rooms::Room;
use astrae_render::Capture;

fn office(size: [u32; 2], ticks: usize) -> Result<(Game, Input)> {
    let mut game = Game::silent(crate::test_assets_root());
    game.start_game()?;
    let mut input = Input {
        screen_size: Vec2::new(size[0] as f32, size[1] as f32),
        ..Input::default()
    };
    for _ in 0..ticks {
        if game.has_active_dialogue() {
            crate::headless::advance_dialogue(&game, &mut input, None);
        }
        game.update(1.0 / 60.0, &input);
        input.clear_frame();
    }
    Ok((game, input))
}

#[test]
fn player_range_excludes_props_tracks_the_robe_and_hides_skin_behind_denim() {
    let (mut game, input) = office([1280, 720], 300).unwrap();
    let check_parts = |game: &Game| {
        let mut objects = Vec::new();
        let frame = game.prepare_frame(16.0 / 9.0, &mut objects).unwrap();
        let parts = &objects[frame.player_objects];
        let mut expected = Vec::new();
        game.office
            .as_ref()
            .unwrap()
            .player
            .append_objects(&mut expected);
        assert!(!expected.is_empty());
        assert_eq!(parts.len(), expected.len());
        for (draw, part) in parts.iter().zip(&expected) {
            assert_eq!((draw.mesh, draw.material), (part.mesh, part.material));
            let material = game.assets.pbr_material(draw.material);
            if let Some(texture) = material.base_color_texture {
                assert!(game.assets.texture_mip_levels(texture) > 1);
            }
        }
        parts.len()
    };
    let without_robe = check_parts(&game);
    {
        let office = game.office.as_ref().unwrap();
        let mut parts = Vec::new();
        office.player.append_objects(&mut parts);
        let by_material = |name| {
            parts
                .iter()
                .find(|p| game.assets.pbr_material(p.material).name == name)
                .unwrap()
        };
        let skin = by_material("");
        let jeans = by_material("JeansMaterial");
        assert_eq!(game.assets.pbr_material(skin.material).metallic, 0.0);
        // At these sample centres the unmasked thigh was in front of the
        // denim by a fraction of a millimetre in the idle animation.
        for y in [331.5, 332.5] {
            let (origin, direction) = office
                .camera
                .ray(Vec2::new(772.5, y), input.screen_size, 16.0 / 9.0)
                .unwrap();
            let ray = crate::picking::Ray { origin, direction };
            let hit = |object: &astrae_render::PbrObject<'_>| {
                ray.mesh(
                    &game.assets,
                    object.mesh,
                    object.transform,
                    object.joints,
                    true,
                    f32::INFINITY,
                )
            };
            let denim = hit(jeans).expect("ray must hit jeans");
            assert!(hit(skin).is_none_or(|body| body.distance > denim.distance));
        }
    }
    game.debug_wear_robe().unwrap();
    let with_robe = check_parts(&game);
    assert!(with_robe > without_robe);
    for room in [Room::Corridor, Room::Toilet, Room::Corridor] {
        game.debug_travel(room).unwrap();
        assert_eq!(check_parts(&game), with_robe);
    }
}

#[test]
#[ignore = "requires a headless GPU adapter and the clinic assets"]
fn retina_gameplay_matches_bevy_height_and_only_refines_the_visible_character() -> Result<()> {
    // Reference: the opening wide shot, 3.25 s after spawn at 60 Hz.
    // The Bevy image covers rows 527..=787, including the hair tuft.
    let native = [2560, 1528];
    let low = [1280, 764];
    let root = crate::test_assets_root();
    let (game, _) = office(native, 195)?;
    let instance = astrae_render::platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false))?;
    let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, low[0], low[1]);
    crate::setup_environment(&mut renderer, &gpu, &root);
    let mut output = SceneOutput::default();
    output.prepare(&gpu, Capture::FORMAT, native, low);
    let capture = Capture::new(&gpu, native[0], native[1]);
    let plain = Capture::new(&gpu, native[0], native[1]);
    let mut encoder = gpu.encoder();
    let rect = render_game_frame(
        &game,
        &gpu,
        &mut renderer,
        &mut encoder,
        &capture.view,
        &output,
    )?
    .expect("the distant character should fit within the detail budget");
    output.composite(&gpu, &mut encoder, &plain.view);
    capture.copy(&mut encoder);
    plain.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let detailed = capture.rgba(&gpu)?;
    let upscaled = plain.rgba(&gpu)?;
    let mut changed = 0;
    let [x, y, w, h] = rect.map(|n| n as usize);
    for (i, (a, b)) in detailed
        .chunks_exact(4)
        .zip(upscaled.chunks_exact(4))
        .enumerate()
    {
        if a != b {
            changed += 1;
            let (col, row) = (i % 2560, i / 2560);
            assert!((x..x + w).contains(&col) && (y..y + h).contains(&row));
            // Even within the crop, leave the door and its handle alone.
            assert!(
                (1490..1645).contains(&col) && (518..796).contains(&row),
                "changed background at {col}, {row}"
            );
        }
    }
    assert!(
        changed > 8000 && changed < w * h / 2,
        "{changed} changed in {rect:?}"
    );
    let pixel = |col: usize, row: usize, red: u8, warmth: u8| {
        let i = (row * 2560 + col) * 4;
        detailed[i] > red && detailed[i].saturating_sub(detailed[i + 2]) > warmth
    };
    let top = (490..570)
        .find(|&row| (1520..1640).any(|col| pixel(col, row, 171, 18)))
        .unwrap();
    let bottom = (760..815)
        .rev()
        .find(|&row| (1510..1600).any(|col| pixel(col, row, 135, 14)))
        .unwrap();
    let height = bottom + 1 - top;
    assert!(height.abs_diff(261) <= 3, "{top}..={bottom}");
    eprintln!("detail {rect:?} changes {changed} pixels, height {height}");

    // Resizing back to a 1:1 surface must bypass the second draw.
    output.prepare(&gpu, Capture::FORMAT, native, native);
    let mut encoder = gpu.encoder();
    assert!(
        render_game_frame(
            &game,
            &gpu,
            &mut renderer,
            &mut encoder,
            &capture.view,
            &output
        )?
        .is_none()
    );
    capture.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let direct = capture.rgba(&gpu)?;
    let error = |pixels: &[u8]| {
        (530..780)
            .flat_map(|row| (1525..1610).map(move |col| (row * 2560 + col) * 4))
            .map(|i| u64::from(direct[i].abs_diff(pixels[i])))
            .sum::<u64>()
    };
    assert!(
        error(&detailed) < error(&upscaled),
        "detail should be closer to native rendering"
    );
    Ok(())
}

#[test]
#[ignore = "requires a headless GPU adapter and the clinic assets"]
fn detail_survives_robe_animation_room_changes_reflections_and_odd_viewports() -> Result<()> {
    let native = [1921, 1081];
    let (mut game, input) = office(native, 210)?;
    let instance = astrae_render::platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false))?;
    let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, native[0], native[1]);
    crate::setup_environment(&mut renderer, &gpu, &crate::test_assets_root());
    let mut output = SceneOutput::default();
    let capture = Capture::new(&gpu, native[0], native[1]);
    game.debug_wear_robe()?;
    for room in [Room::Office, Room::Corridor, Room::Toilet, Room::Corridor] {
        if room != Room::Office {
            game.debug_travel(room)?;
        }
        let low = if room == Room::Office {
            [961, 541]
        } else {
            [1441, 811]
        };
        output.prepare(&gpu, Capture::FORMAT, native, low);
        for _ in 0..3 {
            game.update(1.0 / 60.0, &input);
            let mut encoder = gpu.encoder();
            let rect = render_game_frame(
                &game,
                &gpu,
                &mut renderer,
                &mut encoder,
                &capture.view,
                &output,
            )?;
            let [x, y, w, h] = rect.expect("player in view");
            assert!(x + w <= native[0] && y + h <= native[1]);
            assert!(w * h * 100 <= 8 * native[0] * native[1]);
            gpu.queue.submit([encoder.finish()]);
        }
        let info = game
            .prepare_frame(native[0] as f32 / native[1] as f32, &mut Vec::new())
            .unwrap();
        if room == Room::Toilet {
            assert!(info.reflection.is_some());
        }
    }
    gpu.wait(None)
}

#[test]
#[ignore = "requires a headless GPU adapter and the clinic assets"]
fn arrival_shows_the_actor_then_near_floor_then_distant_floor() -> Result<()> {
    let size = [1280, 720];
    let (mut game, input) = office(size, 0)?;
    let instance = astrae_render::platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false))?;
    let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, size[0], size[1]);
    crate::setup_environment(&mut renderer, &gpu, &crate::test_assets_root());
    let mut output = SceneOutput::default();
    let capture = Capture::new(&gpu, size[0], size[1]);
    for (stage, ticks) in [0, 50, 61].into_iter().enumerate() {
        for _ in 0..ticks {
            game.update(1.0 / 60.0, &input);
        }
        assert_eq!(game.arrival.is_some(), stage != 2);
        assert!(!game.has_active_dialogue());
        for low in [size, [640, 360]] {
            output.prepare(&gpu, Capture::FORMAT, size, low);
            let mut encoder = gpu.encoder();
            let crop = render_game_frame(
                &game,
                &gpu,
                &mut renderer,
                &mut encoder,
                &capture.view,
                &output,
            )?;
            assert_eq!(crop.is_some(), low != size);
            capture.copy(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            let pixels = capture.rgba(&gpu)?;
            // Average a patch instead of relying on one subpixel or a drifting mote.
            let red = |x: usize, y: usize| {
                let mut sum = 0;
                for row in y - 4..y + 5 {
                    for col in x - 4..x + 5 {
                        sum += usize::from(pixels[(row * 1280 + col) * 4]);
                    }
                }
                sum / 81
            };
            let samples = [red(780, 274), red(700, 407), red(260, 425)];
            assert!(samples[0] > 145, "{low:?} hair {samples:?}");
            assert_eq!(samples[1] > 100, stage >= 1, "{low:?} near {samples:?}");
            assert_eq!(samples[2] > 100, stage == 2, "{low:?} far {samples:?}");
            assert!(pixels.chunks_exact(4).all(|px| px[3] == 255));
        }
    }
    Ok(())
}
