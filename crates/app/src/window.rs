use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use astrae_assets::{Assets, Scene};
use astrae_render::{Gpu, Renderer, vulkan_instance};
use glam::Vec3;
use wgpu::CurrentSurfaceTexture;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::game_loop::{Controls, GameLoop};
use crate::runtime::{CameraUpdate, Runtime};

pub fn run(scene: Scene, assets: &Assets) -> Result<()> {
    run_runtime(Runtime::new(scene, assets), assets)
}

pub fn run_runtime(runtime: Runtime, assets: &Assets) -> Result<()> {
    let mut app = WindowApp {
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
    instance: wgpu::Instance,
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    renderer: Renderer,
    active: bool,
    occluded: bool,
}

impl Display {
    fn new(events: &ActiveEventLoop, runtime: &mut Runtime, assets: &Assets) -> Result<Self> {
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title(if runtime.playing() {
                        "Astrae v0.2 | WASD move · RMB look · E use"
                    } else {
                        "Astrae Engine v0.2"
                    })
                    .with_inner_size(LogicalSize::new(1280, 720)),
            )?,
        );
        let instance = vulkan_instance();
        let surface = instance.create_surface(window.clone())?;
        let gpu = pollster::block_on(Gpu::new(&instance, Some(&surface), false))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .context("Vulkan adapter does not support the window surface")?;
        if let Some(srgb) = surface
            .get_capabilities(&gpu.adapter)
            .formats
            .into_iter()
            .find(wgpu::TextureFormat::is_srgb)
        {
            config.format = srgb;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&gpu.device, &config);
        let mut renderer = Renderer::new(&gpu, config.format, config.width, config.height);
        runtime.extract(config.width as f32 / config.height as f32);
        renderer.upload_static(&gpu, assets, &runtime.frame)?;
        let adapter = gpu.adapter.get_info();
        println!("{} ({:?})", adapter.name, adapter.backend);
        Ok(Self {
            window,
            instance,
            surface: Some(surface),
            config,
            gpu,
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
        if (size.width, size.height) != (self.config.width, self.config.height) {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface().configure(&self.gpu.device, &self.config);
            self.renderer.resize(&self.gpu, size.width, size.height);
        }
        self.window.request_redraw();
    }

    fn surface(&self) -> &wgpu::Surface<'static> {
        self.surface
            .as_ref()
            .expect("display has a configured surface")
    }

    fn draw(&mut self, runtime: &mut Runtime, assets: &Assets, alpha: f32) -> Result<()> {
        let (texture, suboptimal) = match self.surface().get_current_texture() {
            CurrentSurfaceTexture::Success(texture) => (texture, false),
            CurrentSurfaceTexture::Suboptimal(texture) => (texture, true),
            CurrentSurfaceTexture::Outdated => {
                self.surface().configure(&self.gpu.device, &self.config);
                return Ok(());
            }
            CurrentSurfaceTexture::Lost => {
                // Release the old swapchain before recreating the surface.
                drop(self.surface.take());
                let surface = self
                    .instance
                    .create_surface(self.window.clone())
                    .context("recreating the lost Vulkan surface")?;
                surface.configure(&self.gpu.device, &self.config);
                self.surface = Some(surface);
                return Ok(());
            }
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => return Ok(()),
            CurrentSurfaceTexture::Validation => bail!("surface acquisition failed validation"),
        };
        let aspect = self.config.width as f32 / self.config.height as f32;
        if runtime.playing() {
            runtime.extract_play(aspect, alpha);
            self.renderer.upload(&self.gpu, assets, &runtime.moving);
            self.renderer
                .prepare_mixed(&self.gpu, &runtime.frame, &runtime.moving)?;
        } else {
            runtime.extract_view(aspect);
            self.renderer.prepare_static(&self.gpu, &runtime.frame)?;
        }
        let view = texture.texture.create_view(&Default::default());
        let mut encoder = self.gpu.encoder();
        if runtime.playing() {
            self.renderer.encode_mixed(&mut encoder, &view);
        } else {
            self.renderer.encode(&mut encoder, &view, None);
        }
        self.gpu.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        texture.present();
        if suboptimal {
            self.surface().configure(&self.gpu.device, &self.config);
        }
        Ok(())
    }
}

struct WindowApp<'a> {
    assets: &'a Assets,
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
            match Display::new(events, &mut self.runtime, self.assets) {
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
