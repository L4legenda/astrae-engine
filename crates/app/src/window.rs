use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use astrae_assets::{
    Assets, Scene,
    project::{PlayerWindow, WindowMode},
};
use astrae_platform::WindowSurface;
use astrae_platform::debug_menu::DebugMenu;
pub use astrae_platform::debug_menu::egui;
use glam::Vec3;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

use crate::game_loop::{Controls, GameLoop};
use crate::runtime::{CameraUpdate, Runtime};
use astrae_runtime::SceneRenderer;

pub fn run(scene: Scene, assets: &mut Assets) -> Result<()> {
    run_runtime(Runtime::new(scene, assets), assets)
}

pub fn run_runtime(runtime: Runtime, assets: &mut Assets) -> Result<()> {
    run_configured(runtime, assets, PlayerWindow::default())
}

pub fn run_configured(runtime: Runtime, assets: &mut Assets, settings: PlayerWindow) -> Result<()> {
    run_with_debug(runtime, assets, settings, |_, _| {})
}

/// Append project-specific immediate-mode widgets to the player's debug menu.
pub fn run_with_debug(
    runtime: Runtime,
    assets: &mut Assets,
    settings: PlayerWindow,
    mut widgets: impl FnMut(&mut egui::Ui, &mut Runtime),
) -> Result<()> {
    settings.validate()?;
    let mut app = WindowApp {
        settings,
        widgets: &mut widgets,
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
    debug: DebugMenu,
    initial_camera: astrae_assets::Camera,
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
            debug: DebugMenu::default(),
            initial_camera: runtime.camera(),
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

    fn draw(
        &mut self,
        runtime: &mut Runtime,
        assets: &mut Assets,
        alpha: f32,
        widgets: &mut dyn FnMut(&mut egui::Ui, &mut Runtime),
    ) -> Result<()> {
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
        self.debug
            .draw(&self.window, &self.surface.gpu, &view, |ui| {
                scene_debug(ui, runtime, self.initial_camera);
                widgets(ui, runtime);
            });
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
    widgets: &'a mut dyn FnMut(&mut egui::Ui, &mut Runtime),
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
        let was_open = display.debug.is_open();
        if display
            .debug
            .on_window_event(&display.window, &event, false)
        {
            if !was_open && display.debug.is_open() {
                self.input = Input::default();
            }
            return;
        }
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
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    if event.state.is_pressed() && !event.repeat && !is_synthetic {
                        if key == KeyCode::Escape {
                            events.exit();
                        }
                        if key == KeyCode::KeyE {
                            self.input.interact = true;
                        }
                        self.input.keys.insert(key);
                    } else if !event.state.is_pressed() {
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
                let delta = display.debug.tick().seconds(elapsed.as_secs_f64());
                let alpha = if self.runtime.playing() {
                    // Zero elapsed preserves the interpolation fraction on pause.
                    self.game_loop
                        .advance(delta.unwrap_or_default(), |seconds| {
                            self.runtime
                                .fixed_update(self.input.take_controls(), seconds);
                        })
                } else {
                    if let Some(seconds) = delta {
                        self.runtime
                            .update(self.input.frame((seconds as f32).min(0.05)));
                    }
                    1.0
                };
                if let Err(error) =
                    display.draw(&mut self.runtime, self.assets, alpha, self.widgets)
                {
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

fn scene_debug(ui: &mut egui::Ui, runtime: &mut Runtime, initial: astrae_assets::Camera) {
    ui.label(format!(
        "Статичных объектов  {}     Подвижных  {}",
        runtime.frame.objects.len(),
        runtime.moving.len()
    ));
    let mut camera = runtime.camera();
    let [x, y, z] = camera.position;
    ui.monospace(format!("X {x:.2}   Y {y:.2}   Z {z:.2}"));
    ui.label(format!(
        "Поворот {:.1}°    Наклон {:.1}°",
        camera.yaw_degrees, camera.pitch_degrees
    ));
    ui.add(
        egui::Slider::new(&mut camera.fov_degrees, 1.0..=178.99)
            .text("Угол обзора")
            .suffix("°")
            .clamping(egui::SliderClamping::Edits),
    );
    if ui.button("Вернуть камеру").clicked() {
        camera = initial;
    }
    if camera != runtime.camera() && camera.validate().is_ok() {
        runtime.set_camera(camera);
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
