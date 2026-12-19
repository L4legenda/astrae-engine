//! Offscreen game frame capture for checks and screenshots: runs the real
//! game/UI update loop and renders the same scene + egui passes as the window.

mod walkthrough;

use std::path::Path;

use crate::app::render_game_frame;
use anyhow::Result;
use astrae_render::{AntiAliasing, Capture, Gpu, PbrRenderer};
use glam::{Vec2, Vec3};
use std::time::Instant;

use crate::game::{Game, Input, UiActions};

pub struct GameShotOptions {
    pub scene: Option<std::path::PathBuf>,
    pub start_game: bool,
    pub dialogue: Option<String>,
    pub benchmark: Option<usize>,
    pub run_seconds: f32,
    pub auto_dialogue: bool,
    pub choice: Option<usize>,
    pub auto_play: bool,
    pub tour: Option<String>,
    pub width: u32,
    pub height: u32,
}

pub fn run(root: &Path, options: &GameShotOptions, path: Option<&Path>) -> Result<()> {
    let width = options.width.max(1);
    let height = options.height.max(1);
    let mut game = Game::silent(root).with_start(options.scene.clone(), options.dialogue.clone());
    if options.start_game {
        game.start_game()?;
    }
    let walkthrough = options.tour.as_deref() == Some("walkthrough");
    if walkthrough {
        walkthrough::run(
            &mut game,
            Vec2::new(width as f32, height as f32),
            options.run_seconds,
        )?;
        if path.is_none() && options.benchmark.is_none() {
            return Ok(());
        }
    } else if let Some(tour) = &options.tour {
        match tour.as_str() {
            "corridor" | "hover_wc_door" | "taa_motion" => {
                game.debug_travel(crate::rooms::Room::Corridor)?
            }
            "toilet" | "hover_toilet" => game.debug_travel(crate::rooms::Room::Toilet)?,
            "ending" => {
                game.debug_travel(crate::rooms::Room::Toilet)?;
                game.debug_sit_toilet(0);
            }
            "robe" => game.debug_wear_robe()?,
            "exam" | "book" | "book3d" | "paper" | "pill" | "injection" | "palpation"
            | "stethoscope" | "highlight" | "marker" | "hover" | "hover_desk" => {}
            other => {
                anyhow::bail!(
                    "unknown tour {other:?}; expected corridor, toilet, ending, robe, exam, book, paper, pill, injection, palpation, stethoscope, highlight, marker, hover, hover_desk, hover_toilet, hover_wc_door or taa_motion"
                )
            }
        }
    }
    let mut input = Input {
        screen_size: Vec2::new(width as f32, height as f32),
        ..Input::default()
    };
    let dt = 1.0 / 60.0;
    let steps = if walkthrough {
        0
    } else {
        (options.run_seconds / dt).ceil() as usize
    };
    let mut last_logged = f32::NEG_INFINITY;
    let mut marker_clicked = false;
    let mut pill_box_clicked = false;
    for step in 0..steps {
        let now = step as f32 * dt;
        let room_hover = match options.tour.as_deref() {
            Some("hover_toilet") => Some(Vec3::new(1.35, 0.9, -2.84)),
            Some("hover_wc_door") => Some(Vec3::new(6.0, 1.2, -8.0)),
            _ => None,
        };
        if let Some(target) = room_hover
            && let Some(location) = &game.location
        {
            let clip = location
                .camera
                .view_projection(width as f32 / height as f32)
                * target.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            input.mouse_position = Some(Vec2::new(
                (ndc.x * 0.5 + 0.5) * width as f32,
                (0.5 - ndc.y * 0.5) * height as f32,
            ));
        }
        let office_hover = match options.tour.as_deref() {
            Some("hover") => Some(Vec3::new(3.18, 1.0, -2.42)),
            Some("hover_desk") => Some(Vec3::new(-2.25, 0.9, -2.4)),
            _ => None,
        };
        if let Some(target) = office_hover
            && !game.has_active_dialogue()
            && let Some(office) = &game.office
            && !office.flow.locks_controls()
            && !office.seated
        {
            input.mouse_position = office.camera.project_to_screen(target, input.screen_size);
        }
        if options.tour.as_deref() == Some("marker")
            && !marker_clicked
            && !game.has_active_dialogue()
            && let Some(office) = &game.office
            && !office.flow.locks_controls()
            && !office.seated
        {
            let aspect = width as f32 / height as f32;
            let clip = office.camera.view_projection(aspect) * Vec3::new(0.2, 0.0, 0.4).extend(1.0);
            let ndc = clip.truncate() / clip.w;
            input.mouse_position = Some(Vec2::new(
                (ndc.x * 0.5 + 0.5) * width as f32,
                (0.5 - ndc.y * 0.5) * height as f32,
            ));
            input.left_clicked = true;
            marker_clicked = true;
        }
        if options.auto_play && now - last_logged >= 1.0 {
            last_logged = now;
            if let Some(office) = &game.office {
                eprintln!(
                    "t={now:.1}s dialogue={:?} phase={:?} seated={} patient={} phase={} complete={} earnings={} stress={}% err={:?}",
                    game.dialogue.session_id(),
                    game.dialogue.phase(),
                    office.seated,
                    office
                        .patients
                        .current_case()
                        .map(|case| case.id.as_str())
                        .unwrap_or("-"),
                    office.patients.debug_phase(),
                    office.patients.is_complete(),
                    office.patients.earnings,
                    game.stress.percent(),
                    game.last_error(),
                );
            }
        }
        if (options.auto_play
            || matches!(
                options.tour.as_deref(),
                Some(
                    "exam"
                        | "book"
                        | "book3d"
                        | "paper"
                        | "pill"
                        | "injection"
                        | "palpation"
                        | "stethoscope"
                        | "highlight"
                )
            ))
            && !game.has_active_dialogue()
            && let Some(office) = &game.office
        {
            if !office.seated && !office.patients.is_complete() && !office.flow.locks_controls() {
                game.debug_sit();
            } else if options.auto_play
                && office.seated
                && office.patients.has_consultation()
                && !office.patients.is_complete()
            {
                game.debug_open_report();
            }
        }
        if matches!(options.tour.as_deref(), Some("book" | "book3d"))
            && !game.handbook.is_open()
            && !game.has_active_dialogue()
            && game
                .office
                .as_ref()
                .is_some_and(|office| office.seated && office.patients.in_consultation())
        {
            game.handbook.open();
        }
        if options.tour.as_deref() == Some("paper")
            && !game.has_active_dialogue()
            && game
                .office
                .as_ref()
                .is_some_and(|office| office.seated && office.patients.in_consultation())
        {
            game.debug_open_report();
        }
        if options.tour.as_deref() == Some("paper")
            && let Some(choice) = options.choice
            && let Some(office) = &game.office
            && office.camera.clipboard_ready()
            && let Some(row) = office.paper_row_world(crate::paper::PaperAction::Choose(choice))
        {
            input.mouse_position = office.camera.project_to_screen(row, input.screen_size);
        }
        if options.tour.as_deref() == Some("pill")
            && !pill_box_clicked
            && !game.has_active_dialogue()
            && let Some(office) = &game.office
            && office.seated
            && office.patients.in_consultation()
            && office.camera.table_ready()
            && let Some(prop) = office.props.first()
        {
            let lid = prop.transform.transform_point3(Vec3::new(0.0, 0.054, 0.0));
            input.mouse_position = office.camera.project_to_screen(lid, input.screen_size);
            input.left_pressed = input.mouse_position.is_some();
            pill_box_clicked = input.left_pressed;
        }
        if options.tour.as_deref() == Some("injection")
            && !game.injection.is_open()
            && !game.has_active_dialogue()
            && game
                .office
                .as_ref()
                .is_some_and(|office| office.seated && office.patients.in_consultation())
        {
            game.injection.open();
            game.injection.docked = true;
            game.injection.set_chamber(2.8);
            if let Some(office) = &mut game.office {
                office.debug_dock_injection();
            }
        }
        if matches!(
            options.tour.as_deref(),
            Some("palpation" | "stethoscope" | "highlight")
        ) && !game.has_active_dialogue()
            && game
                .office
                .as_ref()
                .is_some_and(|office| office.seated && office.patients.in_consultation())
            && let Some(office) = game.office.as_ref()
        {
            use crate::examination::ExamMode;
            game.examination.mode = match options.tour.as_deref() {
                Some("palpation") => ExamMode::Palpation,
                Some("stethoscope") => ExamMode::Stethoscope,
                _ => ExamMode::Dialogue,
            };
            let chest = if options.tour.as_deref() == Some("stethoscope") {
                office
                    .patients
                    .actor()
                    .and_then(|actor| {
                        Some(
                            actor.chest_center()?
                                + glam::Quat::from_rotation_y(actor.yaw) * Vec3::Z * 0.19,
                        )
                    })
                    .unwrap_or(Vec3::new(-0.853, 1.2, -2.485))
            } else {
                Vec3::new(-0.853, 1.2, -2.485)
            };
            let aspect = width as f32 / height as f32;
            let clip = office.camera.view_projection(aspect) * chest.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            input.mouse_position = Some(Vec2::new(
                (ndc.x * 0.5 + 0.5) * width as f32,
                (0.5 - ndc.y * 0.5) * height as f32,
            ));
            if matches!(options.tour.as_deref(), Some("palpation" | "stethoscope")) {
                input.left = true;
            }
        }
        let keep_paper = options.tour.as_deref() == Some("paper")
            && game
                .dialogue
                .session_id()
                .is_some_and(|id| id.ends_with("_report"));
        if (options.auto_dialogue || options.auto_play || options.tour.is_some())
            && game.has_active_dialogue()
            && !keep_paper
        {
            use crate::dialogue::runtime::DialoguePhase;
            match game.dialogue.phase() {
                DialoguePhase::Typing | DialoguePhase::Continue => {
                    input.pressed.insert(winit::keyboard::KeyCode::Space);
                }
                DialoguePhase::Choices => {
                    // Many lines have a single explicit Continue choice.
                    // Do not get stuck on them when selecting a later response.
                    let index = options
                        .choice
                        .filter(|&i| i < game.dialogue.choices().len() && i < 9)
                        .unwrap_or(0);
                    let key = match index {
                        0 => winit::keyboard::KeyCode::Digit1,
                        1 => winit::keyboard::KeyCode::Digit2,
                        2 => winit::keyboard::KeyCode::Digit3,
                        3 => winit::keyboard::KeyCode::Digit4,
                        4 => winit::keyboard::KeyCode::Digit5,
                        5 => winit::keyboard::KeyCode::Digit6,
                        6 => winit::keyboard::KeyCode::Digit7,
                        7 => winit::keyboard::KeyCode::Digit8,
                        _ => winit::keyboard::KeyCode::Digit9,
                    };
                    input.pressed.insert(key);
                }
                DialoguePhase::Closed => {}
            }
        }
        game.update(dt, &input);
        input.clear_frame();
    }

    let instance = astrae_render::platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false))?;
    let format = Capture::FORMAT;
    let capture = Capture::try_new(&gpu, width, height)?;
    let mut renderer = PbrRenderer::new(&gpu, format, width, height);
    crate::setup_environment(&mut renderer, &gpu, root);
    let view = &capture.view;

    let context = egui::Context::default();
    crate::ui::setup_fonts(&context, root);
    context.set_visuals(egui::Visuals::dark());
    let mut ui = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());

    let mut objects = Vec::new();
    let temporal = game
        .prepare_frame(width as f32 / height as f32, &mut objects)
        .is_some_and(|frame| frame.post.anti_aliasing == AntiAliasing::Taa);
    drop(objects);
    let warmup = if temporal { 8 } else { 0 };
    let motion_tour = options.tour.as_deref() == Some("taa_motion");
    let start_position = game.office.as_ref().map(|office| office.player.position);
    if motion_tour || warmup > 0 {
        let frames = if motion_tour { 12 } else { warmup };
        for frame in 0..frames {
            if motion_tour {
                let mut motion = Input {
                    screen_size: input.screen_size,
                    middle: true,
                    mouse_delta: Vec2::new(5.0, 0.0),
                    ..Input::default()
                };
                if frame == 0
                    && let Some(location) = &game.location
                {
                    let aspect = width as f32 / height as f32;
                    let clip = location.camera.view_projection(aspect)
                        * Vec3::new(-2.5, 0.0, -0.7).extend(1.0);
                    let ndc = clip.truncate() / clip.w;
                    motion.mouse_position = Some(Vec2::new(
                        (ndc.x * 0.5 + 0.5) * width as f32,
                        (0.5 - ndc.y * 0.5) * height as f32,
                    ));
                    motion.left_clicked = true;
                }
                game.update(dt, &motion);
            }
            if temporal {
                let mut encoder = gpu.encoder();
                render_game_frame(
                    &game,
                    &gpu,
                    &mut renderer,
                    &mut encoder,
                    view,
                    [width, height],
                )?;
                gpu.queue.submit([encoder.finish()]);
            }
        }
    }
    if motion_tour {
        let position = game.office.as_ref().map(|office| office.player.position);
        anyhow::ensure!(
            start_position
                .zip(position)
                .is_some_and(|(start, end)| end.distance(start) > 0.01),
            "the temporal demo did not start the corridor walk"
        );
    }
    let make_input = |time| egui::RawInput {
        time: Some(time),
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::Vec2::new(width as f32, height as f32),
        )),
        ..Default::default()
    };
    // egui regions learn their size on their first frame. Run one warm-up
    // pass and keep its texture uploads so one-shot captures match the window.
    {
        let mut warm_ui = UiActions::default();
        let mut warm_dialogue = Vec::new();
        let warm = context.run_ui(make_input(0.0), |root_ui| {
            game.ui(root_ui.ctx(), &mut warm_ui, &mut warm_dialogue);
        });
        for (id, delta) in &warm.textures_delta.set {
            ui.update_texture(&gpu.device, &gpu.queue, *id, delta);
        }
        for id in &warm.textures_delta.free {
            ui.free_texture(id);
        }
    }
    let size = [width, height];
    // The window has already drawn the HUD during the simulated walk.
    // Let egui complete its area fade before taking a single still.
    let mut ui_time = f64::from(options.run_seconds).max(0.25);
    let mut draw = |game: &mut Game| -> Result<()> {
        let mut encoder = gpu.encoder();
        render_game_frame(game, &gpu, &mut renderer, &mut encoder, view, size)?;
        let raw_input = make_input(ui_time);
        ui_time += f64::from(dt);
        let mut ui_actions = UiActions::default();
        let mut dialogue_actions = Vec::new();
        let output = context.run_ui(raw_input, |root_ui| {
            game.ui(root_ui.ctx(), &mut ui_actions, &mut dialogue_actions);
        });
        game.handle_ui_actions(&ui_actions, &mut dialogue_actions);
        let shapes = output.shapes;
        let textures_delta = output.textures_delta;
        let pixels_per_point = output.pixels_per_point;
        let jobs = context.tessellate(shapes, pixels_per_point);
        for (id, delta) in &textures_delta.set {
            ui.update_texture(&gpu.device, &gpu.queue, *id, delta);
        }
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point,
        };
        let command_buffers =
            ui.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Game UI"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    ..Default::default()
                })
                .forget_lifetime();
            ui.render(&mut pass, &jobs, &screen);
        }
        let submission = gpu
            .queue
            .submit(command_buffers.into_iter().chain([encoder.finish()]));
        for id in &textures_delta.free {
            ui.free_texture(id);
        }
        // Serialise frames so the measurement includes all GPU work, without vsync.
        gpu.wait(Some(submission))
    };
    if let Some(count) = options.benchmark {
        let mut timings = Vec::with_capacity(count);
        let mut updates = Vec::with_capacity(count);
        const WARMUP: usize = 12;
        for frame in 0..WARMUP + count {
            let start = Instant::now();
            game.update(dt, &input);
            let update = start.elapsed();
            draw(&mut game)?;
            if let Some(error) = game.last_error() {
                anyhow::bail!("{error}");
            }
            if frame >= WARMUP {
                timings.push(start.elapsed().as_secs_f64() * 1000.0);
                updates.push(update.as_secs_f64() * 1000.0);
            }
        }
        timings.sort_unstable_by(f64::total_cmp);
        updates.sort_unstable_by(f64::total_cmp);
        let p95 = (count * 95).div_ceil(100) - 1;
        println!(
            "benchmark {:?} {}x{} frames={} update_p50_ms={:.3} frame_p50_ms={:.3} frame_p95_ms={:.3} frame_max_ms={:.3} fps={:.1}",
            game.room,
            width,
            height,
            count,
            updates[count / 2],
            timings[count / 2],
            timings[p95],
            timings[count - 1],
            1000.0 * count as f64 / timings.iter().sum::<f64>(),
        );
    } else {
        draw(&mut game)?;
    }
    if let Some(path) = path {
        let mut encoder = gpu.encoder();
        capture.copy(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        let rgba = capture.rgba(&gpu)?;
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        image::save_buffer(path, &rgba, width, height, image::ExtendedColorType::Rgba8)?;
        println!("saved {} ({}x{})", path.display(), width, height);
    }
    Ok(())
}
