//! Windowless rendering and deterministic simulation for automation, CI and
//! the MCP server.
//!
//! A [`Session`] owns a scene or room, steps the simulation at a fixed 60 Hz
//! and renders frames into an offscreen texture. The GPU device is created
//! lazily, so state-only sessions work on machines without Vulkan.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use astrae_assets::authoring::relative_asset;
use astrae_assets::{Assets, Camera, DirectionalLight, Scene};
use astrae_render::{Capture, Gpu, Renderer, vulkan_instance};
use glam::Vec3;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::game_loop::{Controls, STEP};
use crate::room;
use crate::runtime::{CameraUpdate, Runtime};
use crate::scenes;

/// Fixed simulation step, matching the windowed player.
pub const TICK: f32 = STEP as f32;
/// Keys accepted by `--keys`, the MCP `input` tool and script files.
pub const KEY_NAMES: &[&str] = &["W", "A", "S", "D", "SPACE", "CTRL", "SHIFT", "E"];

const HEADLESS_USAGE: &str =
    "Usage: astrae --headless [--scene PATH [--asset-root PATH] | --play PATH | --triangle]
       [--out DIR] [--width N] [--height N] [--frames N] [--ticks N]
       [--keys W,A,S,D,SPACE,CTRL,SHIFT,E] [--turn YAW[,PITCH]]
       [--camera X,Y,Z[,YAW[,PITCH]]] [--script FILE]

Renders frames without a window. With --out every rendered frame is saved as
DIR/frame-0000.png and the final state as DIR/state.json. --script replaces
--frames/--keys with a JSON list of steps.";

/// Scene, room or embedded demo to load into a session.
#[derive(Clone, Debug)]
pub enum Input {
    /// Pick the loader from the file contents: JSON rooms and flat scenes.
    Auto(PathBuf),
    /// Force the native/legacy/flat scene loader.
    Scene(PathBuf),
    /// Force the JSON room loader.
    Room(PathBuf),
    /// The embedded triangle used by `--triangle` and smoke tests.
    Triangle,
}

/// Explicit source kind for tooling: `Input::file` and MCP `scene_open`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Auto,
    Scene,
    Room,
}

impl Kind {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "auto" => Ok(Self::Auto),
            "scene" => Ok(Self::Scene),
            "room" => Ok(Self::Room),
            other => bail!("unknown scene kind {other:?}; expected auto, scene or room"),
        }
    }
}

impl Input {
    /// Build an [`Input`] from an explicit [`Kind`] and a path.
    pub fn file(kind: Kind, path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        match kind {
            Kind::Auto => Self::Auto(path),
            Kind::Scene => Self::Scene(path),
            Kind::Room => Self::Room(path),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Auto(path) => format!("auto:{}", path.display()),
            Self::Scene(path) => format!("scene:{}", path.display()),
            Self::Room(path) => format!("room:{}", path.display()),
            Self::Triangle => "triangle".to_owned(),
        }
    }
}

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

/// One scripted action shared by `--script` and the MCP `input` tool.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub ticks: Option<usize>,
    /// Absolute camera position applied before stepping.
    #[serde(default)]
    pub position: Option<[f32; 3]>,
    /// Absolute camera angles applied before stepping.
    #[serde(default)]
    pub yaw_degrees: Option<f32>,
    #[serde(default)]
    pub pitch_degrees: Option<f32>,
    /// Look rotation applied on every tick, in degrees.
    #[serde(default)]
    pub turn: Option<[f32; 2]>,
    /// PNG file, relative to the output directory, saved after stepping.
    #[serde(default)]
    pub shot: Option<String>,
}

impl Step {
    pub fn ticks(&self) -> usize {
        self.ticks.unwrap_or(1)
    }

    pub fn keys(&self) -> Result<Keys> {
        let mut keys = Keys::parse(&self.keys)?;
        if let Some([yaw, pitch]) = self.turn {
            ensure!(
                yaw.is_finite() && pitch.is_finite(),
                "turn values must be finite"
            );
            keys.yaw_degrees = yaw;
            keys.pitch_degrees = pitch;
        }
        Ok(keys)
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(position) = self.position {
            ensure!(
                position.into_iter().all(f32::is_finite),
                "position must be finite"
            );
        }
        if let Some(yaw) = self.yaw_degrees {
            ensure!(yaw.is_finite(), "yaw_degrees must be finite");
        }
        if let Some(pitch) = self.pitch_degrees {
            ensure!(pitch.is_finite(), "pitch_degrees must be finite");
        }
        self.keys()?;
        if let Some(shot) = &self.shot {
            ensure!(
                relative_asset(Path::new(shot)),
                "invalid screenshot path {shot:?}"
            );
        }
        Ok(())
    }

    /// Apply the step to a session and save its screenshot, if any.
    pub fn apply(&self, session: &mut Session, out: Option<&Path>) -> Result<Option<PathBuf>> {
        self.validate()?;
        session.set_camera(self.position, self.yaw_degrees, self.pitch_degrees)?;
        session.step(self.keys()?, self.ticks());
        let Some(shot) = &self.shot else {
            return Ok(None);
        };
        let out = out.context("a scripted screenshot needs an output directory")?;
        let path = out.join(shot);
        session.screenshot(&path)?;
        Ok(Some(path))
    }
}

/// A script file: either a bare JSON array of steps or `{"steps": [...]}`.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Script {
    Steps(Vec<Step>),
    Document { steps: Vec<Step> },
}

impl Script {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let script: Self = serde_json::from_slice(&bytes)
            .with_context(|| format!("parsing {}", path.display()))?;
        for (index, step) in script.steps().iter().enumerate() {
            step.validate()
                .with_context(|| format!("step {index} in {}", path.display()))?;
        }
        Ok(script)
    }

    pub fn steps(&self) -> &[Step] {
        match self {
            Self::Steps(steps) | Self::Document { steps } => steps,
        }
    }
}

/// Run a script against an open session.
pub fn run_script(session: &mut Session, script: &Script, out: &Path) -> Result<Value> {
    let mut files = Vec::new();
    for step in script.steps() {
        if let Some(path) = step.apply(session, Some(out))? {
            files.push(path.display().to_string());
        }
    }
    Ok(json!({
        "steps": script.steps().len(),
        "files": files,
        "state": session.state(),
    }))
}

struct RenderState {
    gpu: Gpu,
    capture: Capture,
    renderer: Renderer,
    uploaded: bool,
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
        ensure!(
            (1..=16_384).contains(&width) && (1..=16_384).contains(&height),
            "render size must be between 1 and 16384 pixels"
        );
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
        let runtime = self.build(input, asset_root)?;
        self.runtime = runtime;
        self.frames = 0;
        self.source = input.label();
        if let Some(render) = &mut self.render {
            let renderer = Renderer::new(&render.gpu, Capture::FORMAT, self.width, self.height);
            render.renderer = renderer;
            render.uploaded = false;
        }
        Ok(())
    }

    fn build(&mut self, input: &Input, asset_root: Option<&Path>) -> Result<Runtime> {
        match input {
            Input::Triangle => {
                let scene = scenes::triangle(&mut self.assets);
                Ok(Runtime::new(scene, &self.assets))
            }
            Input::Room(path) => room::load(path, &mut self.assets),
            Input::Scene(path) => {
                let scene = scenes::load(path, asset_root, &mut self.assets)?;
                Ok(Runtime::new(scene, &self.assets))
            }
            Input::Auto(path) => {
                let json = path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
                if !json {
                    let scene = scenes::load(path, asset_root, &mut self.assets)?;
                    return Ok(Runtime::new(scene, &self.assets));
                }
                match room::load(path, &mut self.assets) {
                    Ok(runtime) => Ok(runtime),
                    Err(room_error) => {
                        let scene = scenes::load(path, asset_root, &mut self.assets)
                            .map_err(|scene_error| {
                                anyhow::anyhow!(
                                    "{} is neither a room nor a scene\nroom: {room_error:#}\nscene: {scene_error:#}",
                                    path.display()
                                )
                            })?;
                        Ok(Runtime::new(scene, &self.assets))
                    }
                }
            }
        }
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
    fn mode(&self) -> &'static str {
        if self.runtime.playing() {
            "play"
        } else {
            "scene"
        }
    }

    /// Resize the offscreen target; the next render re-uploads the static scene.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        ensure!(
            (1..=16_384).contains(&width) && (1..=16_384).contains(&height),
            "render size must be between 1 and 16384 pixels"
        );
        if (width, height) == (self.width, self.height) {
            return Ok(());
        }
        self.width = width;
        self.height = height;
        if let Some(render) = &mut self.render {
            let capture = Capture::new(&render.gpu, width, height);
            let renderer = Renderer::new(&render.gpu, Capture::FORMAT, width, height);
            render.capture = capture;
            render.renderer = renderer;
            render.uploaded = false;
        }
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

    fn ensure_gpu(&mut self) -> Result<()> {
        if self.render.is_some() {
            return Ok(());
        }
        let instance = vulkan_instance();
        let gpu = pollster::block_on(Gpu::new(&instance, None, false))?;
        eprintln!(
            "astrae: offscreen renderer on {} ({:?})",
            gpu.adapter.get_info().name,
            gpu.adapter.get_info().backend
        );
        let capture = Capture::new(&gpu, self.width, self.height);
        let renderer = Renderer::new(&gpu, Capture::FORMAT, self.width, self.height);
        self.render = Some(RenderState {
            gpu,
            capture,
            renderer,
            uploaded: false,
        });
        Ok(())
    }

    /// Render the current frame and return its RGBA8 pixels.
    pub fn render(&mut self) -> Result<Vec<u8>> {
        self.ensure_gpu()?;
        let mut render = self.render.take().context("renderer state is missing")?;
        let pixels = self.render_frame(&mut render);
        self.render = Some(render);
        let pixels = pixels?;
        self.frames += 1;
        Ok(pixels)
    }

    fn render_frame(&mut self, render: &mut RenderState) -> Result<Vec<u8>> {
        let aspect = self.width as f32 / self.height as f32;
        if !render.uploaded {
            self.runtime.extract(aspect);
            render
                .renderer
                .upload_static(&render.gpu, &self.assets, &self.runtime.frame)?;
            render.uploaded = true;
        }
        let mut encoder = render.gpu.encoder();
        if self.runtime.playing() {
            self.runtime.extract_play(aspect, 1.0);
            render
                .renderer
                .upload(&render.gpu, &self.assets, &self.runtime.moving);
            render.renderer.prepare_mixed(
                &render.gpu,
                &self.runtime.frame,
                &self.runtime.moving,
            )?;
            render
                .renderer
                .encode_mixed(&mut encoder, &render.capture.view);
        } else {
            self.runtime.extract_view(aspect);
            render
                .renderer
                .prepare_static(&render.gpu, &self.runtime.frame)?;
            render
                .renderer
                .encode(&mut encoder, &render.capture.view, None);
        }
        render.capture.copy(&mut encoder);
        render.gpu.queue.submit([encoder.finish()]);
        render.capture.rgba(&render.gpu)
    }

    /// Render the current frame and write it as a PNG file.
    pub fn screenshot(&mut self, path: &Path) -> Result<Vec<u8>> {
        let pixels = self.render()?;
        save_png(path, &pixels, self.width, self.height)?;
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
        objects: Vec::new(),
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

/// Command-line options for `astrae --headless`.
#[derive(Debug)]
pub struct Options {
    pub input: Input,
    pub asset_root: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub frames: usize,
    pub ticks: usize,
    pub keys: Keys,
    pub turn: [f32; 2],
    pub camera: Option<CameraOverride>,
    pub script: Option<PathBuf>,
    pub help: bool,
}

#[derive(Debug)]
pub struct CameraOverride {
    pub position: [f32; 3],
    pub yaw_degrees: Option<f32>,
    pub pitch_degrees: Option<f32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            input: Input::Auto(PathBuf::from("assets/scene.json")),
            asset_root: None,
            out: None,
            width: 1280,
            height: 720,
            frames: 1,
            ticks: 1,
            keys: Keys::default(),
            turn: [0.0, 0.0],
            camera: None,
            script: None,
            help: false,
        }
    }
}

impl Options {
    pub fn parse<Args: Iterator<Item = OsString>>(mut args: Args) -> Result<Self> {
        let mut options = Self::default();
        let mut source_seen = false;
        while let Some(arg) = args.next() {
            let flag = arg
                .to_str()
                .context("arguments must be valid UTF-8")?
                .to_owned();
            match flag.as_str() {
                "--scene" => {
                    options
                        .set_source(Input::Scene(take_path(&mut args, &flag)?), &mut source_seen)?;
                }
                "--play" => {
                    options
                        .set_source(Input::Room(take_path(&mut args, &flag)?), &mut source_seen)?;
                }
                "--triangle" => options.set_source(Input::Triangle, &mut source_seen)?,
                "--asset-root" => options.asset_root = Some(take_path(&mut args, &flag)?),
                "--out" => options.out = Some(take_path(&mut args, &flag)?),
                "--script" => options.script = Some(take_path(&mut args, &flag)?),
                "--width" => options.width = take_number(&mut args, &flag)?,
                "--height" => options.height = take_number(&mut args, &flag)?,
                "--frames" => options.frames = take_number(&mut args, &flag)?,
                "--ticks" => options.ticks = take_number(&mut args, &flag)?,
                "--keys" => options.keys = Keys::parse_list(&take_string(&mut args, &flag)?)?,
                "--turn" => options.turn = parse_turn(&take_string(&mut args, &flag)?)?,
                "--camera" => options.camera = Some(parse_camera(&take_string(&mut args, &flag)?)?),
                "--help" | "-h" => options.help = true,
                other => bail!("unknown --headless option {other:?}\n\n{HEADLESS_USAGE}"),
            }
        }
        options.validate()?;
        Ok(options)
    }

    fn set_source(&mut self, input: Input, seen: &mut bool) -> Result<()> {
        ensure!(
            !*seen,
            "choose only one source: --scene, --play or --triangle"
        );
        *seen = true;
        self.input = input;
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=16_384).contains(&self.width) && (1..=16_384).contains(&self.height),
            "render size must be between 1 and 16384 pixels"
        );
        ensure!(self.frames <= 1_000_000, "too many frames");
        ensure!(self.ticks <= 1_000_000, "too many ticks");
        ensure!(
            self.asset_root.is_none() || matches!(self.input, Input::Auto(_) | Input::Scene(_)),
            "--asset-root applies to scene sources only"
        );
        if self.script.is_some() {
            ensure!(
                self.keys == Keys::default() && self.turn == [0.0, 0.0] && self.frames == 1,
                "--script replaces --frames, --keys and --turn"
            );
        }
        Ok(())
    }
}

fn take_value<Args: Iterator<Item = OsString>>(args: &mut Args, flag: &str) -> Result<OsString> {
    args.next()
        .with_context(|| format!("{flag} expects a value\n\n{HEADLESS_USAGE}"))
}

fn take_path<Args: Iterator<Item = OsString>>(args: &mut Args, flag: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(take_value(args, flag)?))
}

fn take_string<Args: Iterator<Item = OsString>>(args: &mut Args, flag: &str) -> Result<String> {
    take_value(args, flag)?
        .into_string()
        .map_err(|_| anyhow::anyhow!("{flag} expects a UTF-8 value"))
}

fn take_number<Args, T>(args: &mut Args, flag: &str) -> Result<T>
where
    Args: Iterator<Item = OsString>,
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let text = take_string(args, flag)?;
    text.parse()
        .map_err(|error| anyhow::anyhow!("{flag} expects a number: {error}"))
}

fn parse_turn(text: &str) -> Result<[f32; 2]> {
    let values = numbers(text)?;
    ensure!(
        (1..=2).contains(&values.len()),
        "--turn expects YAW[,PITCH]"
    );
    let yaw = values[0];
    let pitch = values.get(1).copied().unwrap_or(0.0);
    Ok([yaw, pitch])
}

fn parse_camera(text: &str) -> Result<CameraOverride> {
    let values = numbers(text)?;
    ensure!(
        (3..=5).contains(&values.len()),
        "--camera expects X,Y,Z[,YAW[,PITCH]]"
    );
    ensure!(
        values.iter().all(|value| value.is_finite()),
        "--camera values must be finite"
    );
    Ok(CameraOverride {
        position: [values[0], values[1], values[2]],
        yaw_degrees: values.get(3).copied(),
        pitch_degrees: values.get(4).copied(),
    })
}

fn numbers(text: &str) -> Result<Vec<f32>> {
    text.split(',')
        .map(|value| {
            value
                .trim()
                .parse::<f32>()
                .with_context(|| format!("{value:?} is not a number"))
        })
        .collect()
}

/// Run `astrae --headless ...` from the remaining command-line arguments.
pub fn run_cli<Args: Iterator<Item = OsString>>(args: Args) -> Result<()> {
    let options = Options::parse(args)?;
    if options.help {
        println!("{HEADLESS_USAGE}");
        return Ok(());
    }
    run(options)
}

/// Execute parsed headless options.
pub fn run(options: Options) -> Result<()> {
    let mut session = Session::new(options.width, options.height)?;
    session.load(&options.input, options.asset_root.as_deref())?;
    if let Some(camera) = &options.camera {
        session.set_camera(
            Some(camera.position),
            camera.yaw_degrees,
            camera.pitch_degrees,
        )?;
    }
    let mut files = Vec::new();
    let mut scripted = None;
    match &options.script {
        Some(path) => {
            let out = options
                .out
                .clone()
                .unwrap_or_else(|| PathBuf::from("headless"));
            let script = Script::read(path)?;
            let report = run_script(&mut session, &script, &out)?;
            scripted = Some(report["steps"].as_u64().unwrap_or(0) as usize);
            files.extend(
                report["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|file| file.as_str().map(str::to_owned)),
            );
        }
        None => {
            let keys = Keys {
                yaw_degrees: options.turn[0],
                pitch_degrees: options.turn[1],
                ..options.keys
            };
            for frame in 0..options.frames {
                session.step(keys, options.ticks);
                let pixels = session.render()?;
                if let Some(out) = &options.out {
                    let path = out.join(format!("frame-{frame:04}.png"));
                    save_png(&path, &pixels, options.width, options.height)?;
                    files.push(path.display().to_string());
                }
            }
        }
    }
    let state = session.state();
    if let Some(out) = &options.out {
        std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
        let path = out.join("state.json");
        std::fs::write(&path, serde_json::to_vec_pretty(&state)?)
            .with_context(|| format!("writing {}", path.display()))?;
        files.push(path.display().to_string());
    }
    let mut summary = json!({
        "source": session.source(),
        "mode": session.mode(),
        "size": [session.width(), session.height()],
        "rendered": session.frames(),
        "files": files,
        "state": state,
    });
    if let Some(steps) = scripted {
        summary["scripted_steps"] = json!(steps);
    }
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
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
    fn script_accepts_list_and_document_forms() {
        let list: Script = serde_json::from_str(
            r#"[{"keys":["W"],"ticks":30,"turn":[5.0,0.0]},{"shot":"a.png"}]"#,
        )
        .unwrap();
        assert_eq!(list.steps().len(), 2);
        let document: Script = serde_json::from_str(r#"{"steps":[{"ticks":2}]}"#).unwrap();
        assert_eq!(document.steps().len(), 1);
        assert!(serde_json::from_str::<Script>(r#"[{"unknown":1}]"#).is_err());
    }

    #[test]
    fn camera_and_turn_parsing() {
        let camera = parse_camera("1, 2, 3").unwrap();
        assert_eq!(camera.position, [1.0, 2.0, 3.0]);
        assert!(camera.yaw_degrees.is_none());
        let camera = parse_camera("1,2,3,90,-10").unwrap();
        assert_eq!(camera.yaw_degrees, Some(90.0));
        assert_eq!(camera.pitch_degrees, Some(-10.0));
        assert!(parse_camera("1,2").is_err());
        assert_eq!(parse_turn("12.5").unwrap(), [12.5, 0.0]);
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
    fn options_parse_sources_and_reject_conflicts() {
        let options = Options::parse(
            [
                "--scene",
                "assets/scene.json",
                "--width",
                "640",
                "--height",
                "360",
                "--frames",
                "2",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .unwrap();
        assert!(matches!(options.input, Input::Scene(_)));
        assert_eq!(
            (options.width, options.height, options.frames),
            (640, 360, 2)
        );
        assert!(options.out.is_none());
        assert!(matches!(Options::default().input, Input::Auto(_)));

        let conflict = Options::parse(
            ["--scene", "a.json", "--play", "b.json"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap_err();
        assert!(conflict.to_string().contains("choose only one source"));
        for bad in [
            vec!["--bogus"],
            vec!["--width", "0"],
            vec!["--scene", "a.json", "--keys", "Q"],
        ] {
            let outcome = Options::parse(bad.clone().into_iter().map(OsString::from));
            assert!(outcome.is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn scripted_screenshots_must_stay_inside_the_output_folder() {
        let ok = Step {
            shot: Some("frames/door.png".to_owned()),
            ..Default::default()
        };
        ok.validate().unwrap();
        for bad in ["../escape.png", "C:/tmp/door.png", "/root.png"] {
            let step = Step {
                shot: Some(bad.to_owned()),
                ..Default::default()
            };
            assert!(step.validate().is_err(), "{bad} must be rejected");
        }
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
