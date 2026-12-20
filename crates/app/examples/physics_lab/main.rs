//! Run with --capture FILE.png for a repeatable offscreen frame or --bench for a CPU timing.
mod actor;
mod lab;
mod shapes;

use anyhow::{Context, Result, ensure};
use astrae_physics::FixedClock;
use astrae_platform::WindowSurface;
use astrae_render::{Capture, Gpu, PbrRenderer, platform_instance};
use lab::Lab;
use std::{path::PathBuf, sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut capture = None;
    let mut sequence = false;
    let mut ticks = 88;
    let mut neural = false;
    let mut bench = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--capture" | "--sequence" => {
                ensure!(capture.is_none(), "choose one capture mode");
                sequence = arg == "--sequence";
                capture = Some(PathBuf::from(args.next().context("missing output path")?));
            }
            "--ticks" => {
                ticks = args
                    .next()
                    .context("missing tick count")?
                    .parse::<usize>()?
            }
            "--nedo" => neural = true,
            "--bench" => bench = true,
            _ => anyhow::bail!(
                "usage: physics_lab [--capture FILE.png | --sequence DIR | --bench] [--ticks N] [--nedo]"
            ),
        }
    }
    if bench || capture.is_some() {
        ensure!(
            !bench || capture.is_none(),
            "use --bench or --capture separately"
        );
        let gpu = if neural || capture.is_some() {
            Some(pollster::block_on(Gpu::new(
                &platform_instance(),
                None,
                false,
            ))?)
        } else {
            None
        };
        let mut lab = Lab::new(gpu.as_ref().filter(|_| neural))?;
        if bench {
            ensure!(ticks > 0, "positive sample count required");
            for _ in 0..30 {
                lab.step()?;
            }
            if let Some(device) = &gpu {
                device.wait(None)?;
            }
            let mut times = Vec::new();
            let start = Instant::now();
            for _ in 0..ticks {
                let tick = Instant::now();
                lab.step()?;
                times.push(tick.elapsed().as_secs_f64() * 1000.0);
            }
            if let Some(gpu) = gpu {
                gpu.wait(None)?;
            }
            let mean = start.elapsed().as_secs_f64() * 1000.0 / ticks as f64;
            times.sort_by(f64::total_cmp);
            println!(
                "{ticks} ticks, mean {mean:.3} ms including queue drain, host p50 {:.3} ms, p95 {:.3} ms",
                times[ticks / 2],
                times[ticks * 95 / 100]
            );
        } else if let (Some(file), Some(gpu)) = (capture, gpu) {
            if sequence {
                std::fs::create_dir_all(&file)?;
            }
            let (w, h) = (1440, 810);
            let target = Capture::try_new(&gpu, w, h)?;
            let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, w, h);
            for tick in 0..=ticks {
                if tick > 0 {
                    lab.step()?;
                }
                let path = if sequence && tick % 2 == 0 {
                    file.join(format!("frame-{:04}.png", tick / 2))
                } else if !sequence && tick == ticks {
                    file.clone()
                } else {
                    continue;
                };
                let mut encoder = gpu.encoder();
                lab.draw(&gpu, &mut renderer, &target.view, [w, h], &mut encoder)?;
                target.copy(&mut encoder);
                gpu.queue.submit([encoder.finish()]);
                image::save_buffer(path, &target.rgba(&gpu)?, w, h, image::ColorType::Rgba8)?;
            }
            println!(
                "{}: tick {ticks}, {}",
                gpu.adapter.get_info().name,
                file.display()
            );
        }
        return Ok(());
    }
    let mut app = App {
        neural,
        display: None,
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct Display {
    window: Arc<Window>,
    surface: WindowSurface,
    renderer: PbrRenderer,
    lab: Lab,
    paused: bool,
    last: Instant,
    clock: FixedClock,
}

impl Display {
    fn new(events: &ActiveEventLoop, neural: bool) -> Result<Self> {
        let title =
            "Astrae Physics   |   Space pause   W wind   B bounce   ← → orbit   ↑ ↓ zoom   R reset";
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title(title)
                    .with_inner_size(LogicalSize::new(1200, 675)),
            )?,
        );
        let surface = WindowSurface::new(window.clone(), true)?;
        let config = &surface.config;
        let renderer = PbrRenderer::new(&surface.gpu, config.format, config.width, config.height);
        let lab = Lab::new(neural.then_some(&surface.gpu))?;
        window.request_redraw();
        Ok(Self {
            window,
            surface,
            renderer,
            lab,
            paused: false,
            last: Instant::now(),
            clock: FixedClock::default(),
        })
    }
    fn event(&mut self, event: WindowEvent, events: &ActiveEventLoop, neural: bool) -> Result<()> {
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                if let PhysicalKey::Code(key) = event.physical_key {
                    match key {
                        KeyCode::Escape => events.exit(),
                        KeyCode::Space if !event.repeat => {
                            self.paused = !self.paused;
                            self.last = Instant::now();
                        }
                        KeyCode::KeyW if !event.repeat => self.lab.wind = !self.lab.wind,
                        KeyCode::KeyB if !event.repeat => self.lab.kick()?,
                        KeyCode::KeyR if !event.repeat => {
                            self.lab = Lab::new(neural.then_some(&self.surface.gpu))?
                        }
                        KeyCode::ArrowLeft => self.lab.yaw -= 0.1,
                        KeyCode::ArrowRight => self.lab.yaw += 0.1,
                        KeyCode::ArrowUp => self.lab.distance = (self.lab.distance - 0.25).max(2.0),
                        KeyCode::ArrowDown => {
                            self.lab.distance = (self.lab.distance + 0.25).min(15.0)
                        }
                        _ => {}
                    }
                }
                self.window.request_redraw();
            }
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                self.surface.resize(size.width, size.height);
                self.renderer
                    .resize(&self.surface.gpu, size.width, size.height);
                self.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let elapsed = self.last.elapsed().as_secs_f64();
                self.last = Instant::now();
                if !self.paused {
                    for _ in 0..self.clock.ticks(elapsed).0 {
                        self.lab.step()?;
                    }
                    self.window.request_redraw();
                }
                if let Some(frame) = self.surface.acquire()? {
                    let gpu = &self.surface.gpu;
                    let mut encoder = gpu.encoder();
                    let view = frame.texture.texture.create_view(&Default::default());
                    self.lab.draw(
                        gpu,
                        &mut self.renderer,
                        &view,
                        [self.surface.config.width, self.surface.config.height],
                        &mut encoder,
                    )?;
                    gpu.queue.submit([encoder.finish()]);
                    self.window.pre_present_notify();
                    gpu.queue.present(frame.texture);
                    if frame.suboptimal {
                        self.surface.reconfigure();
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

struct App {
    neural: bool,
    display: Option<Display>,
    error: Option<anyhow::Error>,
}
impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.display.is_some() {
            return;
        }
        match Display::new(events, self.neural) {
            Ok(display) => self.display = Some(display),
            Err(error) => {
                self.error = Some(error);
                events.exit();
            }
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let Some(display) = &mut self.display
            && let Err(error) = display.event(event, events, self.neural)
        {
            self.error = Some(error);
            events.exit();
        }
    }
}
