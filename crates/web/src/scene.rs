use anyhow::Result;
use astrae_assets::Assets;
use astrae_render::Gpu;
use astrae_runtime::{
    CameraUpdate, Runtime, SceneRenderer,
    game_loop::{Controls, GameLoop},
};
use astrae_web::{Event, Game, Player};
use glam::Vec3;
use std::{collections::HashSet, path::Path};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub async fn start(
    canvas: web_sys::OffscreenCanvas,
    scene: String,
    _menu: bool,
) -> Result<Player, JsValue> {
    astrae_web::launch(canvas, move |gpu, format, size| {
        let root = Path::new("/assets");
        let mut assets = Assets::default();
        let mut runtime = astrae_headless::scenes::Input::Auto(root.join(scene))
            .load_runtime(Some(root), &mut assets)?;
        let mut renderer = SceneRenderer::new(gpu, format, size);
        renderer.upload_scene(gpu, &mut assets, &mut runtime)?;
        Ok(Box::new(SceneGame {
            assets,
            runtime,
            renderer,
            clock: GameLoop::default(),
            input: Input::default(),
        }))
    })
    .await
}

struct SceneGame {
    assets: Assets,
    runtime: Runtime,
    renderer: SceneRenderer,
    clock: GameLoop,
    input: Input,
}
#[derive(Default)]
struct Input {
    keys: HashSet<String>,
    look: bool,
    yaw: f32,
    pitch: f32,
    interact: bool,
}
impl Input {
    fn take(&mut self) -> Controls {
        let down = |code: &str| f32::from(self.keys.contains(code));
        Controls {
            movement: Vec3::new(
                down("KeyD") - down("KeyA"),
                down("Space") - down("ControlLeft"),
                down("KeyW") - down("KeyS"),
            ),
            yaw: std::mem::take(&mut self.yaw),
            pitch: std::mem::take(&mut self.pitch),
            fast: self.keys.contains("ShiftLeft"),
            interact: std::mem::take(&mut self.interact),
        }
    }
}
impl Game for SceneGame {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Key { code, down: true } => {
                if self.input.keys.insert(code.into()) && code == "KeyE" {
                    self.input.interact = true;
                }
            }
            Event::Key { code, down: false } => {
                self.input.keys.remove(code);
            }
            Event::Button {
                button: 2, down, ..
            } => self.input.look = down,
            Event::Move { dx, dy, .. } if self.input.look => {
                self.input.yaw += dx * 0.15;
                self.input.pitch -= dy * 0.15;
            }
            Event::Blur => {
                self.input = Input::default();
                self.clock.reset();
            }
            _ => {}
        }
    }
    fn resize(&mut self, gpu: &Gpu, size: [u32; 2]) {
        self.renderer.resize(gpu, size);
    }
    fn draw(&mut self, gpu: &Gpu, view: &wgpu::TextureView, dt: f32, _: f64) -> Result<bool> {
        let alpha = if self.runtime.playing() {
            self.clock.advance(f64::from(dt), |step| {
                self.runtime.fixed_update(self.input.take(), step)
            })
        } else {
            let Controls {
                movement,
                fast,
                yaw,
                pitch,
                ..
            } = self.input.take();
            self.runtime.update(CameraUpdate::Fly {
                movement,
                fast,
                yaw,
                pitch,
                seconds: dt.min(0.05),
            });
            1.
        };
        let mut encoder = gpu.encoder();
        self.renderer.encode(
            gpu,
            &mut self.assets,
            &mut self.runtime,
            alpha,
            view,
            &mut encoder,
        )?;
        gpu.queue.submit([encoder.finish()]);
        Ok(true)
    }
    fn state(&self) -> String {
        let [x, y, z] = self.runtime.camera().position;
        format!("Scene {x:.2} {y:.2} {z:.2}")
    }
}
