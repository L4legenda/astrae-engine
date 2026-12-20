//! Windowed game loop: winit input, egui UI and the PBR scene pass.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use astrae_platform::WindowSurface;
use astrae_render::{Gpu, PbrFrame, PbrRenderer};
use glam::Vec2;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{Fullscreen, Window};

use crate::game::{Game, Input, Screen, UiActions};
use crate::preview::Preview;

mod output;
#[cfg(test)]
mod render_tests;
pub(crate) use output::SceneOutput;
use output::{Loading, WindowBenchmark};

pub fn run(
    root: PathBuf,
    scene: Option<PathBuf>,
    start_game: bool,
    dialogue: Option<String>,
    benchmark: Option<(usize, bool)>,
) -> Result<()> {
    if let Some(path) = scene.as_deref() {
        let document = crate::editor_snapshot::read_source(path, &root)?;
        if crate::rooms::Room::from_scene(&document, path).is_none() {
            anyhow::ensure!(
                benchmark.is_none(),
                "Window benchmark requires a clinic room"
            );
            return run_preview(Preview::level(&root, path)?);
        }
    }
    let benchmark = benchmark.map(|(frames, auto)| WindowBenchmark::new(frames, auto));
    let game = if benchmark.is_some() {
        Game::silent(root)
    } else {
        Game::new(root)
    };
    let mut game = game.with_start(scene, dialogue);
    if start_game || benchmark.is_some() {
        game.begin_async_load();
    }
    run_window(game, None, benchmark)
}

pub fn run_preview(preview: Preview) -> Result<()> {
    run_window(Game::silent(PathBuf::new()), Some(preview), None)
}

fn run_window(
    game: Game,
    preview: Option<Preview>,
    benchmark: Option<WindowBenchmark>,
) -> Result<()> {
    let mut app = WindowApp {
        preview,
        benchmark,
        loading: game.load_progress().map(|_| Loading::default()),
        game,
        display: None,
        input: Input::default(),
        clicks: Clicks::default(),
        last_frame: Instant::now(),
        next_redraw: Instant::now(),
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct Display {
    window: Arc<Window>,
    surface: WindowSurface,
    renderer: PbrRenderer,
    output: SceneOutput,
    title_room: Option<crate::rooms::Room>,
    active: bool,
    occluded: bool,
    context: egui::Context,
    input: egui_winit::State,
    ui: egui_wgpu::Renderer,
}

impl Display {
    fn new(events: &ActiveEventLoop, root: &Path, preview: Option<&Preview>) -> Result<Self> {
        let title = preview.map_or("Clinic of Desires — Astrae", Preview::title);
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title(title)
                    .with_inner_size(LogicalSize::new(1280, 720)),
            )?,
        );
        let size = window.inner_size();
        let surface = WindowSurface::new(window.clone(), true)?;
        let mut output = SceneOutput::default();
        output.resize(
            &surface.gpu,
            surface.config.format,
            [surface.config.width, surface.config.height],
            window.scale_factor(),
            preview.is_some(),
        );
        let mut renderer = PbrRenderer::new(
            &surface.gpu,
            surface.config.format,
            output.size[0],
            output.size[1],
        );
        if preview.is_none() {
            crate::setup_environment(&mut renderer, &surface.gpu, root);
        }
        let context = egui::Context::default();
        crate::ui::setup_fonts(&context, root);
        context.set_visuals(egui::Visuals::dark());
        let input = egui_winit::State::new(
            context.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            None,
            Some(surface.gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let ui = egui_wgpu::Renderer::new(
            &surface.gpu.device,
            surface.config.format,
            Default::default(),
        );
        Ok(Self {
            window,
            surface,
            renderer,
            output,
            title_room: None,
            active: size.width != 0 && size.height != 0,
            occluded: false,
            context,
            input,
            ui,
        })
    }

    fn resize(&mut self, width: u32, height: u32, preview: bool) {
        self.surface.resize(width, height);
        let config = &self.surface.config;
        self.output.resize(
            &self.surface.gpu,
            config.format,
            [config.width, config.height],
            self.window.scale_factor(),
            preview,
        );
        let [width, height] = self.output.size;
        self.renderer.resize(&self.surface.gpu, width, height);
        self.window.request_redraw();
    }
}

struct WindowApp {
    game: Game,
    benchmark: Option<WindowBenchmark>,
    loading: Option<Loading>,
    preview: Option<Preview>,
    display: Option<Display>,
    input: Input,
    clicks: Clicks,
    last_frame: Instant,
    next_redraw: Instant,
    error: Option<anyhow::Error>,
}

#[derive(Default)]
struct Clicks {
    left: Option<Vec2>,
    right: Option<Vec2>,
}

impl Clicks {
    fn moved(&mut self, position: Vec2) {
        for start in [&mut self.left, &mut self.right] {
            if start.is_some_and(|point| point.distance_squared(position) > 6.0 * 6.0) {
                *start = None;
            }
        }
    }
}

impl ApplicationHandler for WindowApp {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.display.is_none() {
            match Display::new(events, &self.game.root, self.preview.as_ref()) {
                Ok(display) => {
                    self.input.screen_size = Vec2::new(
                        display.surface.config.width as f32,
                        display.surface.config.height as f32,
                    ) / display.window.scale_factor() as f32;
                    display.window.request_redraw();
                    self.display = Some(display);
                }
                Err(error) => {
                    self.error = Some(error);
                    events.exit();
                }
            }
        }
        self.last_frame = Instant::now();
        self.next_redraw = self.last_frame;
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let mut flow = ControlFlow::Wait;
        if let Some(display) = &self.display
            && display.active
            && !display.occluded
        {
            let now = Instant::now();
            if self.next_redraw <= now {
                display.window.request_redraw();
                // Some backends dispatch RedrawRequested *after* about_to_wait.
                // Keep a wake-up even if no mouse or keyboard events arrive.
                flow = ControlFlow::WaitUntil(now + Duration::from_millis(33));
            } else {
                flow = ControlFlow::WaitUntil(self.next_redraw);
            }
        }
        events.set_control_flow(flow);
    }

    fn window_event(
        &mut self,
        events: &ActiveEventLoop,
        id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        if matches!(event, WindowEvent::RedrawRequested) {
            let Some(mut display) = self.display.take() else {
                return;
            };
            if display.active && !display.occluded {
                let now = Instant::now();
                let seconds = (now - self.last_frame).as_secs_f32().min(0.1);
                self.last_frame = now;
                match self.frame(&mut display, events, seconds) {
                    Ok(presented) => {
                        // A surface timeout may skip the update. Keep clicks and
                        // one-shot key presses until a frame actually handles them.
                        if presented {
                            self.input.clear_frame();
                        }
                        // Menu and loading animations need fewer frames than play.
                        // Also back off when the surface has no drawable to present.
                        let interval = if display.surface.occluded() {
                            Duration::from_millis(250)
                        } else if !presented
                            || self.loading.is_some()
                            || (self.preview.is_none() && self.game.screen == Screen::Menu)
                        {
                            Duration::from_millis(33)
                        } else {
                            Duration::ZERO
                        };
                        self.next_redraw = now + interval;
                        if !interval.is_zero() {
                            events.set_control_flow(ControlFlow::WaitUntil(self.next_redraw));
                        }
                    }
                    Err(error) => {
                        self.error = Some(error);
                        events.exit();
                    }
                }
            }
            self.display = Some(display);
            return;
        }
        let Some(display) = self
            .display
            .as_mut()
            .filter(|display| display.window.id() == id)
        else {
            return;
        };
        let response = display.input.on_window_event(&display.window, &event);
        if response.repaint && !display.occluded {
            display.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    display.active = false;
                    return;
                }
                display.active = true;
                self.input.screen_size = Vec2::new(size.width as f32, size.height as f32)
                    / display.window.scale_factor() as f32;
                display.resize(size.width, size.height, self.preview.is_some());
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let size = display.window.inner_size();
                if size.width > 0 && size.height > 0 {
                    self.input.screen_size =
                        Vec2::new(size.width as f32, size.height as f32) / scale_factor as f32;
                    display.resize(size.width, size.height, self.preview.is_some());
                }
            }
            WindowEvent::Occluded(occluded) => {
                if occluded && self.benchmark.is_some() {
                    self.error = Some(anyhow::anyhow!(
                        "Window benchmark interrupted by window occlusion. Use --benchmark for offscreen rendering."
                    ));
                    events.exit();
                    return;
                }
                display.occluded = occluded;
                if occluded {
                    self.game.examination.stop_listening();
                    self.clicks = Clicks::default();
                    self.input = Input {
                        screen_size: self.input.screen_size,
                        ..Input::default()
                    };
                } else {
                    self.last_frame = Instant::now();
                    self.next_redraw = self.last_frame;
                    display.window.request_redraw();
                }
            }
            WindowEvent::Focused(false) => {
                self.game.examination.stop_listening();
                self.clicks = Clicks::default();
                self.input.keys.clear();
                self.input.left = false;
                self.input.middle = false;
                self.input.right = false;
                self.input.mouse_position = None;
                self.input.clear_frame();
            }
            WindowEvent::CursorLeft { .. } => {
                self.clicks = Clicks::default();
                self.input.mouse_position = None;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if event.state.is_pressed() {
                        if !event.repeat {
                            self.input.pressed.insert(key);
                        }
                        self.input.keys.insert(key);
                    } else {
                        self.input.keys.remove(&key);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let next = Vec2::new(position.x as f32, position.y as f32)
                    / display.window.scale_factor() as f32;
                self.clicks.moved(next);
                if let Some(previous) = self.input.mouse_position {
                    self.input.mouse_delta += next - previous;
                }
                self.input.mouse_position = Some(next);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let world_pointer = self.input.mouse_position.filter(|_| {
                    !response.consumed
                        && self.game.screen == Screen::Office
                        && !self.game.has_active_dialogue()
                        && !self.game.handbook.is_visible()
                        && !self.game.injection.is_open()
                });
                match button {
                    MouseButton::Left => {
                        self.input.left = state == ElementState::Pressed && !response.consumed;
                        if state == ElementState::Pressed {
                            self.input.left_pressed =
                                !response.consumed || self.game.has_active_dialogue();
                            self.clicks.left = world_pointer;
                            self.clicks.right = None;
                        } else {
                            self.input.left_clicked =
                                self.clicks.left.take().is_some() && world_pointer.is_some();
                        }
                    }
                    MouseButton::Right => {
                        self.input.right = state == ElementState::Pressed;
                        if state == ElementState::Pressed {
                            self.input.right_pressed = world_pointer.is_some();
                            self.clicks.right = world_pointer.filter(|_| !self.input.left);
                        } else {
                            self.input.right_clicked =
                                self.clicks.right.take().is_some() && world_pointer.is_some();
                        }
                    }
                    MouseButton::Middle => {
                        self.input.middle = state == ElementState::Pressed;
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.input.wheel += y,
                MouseScrollDelta::PixelDelta(position) => {
                    self.input.wheel_pixels += position.y as f32
                }
            },
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _: &ActiveEventLoop,
        _: winit::event::DeviceId,
        _event: DeviceEvent,
    ) {
    }
}

impl WindowApp {
    fn frame(&mut self, display: &mut Display, events: &ActiveEventLoop, dt: f32) -> Result<bool> {
        let size = [display.surface.config.width, display.surface.config.height];
        let was_hidden = display.surface.occluded();
        let Some(surface_frame) = display.surface.acquire()? else {
            let hidden = display.surface.occluded();
            if let Some(bench) = &mut self.benchmark {
                bench.missed(hidden)?;
            }
            if hidden {
                self.game.examination.stop_listening();
                self.clicks = Clicks::default();
                self.input = Input {
                    screen_size: self.input.screen_size,
                    ..Input::default()
                };
            }
            return Ok(false);
        };
        if let Some(bench) = &mut self.benchmark {
            bench.acquired();
        }
        let dt = if was_hidden { 0.0 } else { dt };
        if let Some(preview) = &mut self.preview {
            if self.input.pressed(winit::keyboard::KeyCode::Escape) {
                events.exit();
                return Ok(false);
            }
            preview.update(dt, &self.input);
            let frame = surface_frame;
            let surface = &display.surface;
            let view = frame.texture.texture.create_view(&Default::default());
            let mut encoder = surface.gpu.encoder();
            preview.render(
                &surface.gpu,
                &mut display.renderer,
                &mut encoder,
                &view,
                [surface.config.width, surface.config.height],
            )?;
            surface.gpu.queue.submit([encoder.finish()]);
            display.window.pre_present_notify();
            surface.gpu.queue.present(frame.texture);
            if frame.suboptimal {
                display.surface.reconfigure();
            }
            return Ok(true);
        }
        if self
            .benchmark
            .as_ref()
            .is_some_and(|bench| bench.auto_dialogue)
            && self.game.has_active_dialogue()
        {
            crate::headless::advance_dialogue(&self.game, &mut self.input, None);
        }
        let warm = advance_game(&mut self.game, &mut self.loading, &self.input, dt);
        if self.benchmark.is_some()
            && let Some(error) = self.game.last_error()
        {
            anyhow::bail!("Window benchmark failed: {error}");
        }
        if self.game.exit_requested {
            events.exit();
            return Ok(false);
        }
        let raw_input = display.input.take_egui_input(&display.window);
        let mut ui_actions = UiActions::default();
        let mut dialogue_actions = Vec::new();
        let mut output = display.context.run_ui(raw_input, |ui| {
            if let Some(loading) = &self.loading {
                crate::game::draw_loading(ui.ctx(), loading.percent());
            } else {
                self.game
                    .ui(ui.ctx(), &mut ui_actions, &mut dialogue_actions);
            }
        });
        if self.loading.is_none()
            && output.platform_output.cursor_icon == egui::CursorIcon::Default
            && self.game.wants_pointer_cursor()
        {
            output.platform_output.cursor_icon = egui::CursorIcon::PointingHand;
        }
        display
            .input
            .handle_platform_output(&display.window, output.platform_output);
        let retired = crate::ui::upload_textures(
            &mut display.ui,
            &display.surface.gpu,
            output.textures_delta,
        );
        if let Some(fullscreen) = ui_actions.set_fullscreen {
            self.game.fullscreen = fullscreen;
            if fullscreen {
                display
                    .window
                    .set_fullscreen(Some(Fullscreen::Borderless(None)));
            } else {
                display.window.set_fullscreen(None);
            }
        }
        if ui_actions.exit {
            events.exit();
            return Ok(false);
        }
        self.game
            .handle_ui_actions(&ui_actions, &mut dialogue_actions);
        if self.game.exit_requested {
            events.exit();
            return Ok(false);
        }

        let texture = surface_frame.texture;
        let view = texture.texture.create_view(&Default::default());
        let mut encoder = display.surface.gpu.encoder();

        // Upload models, textures and the first depth maps behind the overlay.
        // Retain that warm frame in the renderer, then let the loading UI draw alone.
        let mut detail = None;
        if self.loading.is_none() || warm {
            detail = render_game_frame(
                &self.game,
                &display.surface.gpu,
                &mut display.renderer,
                &mut encoder,
                &view,
                &display.output,
            )?;
            if let Some(loading) = &mut self.loading {
                loading.warmed = true;
            }
        }

        let pixels_per_point = output.pixels_per_point;
        let shapes = output.shapes;
        let jobs = display.context.tessellate(shapes, pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point,
        };
        let command_buffers = display.ui.update_buffers(
            &display.surface.gpu.device,
            &display.surface.gpu.queue,
            &mut encoder,
            &jobs,
            &screen,
        );
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Game UI"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: if self.loading.is_some() {
                                wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                            } else {
                                wgpu::LoadOp::Load
                            },
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    ..Default::default()
                })
                .forget_lifetime();
            display.ui.render(&mut pass, &jobs, &screen);
        }
        display
            .surface
            .gpu
            .queue
            .submit(command_buffers.into_iter().chain([encoder.finish()]));
        display.window.pre_present_notify();
        display.surface.gpu.queue.present(texture);
        if self.game.screen == Screen::Office
            && self.loading.is_none()
            && let Some(benchmark) = &mut self.benchmark
            && benchmark.ready(&self.game)?
            && benchmark.presented(size, display.output.size, detail.is_some())
        {
            events.exit();
        }
        let room = (self.game.screen != Screen::Menu).then_some(self.game.room);
        if room != display.title_room {
            display.title_room = room;
            match room {
                None => display.window.set_title("Clinic of Desires — Astrae"),
                Some(room) => display
                    .window
                    .set_title(&format!("Clinic of Desires · {}", room.title())),
            }
        }
        if surface_frame.suboptimal {
            display.surface.reconfigure();
        }
        for id in retired {
            display.ui.free_texture(&id);
        }
        Ok(true)
    }
}

/// Advance the game only outside a transition, or to poll a running loader.
/// Return true exactly when a newly loaded scene needs its first GPU upload.
fn advance_game(game: &mut Game, loading: &mut Option<Loading>, input: &Input, dt: f32) -> bool {
    let previous = game.room;
    if loading.is_none() || game.load_progress().is_some() {
        game.update(dt, input);
    }
    let progress = game.load_progress();
    if progress.is_some() || game.room != previous {
        loading.get_or_insert_default();
    }
    if game.last_error().is_some()
        || loading
            .as_mut()
            .is_some_and(|loading| loading.advance(dt, progress))
    {
        *loading = None;
    }
    loading
        .as_ref()
        .is_some_and(|load| !load.warmed && progress.is_none())
}

pub(crate) fn render_game_frame(
    game: &Game,
    gpu: &Gpu,
    renderer: &mut PbrRenderer,
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    output: &SceneOutput,
) -> Result<Option<[u32; 4]>> {
    let [width, height] = output.size;
    let mut objects = Vec::new();
    let aspect = view.texture().width() as f32 / view.texture().height() as f32;
    if let Some(info) = game.prepare_frame(aspect, &mut objects) {
        renderer.use_environment_maps(gpu, info.environment_maps.as_ref());
        let viewport = [width as f32, height as f32];
        let mut post = info.post;
        post.reveal = game
            .arrival
            .as_ref()
            .map(|arrival| arrival.reveal(info.player_objects.clone()));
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
            post,
            environment: info.environment,
        };
        render_scene(
            renderer,
            gpu,
            &game.assets,
            encoder,
            output.view.as_ref().unwrap_or(view),
            pbr,
            info.reflection,
        )?;
        if output.view.is_some() {
            output.composite(gpu, encoder, view);
            return Ok(renderer.render_detail_into(
                gpu,
                &game.assets,
                encoder,
                view,
                &pbr,
                info.player_objects,
            ));
        }
    } else {
        renderer.reset_temporal_history();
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

    Ok(None)
}

pub(super) fn render_scene(
    renderer: &mut PbrRenderer,
    gpu: &Gpu,
    assets: &astrae_assets::Assets,
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pbr: PbrFrame<'_>,
    reflection: Option<crate::game::ReflectionInfo>,
) -> Result<()> {
    if let Some(reflection) = reflection {
        let reflected = PbrFrame {
            view_projection: reflection.view_projection,
            camera_position: reflection.camera_position,
            clear: wgpu::Color {
                r: 0.147,
                g: 0.187,
                b: 0.196,
                a: 1.0,
            },
            clip_plane: reflection.clip_plane,
            ..pbr
        };
        renderer.render_with_reflection(gpu, assets, encoder, view, &pbr, &reflected)
    } else {
        renderer.render_into(gpu, assets, encoder, view, &pbr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_clicks_start_a_single_load_and_deliver_the_intro_after_the_overlay() {
        use egui::{Event, PointerButton, Pos2, Rect};
        let root = crate::test_assets_root();
        let context = egui::Context::default();
        crate::ui::setup_fonts(&context, &root);
        let mut game = Game::silent(root);
        let click = |game: &mut Game, y| {
            let pos = Pos2::new(640.0, y);
            let mut requested_screen = None;
            for press in [None, None, Some(true), Some(false)] {
                let mut raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_max(Pos2::ZERO, Pos2::new(1280.0, 720.0))),
                    ..Default::default()
                };
                raw.events.push(Event::PointerMoved(pos));
                if let Some(pressed) = press {
                    raw.events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    });
                }
                let mut actions = UiActions::default();
                let mut dialogue = Vec::new();
                context
                    .run_ui(raw, |ui| game.ui(ui.ctx(), &mut actions, &mut dialogue))
                    .drop_without_applying_deltas();
                if actions.set_fullscreen.is_some() {
                    requested_screen = actions.set_fullscreen;
                }
                game.handle_ui_actions(&actions, &mut dialogue);
            }
            requested_screen
        };
        click(&mut game, 360.0);
        assert!(game.settings_open);
        assert_eq!(click(&mut game, 294.0), Some(true));
        click(&mut game, 360.0);
        assert!(!game.sound_on);
        click(&mut game, 426.0);
        assert!(!game.settings_open);
        click(&mut game, 294.0);
        assert_eq!(game.load_progress(), Some(0.0));
        let input = Input {
            screen_size: Vec2::new(1280.0, 720.0),
            ..Default::default()
        };
        let mut loading = None;
        let mut warms = 0;
        let mut prev = 0;
        let mut full = 0;
        for _ in 0..2500 {
            let warm = advance_game(&mut game, &mut loading, &input, 1.0 / 30.0);
            assert!(game.last_error().is_none(), "{:?}", game.last_error());
            let Some(state) = &mut loading else { break };
            assert!(state.percent() >= prev && state.percent() <= prev + 2);
            prev = state.percent();
            if prev == 100 {
                full += 1;
            }
            assert!(!game.has_active_dialogue());
            if warm {
                assert!(game.office.is_some());
                state.warmed = true;
                warms += 1;
            }
            if game.load_progress().is_some() {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        assert!(loading.is_none());
        assert_eq!(warms, 1);
        assert!(full >= 7);
        assert_eq!(game.arrival.as_ref().unwrap().reveal(0..1).progress, 0.0);
        for _ in 0..150 {
            advance_game(&mut game, &mut loading, &input, 1.0 / 60.0);
        }
        assert_eq!(game.dialogue.session_id(), Some("intro"));
    }

    #[test]
    fn only_the_examination_sidebar_captures_pointer_input() {
        use egui::{Event, Pos2, Rect};
        let root = crate::test_assets_root();
        let context = egui::Context::default();
        crate::ui::setup_fonts(&context, &root);
        let mut examination = crate::examination::Examination::new();
        let mut hud = crate::hud::HudState::new(root.clone());
        let mut draw = |point: Pos2| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                events: vec![Event::PointerMoved(point)],
                ..Default::default()
            };
            context
                .run_ui(input, |ui| {
                    hud.update(1.0 / 60.0, 20, 5000, false);
                    hud.show(ui.ctx(), false, 3, 1.0);
                    examination.show(ui.ctx(), &root, true);
                })
                .drop_without_applying_deltas();
            context.egui_wants_pointer_input()
        };
        let center = Pos2::new(640.0, 360.0);
        draw(center);
        assert!(!draw(center));
        assert!(draw(Pos2::new(1240.0, 360.0)));
        assert!(!draw(center));
    }

    #[test]
    fn dragging_back_to_the_start_does_not_accidentally_click() {
        let mut clicks = Clicks {
            left: Some(Vec2::ZERO),
            right: Some(Vec2::new(1.0, 0.0)),
        };
        clicks.moved(Vec2::new(6.0, 0.0));
        assert!(clicks.left.is_some());
        clicks.moved(Vec2::new(6.5, 0.0));
        assert!(clicks.left.is_none() && clicks.right.is_some());
        clicks.moved(Vec2::new(8.0, 0.0));
        clicks.moved(Vec2::ZERO);
        assert!(clicks.left.is_none() && clicks.right.is_none());
    }
}
