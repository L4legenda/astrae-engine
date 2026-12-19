//! Offscreen game frame capture for checks and screenshots: runs the real
//! game/UI update loop and renders the same scene + egui passes as the window.

use std::path::Path;

use anyhow::{Context, Result};
use astrae_render::{AntiAliasing, Gpu, PbrFrame, PbrRenderer};
use glam::{Vec2, Vec3};

use crate::game::{Game, Input, UiActions};

pub struct GameShotOptions {
    pub scene: Option<std::path::PathBuf>,
    pub start_game: bool,
    pub run_seconds: f32,
    pub auto_dialogue: bool,
    pub choice: Option<usize>,
    pub auto_play: bool,
    pub tour: Option<String>,
    pub width: u32,
    pub height: u32,
}

pub fn screenshot(root: &Path, options: &GameShotOptions, path: &Path) -> Result<()> {
    let width = options.width.max(1);
    let height = options.height.max(1);
    let mut game = Game::silent(root).with_office_scene(options.scene.clone());
    if options.start_game {
        game.start_game()?;
    }
    if let Some(tour) = &options.tour {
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
    let mut input = Input::default();
    input.screen_size = Vec2::new(width as f32, height as f32);
    let dt = 1.0 / 60.0;
    let steps = (options.run_seconds / dt).ceil() as usize;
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
            input.left_pressed = true;
            marker_clicked = true;
        }
        if options.auto_play && now - last_logged >= 1.0 {
            last_logged = now;
            if let Some(office) = &game.office {
                eprintln!(
                    "t={now:.1}s dialogue={:?} phase={} seated={} patient={} phase={} complete={} earnings={} stress={}% err={:?}",
                    game.dialogue.session_id(),
                    format!("{:?}", game.dialogue.phase()),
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
            let chest = Vec3::new(-0.853, 1.2, -2.485);
            let aspect = width as f32 / height as f32;
            let clip = office.camera.view_projection(aspect) * chest.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            input.mouse_position = Some(Vec2::new(
                (ndc.x * 0.5 + 0.5) * width as f32,
                (0.5 - ndc.y * 0.5) * height as f32,
            ));
            if options.tour.as_deref() == Some("palpation") {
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
                    let index = options.choice.unwrap_or(0).min(8);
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
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = PbrRenderer::new(&gpu, format, width, height);
    crate::setup_environment(&mut renderer, &gpu, root);
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Game screenshot target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());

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
                let mut motion = Input::default();
                motion.screen_size = input.screen_size;
                motion.middle = true;
                motion.mouse_delta = Vec2::new(5.0, 0.0);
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
                    motion.left_pressed = true;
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
                    &view,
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
    let mut encoder = gpu.encoder();
    render_game_frame(
        &game,
        &gpu,
        &mut renderer,
        &mut encoder,
        &view,
        [width, height],
    )?;

    let make_input = || egui::RawInput {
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
        let warm = context.run(make_input(), |ctx| {
            game.ui(ctx, &mut warm_ui, &mut warm_dialogue);
        });
        for (id, delta) in &warm.textures_delta.set {
            ui.update_texture(&gpu.device, &gpu.queue, *id, delta);
        }
        for id in &warm.textures_delta.free {
            ui.free_texture(id);
        }
    }
    let raw_input = make_input();
    let mut ui_actions = UiActions::default();
    let mut dialogue_actions = Vec::new();
    let output = context.run(raw_input, |ctx| {
        game.ui(ctx, &mut ui_actions, &mut dialogue_actions);
    });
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
    let command_buffers = ui.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Game UI"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
    let padded = (width * 4).div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Game screenshot readback"),
        size: (padded * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue
        .submit(command_buffers.into_iter().chain([encoder.finish()]));
    for id in &textures_delta.free {
        ui.free_texture(id);
    }
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = send.send(result);
    });
    gpu.wait(None)?;
    receive.recv().context("missing screenshot map result")??;
    let data = slice.get_mapped_range();
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for row in data.chunks_exact(padded as usize) {
        rgba.extend_from_slice(&row[..width as usize * 4]);
    }
    drop(data);
    buffer.unmap();
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    image::save_buffer(path, &rgba, width, height, image::ExtendedColorType::Rgba8)?;
    println!("saved {} ({}x{})", path.display(), width, height);
    let _ = game;
    Ok(())
}

fn render_game_frame(
    game: &Game,
    gpu: &Gpu,
    renderer: &mut PbrRenderer,
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    [width, height]: [u32; 2],
) -> Result<()> {
    let mut objects = Vec::new();
    if let Some(info) = game.prepare_frame(width as f32 / height as f32, &mut objects) {
        renderer.use_environment_maps(gpu, info.environment_maps.as_ref());
        let viewport = [width as f32, height as f32];
        if let Some(reflection) = &info.reflection {
            let reflected_objects: Vec<_> = objects
                .iter()
                .filter(|object| !object.mirror)
                .copied()
                .collect();
            let reflection_frame = PbrFrame {
                view_projection: reflection.view_projection,
                camera_position: reflection.camera_position,
                ambient: info.ambient,
                clear: info.clear,
                lights: &info.lights,
                objects: &reflected_objects,
                viewport,
                clip_plane: [1.0, 0.0, 0.0, -crate::game::MIRROR_GLASS_X],
                time: info.time,
                post: info.post,
                environment: info.environment,
            };
            renderer.render_reflection(
                gpu,
                &game.assets,
                encoder,
                &reflection_frame,
                [width, height],
            )?;
        }
        let pbr = PbrFrame {
            view_projection: info.view_projection,
            camera_position: info.camera_position,
            ambient: info.ambient,
            clear: info.clear,
            lights: &info.lights,
            objects: &objects,
            viewport,
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            time: info.time,
            post: info.post,
            environment: info.environment,
        };
        renderer.render_into(gpu, &game.assets, encoder, view, &pbr)?;
    } else {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Menu clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            ..Default::default()
        });
    }

    Ok(())
}
