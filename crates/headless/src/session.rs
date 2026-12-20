use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use astrae_assets::{Assets, Camera, DirectionalLight, Scene};
use astrae_render::{Capture, Gpu, platform_instance};
use glam::Vec3;
use serde_json::{Value, json};

use crate::room;
use crate::scenes::Input;
use astrae_runtime::SceneRenderer;
use astrae_runtime::game_loop::{Controls, STEP};
use astrae_runtime::{CameraUpdate, Runtime};

/// Fixed simulation step, matching the windowed player.
pub const TICK: f32 = STEP as f32;
/// Keys accepted by `--keys`, the MCP `input` tool and script files.
pub const KEY_NAMES: &[&str] = &["W", "A", "S", "D", "SPACE", "CTRL", "SHIFT", "E"];

/// Movement, look and interaction state for one simulation step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Keys {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub fast: bool,
    pub interact: bool,
    /// Look rotation applied on every tick.
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
}

impl Keys {
    pub fn parse(tokens: &[String]) -> Result<Self> {
        let mut keys = Self::default();
        for token in tokens {
            keys.add(token)?;
        }
        Ok(keys)
    }

    pub fn parse_list(text: &str) -> Result<Self> {
        let tokens = text
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        Self::parse(&tokens)
    }

    fn add(&mut self, token: &str) -> Result<()> {
        match token.trim().to_ascii_uppercase().as_str() {
            "W" | "FORWARD" => self.forward = true,
            "S" | "BACK" => self.back = true,
            "A" | "LEFT" => self.left = true,
            "D" | "RIGHT" => self.right = true,
            "SPACE" | "UP" => self.up = true,
            "CTRL" | "CONTROL" | "DOWN" => self.down = true,
            "SHIFT" | "FAST" => self.fast = true,
            "E" | "INTERACT" | "USE" => self.interact = true,
            other => bail!(
                "unknown key {other:?}; expected one of {}",
                KEY_NAMES.join(", ")
            ),
        }
        Ok(())
    }

    pub fn movement(&self) -> Vec3 {
        let axis = |positive, negative| u8::from(positive) as f32 - u8::from(negative) as f32;
        Vec3::new(
            axis(self.right, self.left),
            axis(self.up, self.down),
            axis(self.forward, self.back),
        )
    }

    fn controls(&self) -> Controls {
        Controls {
            movement: self.movement(),
            yaw: self.yaw_degrees,
            pitch: self.pitch_degrees,
            fast: self.fast,
            interact: self.interact,
        }
    }
}

struct RenderState {
    gpu: Gpu,
    capture: Capture,
    renderer: SceneRenderer,
}

impl RenderState {
    fn new(width: u32, height: u32) -> Result<Self> {
        let instance = platform_instance();
        let gpu = pollster::block_on(Gpu::new(&instance, None, false))?;
        let capture = Capture::try_new(&gpu, width, height)?;
        let renderer = SceneRenderer::new(&gpu, Capture::FORMAT, [width, height]);
        let adapter = gpu.adapter.get_info();
        eprintln!(
            "astrae: offscreen renderer on {} ({:?})",
            adapter.name, adapter.backend
        );
        Ok(Self {
            gpu,
            capture,
            renderer,
        })
    }
}

/// Offscreen scene/room session with lazy GPU initialization.
pub struct Session {
    assets: Assets,
    runtime: Runtime,
    width: u32,
    height: u32,
    frames: u64,
    source: String,
    render: Option<RenderState>,
}

impl Session {
    /// Create an empty session; the GPU device is created on the first render.
    pub fn new(width: u32, height: u32) -> Result<Self> {
        validate_size(width, height)?;
        let assets = Assets::default();
        let runtime = Runtime::new(empty_scene(), &assets);
        Ok(Self {
            assets,
            runtime,
            width,
            height,
            frames: 0,
            source: "empty".to_owned(),
            render: None,
        })
    }

    /// Replace the current scene or room, keeping loaded assets and GPU state.
    pub fn load(&mut self, input: &Input, asset_root: Option<&Path>) -> Result<()> {
        let runtime = input.load_runtime(asset_root, &mut self.assets)?;
        self.runtime = runtime;
        self.frames = 0;
        self.source = input.label();
        if let Some(render) = &mut self.render {
            render.renderer =
                SceneRenderer::new(&render.gpu, Capture::FORMAT, [self.width, self.height]);
        }
        Ok(())
    }

    /// Frame width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Frame height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Number of frames rendered since the last load.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Description of the loaded source, for example `room:ai-tests/room/room.json`.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Whether the session runs the room simulation instead of a static scene.
    pub fn playing(&self) -> bool {
        self.runtime.playing()
    }

    /// `play` for room sessions, `scene` otherwise.
    pub(super) fn mode(&self) -> &'static str {
        if self.runtime.playing() {
            "play"
        } else {
            "scene"
        }
    }

    /// Resize the offscreen target while keeping the uploaded scene.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        validate_size(width, height)?;
        if (width, height) == (self.width, self.height) {
            return Ok(());
        }
        if let Some(render) = &mut self.render {
            let capture = Capture::try_new(&render.gpu, width, height)?;
            render.renderer.resize(&render.gpu, [width, height]);
            render.capture = capture;
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    pub fn set_camera(
        &mut self,
        position: Option<[f32; 3]>,
        yaw_degrees: Option<f32>,
        pitch_degrees: Option<f32>,
    ) -> Result<()> {
        let mut camera = self.runtime.camera();
        if let Some(position) = position {
            ensure!(
                position.into_iter().all(f32::is_finite),
                "camera position must be finite"
            );
            camera.position = position;
        }
        if let Some(yaw) = yaw_degrees {
            ensure!(yaw.is_finite(), "yaw_degrees must be finite");
            camera.yaw_degrees = yaw.rem_euclid(360.0);
        }
        if let Some(pitch) = pitch_degrees {
            ensure!(pitch.is_finite(), "pitch_degrees must be finite");
            camera.pitch_degrees = pitch.clamp(-89.0, 89.0);
        }
        self.runtime.set_camera(camera);
        Ok(())
    }

    /// Advance the simulation by `ticks` fixed 60 Hz steps.
    pub fn step(&mut self, keys: Keys, ticks: usize) {
        if self.runtime.playing() {
            for _ in 0..ticks {
                self.runtime.fixed_update(keys.controls(), TICK);
            }
        } else {
            for _ in 0..ticks {
                self.runtime.update(CameraUpdate::Fly {
                    movement: keys.movement(),
                    yaw: keys.yaw_degrees,
                    pitch: keys.pitch_degrees,
                    seconds: TICK,
                    fast: keys.fast,
                });
            }
        }
    }

    /// Render the current frame and return its RGBA8 pixels.
    pub fn render(&mut self) -> Result<Vec<u8>> {
        self.render_at_size(self.width, self.height)
    }

    fn render_at_size(&mut self, width: u32, height: u32) -> Result<Vec<u8>> {
        if self.render.is_none() {
            validate_size(width, height)?;
            let render = RenderState::new(width, height)?;
            self.render = Some(render);
            self.width = width;
            self.height = height;
        } else {
            self.resize(width, height)?;
        }
        let render = self.render.as_mut().context("renderer state is missing")?;
        let mut encoder = render.gpu.encoder();
        render.renderer.encode(
            &render.gpu,
            &mut self.assets,
            &mut self.runtime,
            1.0,
            &render.capture.view,
            &mut encoder,
        )?;
        render.capture.copy(&mut encoder);
        render.gpu.queue.submit([encoder.finish()]);
        let pixels = render.capture.rgba(&render.gpu)?;
        self.frames += 1;
        Ok(pixels)
    }

    /// Render the current frame and write it as a PNG file.
    pub fn screenshot(&mut self, path: &Path) -> Result<Vec<u8>> {
        self.screenshot_at_size(path, self.width, self.height)
    }

    /// Set a device-validated capture size and write the rendered frame to a PNG.
    pub fn screenshot_at_size(&mut self, path: &Path, width: u32, height: u32) -> Result<Vec<u8>> {
        let pixels = self.render_at_size(width, height)?;
        save_png(path, &pixels, width, height)?;
        Ok(pixels)
    }

    /// Machine-readable scene, camera and room state.
    pub fn state(&self) -> Value {
        let camera = self.runtime.camera();
        let (static_objects, moving_objects) = self.runtime.object_counts();
        let mut state = json!({
            "source": self.source,
            "mode": self.mode(),
            "size": [self.width, self.height],
            "frames": self.frames,
            "camera": {
                "position": camera.position,
                "yaw_degrees": camera.yaw_degrees,
                "pitch_degrees": camera.pitch_degrees,
                "fov_degrees": camera.fov_degrees,
                "near": camera.near,
                "far": camera.far,
            },
            "objects": {
                "static": static_objects,
                "moving": moving_objects,
            },
        });
        if let Some(room) = room::snapshot(self.runtime.world(), &self.assets) {
            state["room"] = json!({
                "door": {
                    "open": room.door_open,
                    "height": room.door_height,
                    "lift": room.door_lift,
                },
                "button": { "color": room.button_color },
            });
        }
        state
    }
}

pub(super) fn validate_size(width: u32, height: u32) -> Result<()> {
    ensure!(
        (1..=16_384).contains(&width) && (1..=16_384).contains(&height),
        "render size must be between 1 and 16384 pixels"
    );
    Ok(())
}

fn empty_scene() -> Scene {
    Scene {
        camera: Camera {
            position: [0.0, 1.0, 4.0],
            yaw_degrees: 0.0,
            pitch_degrees: 0.0,
            fov_degrees: 60.0,
            near: 0.1,
            far: 100.0,
        },
        light: DirectionalLight {
            direction: [0.0, -1.0, 0.0],
            color: [1.0; 3],
        },
        lighting: Default::default(),
        objects: Vec::new(),
        legacy_lighting: None,
    }
}

/// Encode and write RGBA8 pixels as PNG, creating parent folders.
pub fn save_png(path: &Path, pixels: &[u8], width: u32, height: u32) -> Result<()> {
    ensure!(
        pixels.len() == width as usize * height as usize * 4,
        "pixel buffer does not match {width}x{height}"
    );
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating {}", folder.display()))?;
    }
    image::save_buffer(path, pixels, width, height, image::ExtendedColorType::Rgba8)
        .with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_movement_and_look() {
        let keys = Keys::parse_list("w, SHIFT,space").unwrap();
        assert_eq!(keys.movement(), Vec3::new(0.0, 1.0, 1.0));
        assert!(keys.fast);
        assert!(!keys.interact);
        let keys = Keys::parse_list("e").unwrap();
        assert!(keys.interact);
        assert!(Keys::parse_list("q").is_err());
    }

    #[test]
    fn session_state_works_without_a_gpu() {
        let session = Session::new(320, 180).unwrap();
        let state = session.state();
        assert_eq!(state["mode"], "scene");
        assert_eq!(state["size"], json!([320, 180]));
        assert_eq!(state["objects"]["static"], 0);
        assert!(state["room"].is_null());
    }

    #[test]
    fn png_roundtrip_keeps_dimensions() {
        let folder = std::env::temp_dir().join("astrae-headless-test");
        let path = folder.join("tile.png");
        let pixels: Vec<u8> = (0..(2 * 3 * 4)).map(|index| (index * 7) as u8).collect();
        save_png(&path, &pixels, 2, 3).unwrap();
        assert_eq!(image::image_dimensions(&path).unwrap(), (2, 3));
        assert!(save_png(&folder.join("bad.png"), &pixels, 4, 4).is_err());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
