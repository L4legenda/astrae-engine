//! The worker owns the surface, device and game. No frame pixels cross the JS bridge.
use anyhow::{Context, Result, bail};
use astrae_render::Gpu;
use wasm_bindgen::prelude::*;
use web_sys::OffscreenCanvas;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = astraePreference)]
    pub fn preference(key: &str) -> Option<String>;
    #[wasm_bindgen(js_name = astraeSavePreference)]
    pub fn save_preference(key: &str, value: &str);
    #[wasm_bindgen(js_name = astraeSaveBytes)]
    pub fn save_bytes(key: &str, value: &[u8]);
    #[wasm_bindgen(js_name = astraeReadBytes)]
    pub fn read_bytes(key: &str) -> Option<Vec<u8>>;
    #[wasm_bindgen(js_name = astraeFullscreen)]
    pub fn request_fullscreen(fullscreen: bool);
    #[wasm_bindgen(js_name = astraeCursor)]
    pub fn cursor(icon: &str);
    #[wasm_bindgen(js_name = astraeGpuError)]
    fn gpu_error(reason: &str);
}

pub enum Event<'a> {
    Key {
        code: &'a str,
        down: bool,
    },
    Move {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    Button {
        button: u8,
        down: bool,
        x: f32,
        y: f32,
    },
    Wheel(f32),
    Text(&'a str),
    Scale(f32),
    Fullscreen(bool),
    /// Optional downloads in a custom game's menu, 0..=100. All other
    /// launches start with the full asset set and receive no such events.
    AssetProgress(u8),
    Blur,
}

/// Implement this in a project to keep native game logic and replace the window driver.
pub trait Game {
    fn event(&mut self, event: Event<'_>);
    fn resize(&mut self, gpu: &Gpu, size: [u32; 2]);
    /// Submit the frame to the queue. Return false when the game requests exit.
    fn draw(&mut self, gpu: &Gpu, target: &wgpu::TextureView, delta: f32, now: f64)
    -> Result<bool>;
    fn state(&self) -> String {
        String::new()
    }
}

#[wasm_bindgen]
pub struct Player {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    game: Box<dyn Game>,
    last: Option<f64>,
}

fn js(error: anyhow::Error) -> JsValue {
    js_sys::Error::new(&format!("{error:#}")).into()
}

#[wasm_bindgen]
pub fn mount(path: &str, bytes: js_sys::Uint8Array) -> Result<(), JsValue> {
    astrae_io::mount(std::path::Path::new(path), bytes).map_err(|e| js(e.into()))
}

pub async fn launch(
    canvas: OffscreenCanvas,
    init: impl FnOnce(&Gpu, wgpu::TextureFormat, [u32; 2]) -> Result<Box<dyn Game>>,
) -> Result<Player, JsValue> {
    console_error_panic_hook::set_once();
    async {
        let width = canvas.width().max(1);
        let height = canvas.height().max(1);
        let instance = astrae_render::platform_instance();
        let surface = instance.create_surface(wgpu::SurfaceTarget::OffscreenCanvas(canvas))?;
        let gpu = Gpu::new(&instance, Some(&surface), false).await?;
        // WebGPU reports invalid programs and lost devices asynchronously.
        // Without a handler the frame loop can keep presenting a black canvas.
        gpu.device
            .on_uncaptured_error(std::sync::Arc::new(|error: wgpu::Error| {
                gpu_error(&error.to_string());
            }));
        gpu.device.set_device_lost_callback(|reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                gpu_error(&format!("Потеряна связь с видеокартой. {message}"));
            }
        });
        let mut config = surface
            .get_default_config(&gpu.adapter, width, height)
            .context("WebGPU canvas format unavailable")?;
        // The browser exposes a linear canvas but permits an sRGB render view.
        let format = config.format.add_srgb_suffix();
        config.view_formats = vec![format];
        surface.configure(&gpu.device, &config);
        let game = init(&gpu, format, [width, height])?;
        Ok(Player {
            surface,
            config,
            gpu,
            game,
            last: None,
        })
    }
    .await
    .map_err(js)
}

#[wasm_bindgen]
impl Player {
    pub fn asset_progress(&mut self, percent: u8) {
        self.game.event(Event::AssetProgress(percent.min(100)));
    }

    pub fn resize(&mut self, w: u32, h: u32, scale: f32) {
        if scale.is_finite() && scale > 0. {
            self.game.event(Event::Scale(scale));
        }
        if w == 0 || h == 0 || (w, h) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.gpu.device, &self.config);
        self.game.resize(&self.gpu, [w, h]);
    }
    pub fn key(&mut self, code: &str, down: bool) {
        self.game.event(Event::Key { code, down });
    }
    pub fn text(&mut self, value: &str) {
        self.game.event(Event::Text(value));
    }
    pub fn pointer(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        self.game.event(Event::Move { x, y, dx, dy });
    }
    pub fn button(&mut self, button: u8, down: bool, x: f32, y: f32) {
        self.game.event(Event::Button { button, down, x, y });
    }
    pub fn wheel(&mut self, delta: f32) {
        self.game.event(Event::Wheel(delta));
    }
    pub fn fullscreen(&mut self, on: bool) {
        self.game.event(Event::Fullscreen(on));
    }
    pub fn blur(&mut self) {
        self.last = None;
        self.game.event(Event::Blur);
    }
    pub fn state(&self) -> String {
        self.game.state()
    }
    pub fn frame(&mut self, timestamp_ms: f64) -> Result<bool, JsValue> {
        self.render(timestamp_ms / 1000.).map_err(js)
    }
}
impl Player {
    fn render(&mut self, now: f64) -> Result<bool> {
        let delta = self
            .last
            .replace(now)
            .map_or(0., |last| (now - last).clamp(0., 0.1)) as f32;
        use wgpu::CurrentSurfaceTexture as Current;
        let (frame, suboptimal) = match self.surface.get_current_texture() {
            Current::Success(t) => (t, false),
            Current::Suboptimal(t) => (t, true),
            Current::Timeout | Current::Occluded => return Ok(true),
            Current::Outdated | Current::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                return Ok(true);
            }
            Current::Validation => bail!("WebGPU surface validation failed"),
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.config.format.add_srgb_suffix()),
            ..Default::default()
        });
        let keep = self.game.draw(&self.gpu, &view, delta, now)?;
        self.gpu.queue.present(frame);
        if suboptimal {
            self.surface.configure(&self.gpu.device, &self.config);
        }
        Ok(keep)
    }
}
