use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use astrae_assets::{
    Assets, Scene,
    project::{PlayerWindow, WindowMode},
};
use astrae_platform::WindowSurface;
use glam::Vec3;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

use crate::game_loop::{Controls, GameLoop};
use crate::runtime::{CameraUpdate, Runtime};
use crate::scene_renderer::SceneRenderer;

pub fn run(scene: Scene, assets: &mut Assets) -> Result<()> {
    run_runtime(Runtime::new(scene, assets), assets)
}

pub fn run_runtime(runtime: Runtime, assets: &mut Assets) -> Result<()> {
    run_configured(runtime, assets, PlayerWindow::default())
}

pub fn run_configured(runtime: Runtime, assets: &mut Assets, settings: PlayerWindow) -> Result<()> {
    settings.validate()?;
    let mut app = WindowApp {
        settings,
        assets,
        runtime,
        display: None,
        input: Input::default(),
        last_frame: Instant::now(),
        game_loop: GameLoop::default(),
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct Display {
    window: Arc<Window>,
    surface: WindowSurface,
    renderer: SceneRenderer,
    active: bool,
    occluded: bool,
}

impl Display {
    fn new(
        events: &ActiveEventLoop,
        runtime: &mut Runtime,
        assets: &mut Assets,
        settings: PlayerWindow,
    ) -> Result<Self> {
        let window = Arc::new(
            events.create_window(
                astrae_platform::window::astrae_attributes()
                    .with_title(if runtime.playing() {
                        "Astrae v0.2 | WASD move · RMB look · E use"
                    } else {
                        "Astrae Engine v0.2"
                    })
                    .with_inner_size(LogicalSize::new(settings.width, settings.height))
                    .with_resizable(settings.resizable || settings.mode != WindowMode::Windowed)
                    .with_maximized(settings.mode == WindowMode::Maximized)
                    .with_fullscreen(
                        (settings.mode == WindowMode::Fullscreen)
                            .then_some(Fullscreen::Borderless(None)),
                    ),
            )?,
        );
        let size = window.inner_size();
        let mut surface = WindowSurface::new(window.clone(), true)?;
        if !settings.vsync {
            surface.config.present_mode = wgpu::PresentMode::AutoNoVsync;
            surface.reconfigure();
        }
        let mut renderer = SceneRenderer::new(
            &surface.gpu,
            surface.config.format,
            [surface.config.width, surface.config.height],
        );
        renderer.upload_scene(&surface.gpu, assets, runtime)?;
        let adapter = surface.gpu.adapter.get_info();
        println!("{} ({:?})", adapter.name, adapter.backend);
        Ok(Self {
            window,
            surface,
            renderer,
            active: size.width != 0 && size.height != 0,
            occluded: false,
        })
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        self.active = size.width != 0 && size.height != 0;
        if !self.active {
            return;
        }
        if (size.width, size.height) != (self.surface.config.width, self.surface.config.height) {
            self.surface.resize(size.width, size.height);
            self.renderer
                .resize(&self.surface.gpu, [size.width, size.height]);
        }
        self.window.request_redraw();
    }

    fn draw(&mut self, runtime: &mut Runtime, assets: &mut Assets, alpha: f32) -> Result<()> {
        let Some(frame) = self.surface.acquire()? else {
            return Ok(());
        };
        let view = frame.texture.texture.create_view(&Default::default());
        let mut encoder = self.surface.gpu.encoder();
        self.renderer.encode(
            &self.surface.gpu,
            assets,
            runtime,
            alpha,
            &view,
            &mut encoder,
        )?;
        self.surface.gpu.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.surface.gpu.queue.present(frame.texture);
        if frame.suboptimal {
            self.surface.reconfigure();
        }
        Ok(())
    }
}

struct WindowApp<'a> {
    settings: PlayerWindow,
    assets: &'a mut Assets,
    runtime: Runtime,
    display: Option<Display>,
    input: Input,
    last_frame: Instant,
    game_loop: GameLoop,
    error: Option<anyhow::Error>,
}

impl ApplicationHandler for WindowApp<'_> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.display.is_none() {
            match Display::new(events, &mut self.runtime, self.assets, self.settings) {
                Ok(display) => {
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
        self.game_loop.reset();
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(display) = self
            .display
            .as_mut()
            .filter(|display| display.window.id() == id)
        else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => {
                if !display.active {
                    self.last_frame = Instant::now();
                    self.game_loop.reset();
                }
                display.resize(size);
            }
            WindowEvent::Occluded(occluded) => {
                display.occluded = occluded;
                if !occluded {
                    self.last_frame = Instant::now();
                    self.game_loop.reset();
                    display.window.request_redraw();
                }
            }
            WindowEvent::Focused(false) => {
                self.input = Input::default();
                self.game_loop.reset();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if event.state.is_pressed() {
                        if key == KeyCode::Escape {
                            events.exit();
                        }
                        if key == KeyCode::KeyE && !event.repeat {
                            self.input.interact = true;
                        }
                        self.input.keys.insert(key);
                    } else {
                        self.input.keys.remove(&key);
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                self.input.mouse_look = state == ElementState::Pressed;
            }
            WindowEvent::RedrawRequested if display.active && !display.occluded => {
                let now = Instant::now();
                let elapsed = now - self.last_frame;
                self.last_frame = now;
                let alpha = if self.runtime.playing() {
                    self.game_loop.advance(elapsed.as_secs_f64(), |seconds| {
                        self.runtime
                            .fixed_update(self.input.take_controls(), seconds);
                    })
                } else {
                    self.runtime
                        .update(self.input.frame(elapsed.as_secs_f32().min(0.05)));
                    1.0
                };
                if let Err(error) = display.draw(&mut self.runtime, self.assets, alpha) {
                    self.error = Some(error);
                    events.exit();
                } else {
                    display.window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: winit::event::DeviceId, event: DeviceEvent) {
        if self.input.mouse_look
            && let DeviceEvent::MouseMotion { delta: (x, y) } = event
        {
            self.input.yaw += x as f32 * 0.15;
            self.input.pitch -= y as f32 * 0.15;
        }
    }
}

#[derive(Default)]
struct Input {
    keys: HashSet<KeyCode>,
    mouse_look: bool,
    yaw: f32,
    pitch: f32,
    interact: bool,
}

impl Input {
    fn frame(&mut self, seconds: f32) -> CameraUpdate {
        let controls = self.take_controls();
        CameraUpdate::Fly {
            movement: controls.movement,
            fast: controls.fast,
            yaw: controls.yaw,
            pitch: controls.pitch,
            seconds,
        }
    }

    fn take_controls(&mut self) -> Controls {
        let down = |key| u8::from(self.keys.contains(&key)) as f32;
        Controls {
            movement: Vec3::new(
                down(KeyCode::KeyD) - down(KeyCode::KeyA),
                down(KeyCode::Space) - down(KeyCode::ControlLeft),
                down(KeyCode::KeyW) - down(KeyCode::KeyS),
            ),
            fast: self.keys.contains(&KeyCode::ShiftLeft),
            yaw: std::mem::take(&mut self.yaw),
            pitch: std::mem::take(&mut self.pitch),
            interact: std::mem::take(&mut self.interact),
        }
    }
}
