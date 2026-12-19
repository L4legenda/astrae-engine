//! Windowed game loop: winit input, egui UI and the PBR scene pass.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use astrae_platform::WindowSurface;
use astrae_render::{PbrFrame, PbrRenderer};
use glam::Vec2;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{Fullscreen, Window};

use crate::game::{Game, Input, Screen, UiActions};

pub fn run(root: PathBuf, scene: Option<PathBuf>, start_game: bool) -> Result<()> {
    let mut game = Game::new(root).with_office_scene(scene);
    if start_game {
        game.begin_async_load();
    }
    run_window(game, None)
}

pub fn run_fabric() -> Result<()> {
    run_window(
        Game::silent(PathBuf::new()),
        Some(crate::fabric::Swatch::new(0.0)),
    )
}

fn run_window(game: Game, fabric: Option<crate::fabric::Swatch>) -> Result<()> {
    let mut app = WindowApp {
        fabric,
        game,
        display: None,
        input: Input::default(),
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
    active: bool,
    occluded: bool,
    context: egui::Context,
    input: egui_winit::State,
    ui: egui_wgpu::Renderer,
}

impl Display {
    fn new(events: &ActiveEventLoop, root: &Path, fabric: bool) -> Result<Self> {
        let title = if fabric {
            "Clinic of Desires · Cloth fabric"
        } else {
            "Clinic of Desires — Astrae"
        };
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title(title)
                    .with_inner_size(LogicalSize::new(1280, 720)),
            )?,
        );
        let size = window.inner_size();
        let surface = WindowSurface::new(window.clone(), true)?;
        let mut renderer = PbrRenderer::new(
            &surface.gpu,
            surface.config.format,
            surface.config.width,
            surface.config.height,
        );
        if !fabric {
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
            active: size.width != 0 && size.height != 0,
            occluded: false,
            context,
            input,
            ui,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.surface.resize(width, height);
        self.renderer.resize(&self.surface.gpu, width, height);
        self.window.request_redraw();
    }
}

struct WindowApp {
    game: Game,
    fabric: Option<crate::fabric::Swatch>,
    display: Option<Display>,
    input: Input,
    last_frame: Instant,
    next_redraw: Instant,
    error: Option<anyhow::Error>,
}

impl ApplicationHandler for WindowApp {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.display.is_none() {
            match Display::new(events, &self.game.root, self.fabric.is_some()) {
                Ok(display) => {
                    self.input.screen_size = Vec2::new(
                        display.surface.config.width as f32,
                        display.surface.config.height as f32,
                    );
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
            if self.next_redraw <= Instant::now() {
                display.window.request_redraw();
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
                        // Menu and loading animations need fewer frames than play.
                        // Also back off when the surface has no drawable to present.
                        let interval = if !presented
                            || (self.fabric.is_none() && self.game.screen == Screen::Menu)
                        {
                            Duration::from_millis(33)
                        } else {
                            Duration::ZERO
                        };
                        self.next_redraw = now + interval;
                    }
                    Err(error) => {
                        self.error = Some(error);
                        events.exit();
                    }
                }
                self.input.clear_frame();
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
                self.input.screen_size = Vec2::new(size.width as f32, size.height as f32);
                display.resize(size.width, size.height);
            }
            WindowEvent::Occluded(occluded) => {
                display.occluded = occluded;
                if !occluded {
                    self.last_frame = Instant::now();
                    self.next_redraw = self.last_frame;
                    display.window.request_redraw();
                }
            }
            WindowEvent::Focused(false) => {
                self.input.keys.clear();
                self.input.left = false;
                self.input.middle = false;
                self.input.right = false;
                self.input.mouse_position = None;
                self.input.clear_frame();
            }
            WindowEvent::CursorLeft { .. } => self.input.mouse_position = None,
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
                let next = Vec2::new(position.x as f32, position.y as f32);
                if let Some(previous) = self.input.mouse_position {
                    self.input.mouse_delta += next - previous;
                }
                self.input.mouse_position = Some(next);
            }
            WindowEvent::MouseInput { state, button, .. } => match button {
                MouseButton::Left => {
                    self.input.left = state == ElementState::Pressed;
                    if state == ElementState::Pressed {
                        self.input.left_pressed = true;
                    }
                }
                MouseButton::Right => {
                    self.input.right = state == ElementState::Pressed;
                    if state == ElementState::Pressed {
                        self.input.right_pressed = true;
                    }
                }
                MouseButton::Middle => {
                    self.input.middle = state == ElementState::Pressed;
                }
                _ => {}
            },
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
        if let Some(fabric) = &mut self.fabric {
            if self.input.pressed(winit::keyboard::KeyCode::Escape) {
                events.exit();
                return Ok(false);
            }
            fabric.time += dt;
            let Some(frame) = display.surface.acquire()? else {
                return Ok(false);
            };
            let surface = &display.surface;
            let view = frame.texture.texture.create_view(&Default::default());
            let mut encoder = surface.gpu.encoder();
            fabric.render(
                &surface.gpu,
                &mut display.renderer,
                &mut encoder,
                &view,
                [surface.config.width, surface.config.height],
            )?;
            surface.gpu.queue.submit([encoder.finish()]);
            display.window.pre_present_notify();
            frame.texture.present();
            if frame.suboptimal {
                display.surface.reconfigure();
            }
            return Ok(true);
        }
        self.game.update(dt, &self.input);
        if self.game.exit_requested {
            events.exit();
            return Ok(false);
        }
        let raw_input = display.input.take_egui_input(&display.window);
        let mut ui_actions = UiActions::default();
        let mut dialogue_actions = Vec::new();
        let mut output = display.context.run(raw_input, |ctx| {
            self.game.ui(ctx, &mut ui_actions, &mut dialogue_actions);
        });
        if output.platform_output.cursor_icon == egui::CursorIcon::Default
            && self.game.wants_pointer_cursor()
        {
            output.platform_output.cursor_icon = egui::CursorIcon::PointingHand;
        }
        display
            .input
            .handle_platform_output(&display.window, output.platform_output);
        for (id, delta) in &output.textures_delta.set {
            display.ui.update_texture(
                &display.surface.gpu.device,
                &display.surface.gpu.queue,
                *id,
                delta,
            );
        }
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

        let size = [display.surface.config.width, display.surface.config.height];
        if size[0] == 0 || size[1] == 0 {
            return Ok(false);
        }
        let aspect = size[0] as f32 / size[1] as f32;
        let Some(surface_frame) = display.surface.acquire()? else {
            return Ok(false);
        };
        let texture = surface_frame.texture;
        let view = texture.texture.create_view(&Default::default());
        let mut encoder = display.surface.gpu.encoder();

        let mut objects = Vec::new();
        if let Some(info) = self.game.prepare_frame(aspect, &mut objects) {
            display
                .renderer
                .use_environment_maps(&display.surface.gpu, info.environment_maps.as_ref());
            let viewport = [size[0] as f32, size[1] as f32];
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
                display.renderer.render_reflection(
                    &display.surface.gpu,
                    &self.game.assets,
                    &mut encoder,
                    &reflection_frame,
                    size,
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
            display.renderer.render_into(
                &display.surface.gpu,
                &self.game.assets,
                &mut encoder,
                &view,
                &pbr,
            )?;
        } else {
            display.renderer.reset_temporal_history();
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Menu clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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

        let pixels_per_point = output.pixels_per_point;
        let shapes = output.shapes;
        let textures_delta = output.textures_delta;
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
                            load: wgpu::LoadOp::Load,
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
        texture.present();
        let title = if self.game.screen == Screen::Menu {
            "Clinic of Desires — Astrae".to_owned()
        } else {
            format!("Clinic of Desires · {}", self.game.room.title())
        };
        if display.window.title() != title {
            display.window.set_title(&title);
        }
        if surface_frame.suboptimal {
            display.surface.reconfigure();
        }
        for id in &textures_delta.free {
            display.ui.free_texture(id);
        }
        Ok(true)
    }
}
