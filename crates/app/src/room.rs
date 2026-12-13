use std::path::Path;

use anyhow::{Context, Result, ensure};
use astrae_assets::{
    Assets, Camera, DirectionalLight, Material, MaterialId, Mesh, Object, Scene, Transform, Vertex,
};
use astrae_ecs::{Commands, Entity, Stage, World};
use glam::Vec3;
use serde::Deserialize;

use crate::collision::Aabb;
use crate::game_loop::Controls;
use crate::runtime::{MeshRenderer, MovingTransform, Runtime, forward, turn};

const USE_RANGE: f32 = 2.75;
const PLAYER_HALF: Vec3 = Vec3::new(0.28, 0.79, 0.28);
const EYE_OFFSET: Vec3 = Vec3::new(0.0, 0.8, 0.0);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Room {
    version: u32,
    camera: Camera,
    light: DirectionalLight,
    solids: Vec<BoxSpec>,
    door: DoorSpec,
    button: ButtonSpec,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoxSpec {
    center: [f32; 3],
    size: [f32; 3],
    color: [f32; 3],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DoorSpec {
    body: BoxSpec,
    lift: f32,
    speed: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ButtonSpec {
    body: BoxSpec,
    on_color: [f32; 3],
}

impl BoxSpec {
    fn half(&self) -> Vec3 {
        Vec3::from_array(self.size) * 0.5
    }

    fn bounds(&self) -> Aabb {
        Aabb::new(self.center.into(), self.half())
    }

    fn valid(&self) -> bool {
        self.center.into_iter().all(f32::is_finite)
            && self
                .size
                .into_iter()
                .all(|size| size.is_finite() && size > 0.0)
            && valid_color(self.color)
    }

    fn object(&self, assets: &mut Assets) -> Object {
        Object {
            model_override: None,
            mesh: assets.add_mesh(box_mesh(self.half())),
            material: add_color(assets, self.color),
            transform: Transform {
                translation: self.center,
                rotation_degrees: [0.0; 3],
                scale: 1.0,
            },
        }
    }
}

pub fn load(path: &Path, assets: &mut Assets) -> Result<Runtime> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let room: Room =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    room.build(assets)
        .with_context(|| format!("loading {}", path.display()))
}

impl Room {
    fn build(self, assets: &mut Assets) -> Result<Runtime> {
        ensure!(
            self.version == 1,
            "unsupported room version {}",
            self.version
        );
        ensure!(
            self.solids.iter().all(BoxSpec::valid)
                && self.door.body.valid()
                && self.button.body.valid()
                && valid_color(self.button.on_color),
            "invalid room box"
        );
        ensure!(
            self.door.lift.is_finite()
                && self.door.lift > 0.0
                && self.door.speed.is_finite()
                && self.door.speed > 0.0,
            "door lift and speed must be positive"
        );
        ensure!(
            self.camera.position.into_iter().all(f32::is_finite)
                && self.camera.yaw_degrees.is_finite()
                && self.camera.pitch_degrees.abs() <= 89.0
                && (1.0..179.0).contains(&self.camera.fov_degrees)
                && self.camera.near.is_finite()
                && self.camera.near > 0.0
                && self.camera.far.is_finite()
                && self.camera.far > self.camera.near,
            "invalid camera"
        );
        ensure!(
            Vec3::from_array(self.light.direction)
                .try_normalize()
                .is_some()
                && valid_color(self.light.color),
            "invalid room light"
        );
        let eye = Vec3::from_array(self.camera.position);
        let body = player_bounds(eye);
        ensure!(
            !self
                .solids
                .iter()
                .any(|solid| body.overlaps(solid.bounds()))
                && !body.overlaps(self.door.body.bounds()),
            "player starts inside a collider"
        );

        let scene = Scene {
            camera: self.camera,
            light: self.light,
            objects: self
                .solids
                .iter()
                .map(|solid| solid.object(assets))
                .collect(),
        };
        let mut runtime = Runtime::new(scene, assets);
        let door_object = self.door.body.object(assets);
        let button_object = self.button.body.object(assets);
        let door = runtime.add_moving(assets, door_object);
        let button = runtime.add_moving(assets, button_object);
        let on_color = add_color(assets, self.button.on_color);

        let (world, camera) = runtime.enable_play();
        world.insert(camera, Player { previous_eye: eye }).unwrap();
        for solid in self.solids {
            let entity = world.spawn();
            world
                .insert(entity, StaticCollider(solid.bounds()))
                .unwrap();
        }
        world
            .insert(
                door,
                Door {
                    base: self.door.body.center.into(),
                    half: self.door.body.half(),
                    lift: self.door.lift,
                    speed: self.door.speed,
                    target_open: false,
                },
            )
            .unwrap();
        world
            .insert(
                button,
                Button {
                    bounds: self.button.body.bounds(),
                    door,
                    off: button_object.material,
                    on: on_color,
                },
            )
            .unwrap();
        Ok(runtime)
    }
}

fn valid_color(color: [f32; 3]) -> bool {
    color
        .into_iter()
        .all(|channel| (0.0..=1.0).contains(&channel))
}

fn add_color(assets: &mut Assets, base_color: [f32; 3]) -> MaterialId {
    assets.add_material(Material {
        version: 1,
        base_color,
    })
}

fn box_mesh(half: Vec3) -> Mesh {
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (axis, normal) in axes.into_iter().enumerate() {
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        for sign in [-1.0, 1.0] {
            let base = vertices.len() as u32;
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let position = normal * (sign * half[axis])
                    + axes[u] * (x * half[u])
                    + axes[v] * (sign * y * half[v]);
                vertices.push(Vertex {
                    position: position.into(),
                    normal: (normal * sign).into(),
                });
            }
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    Mesh {
        vertices,
        indices,
        radius: half.length(),
    }
}

pub(crate) struct Player {
    pub previous_eye: Vec3,
}
struct StaticCollider(Aabb);

pub(crate) struct Door {
    pub base: Vec3,
    half: Vec3,
    lift: f32,
    speed: f32,
    pub target_open: bool,
}

struct Button {
    bounds: Aabb,
    door: Entity,
    off: MaterialId,
    on: MaterialId,
}

struct RoomTick {
    player: Entity,
    controls: Controls,
    seconds: f32,
}

pub(crate) struct RoomSimulation {
    player: Entity,
    stage: Stage<RoomTick>,
}

impl RoomSimulation {
    pub fn new(player: Entity) -> Self {
        Self {
            player,
            stage: Stage::new(vec![move_player, press_button, animate_doors]),
        }
    }

    pub fn step(&mut self, world: &mut World, controls: Controls, seconds: f32) {
        self.stage.run(
            world,
            &RoomTick {
                player: self.player,
                controls,
                seconds,
            },
        );
    }
}

fn player_bounds(eye: Vec3) -> Aabb {
    Aabb::new(eye - EYE_OFFSET, PLAYER_HALF)
}

fn move_player(world: &mut World, _: &mut Commands, tick: &RoomTick) {
    let mut camera = *world.get::<Camera>(tick.player).unwrap();
    let mut eye = Vec3::from_array(camera.position);
    world.get_mut::<Player>(tick.player).unwrap().previous_eye = eye;
    turn(&mut camera, tick.controls.yaw, tick.controls.pitch);
    let (sin, cos) = camera.yaw_degrees.to_radians().sin_cos();
    let forward = Vec3::new(sin, 0.0, -cos);
    let right = Vec3::new(cos, 0.0, sin);
    let movement =
        (right * tick.controls.movement.x + forward * tick.controls.movement.z).normalize_or_zero();
    let speed = if tick.controls.fast { 5.0 } else { 3.2 };
    let delta = movement * speed * tick.seconds;
    for axis in [0, 2] {
        let body = player_bounds(eye);
        let solids = world
            .query::<StaticCollider>()
            .map(|(_, collider)| collider.0);
        let doors = world
            .query2::<MovingTransform, Door>()
            .map(|(_, pose, door)| Aabb::new(pose.position, door.half));
        eye[axis] += solids.chain(doors).fold(delta[axis], |allowed, collider| {
            body.sweep_axis(collider, axis, allowed)
        });
    }
    camera.position = eye.into();
    *world.get_mut::<Camera>(tick.player).unwrap() = camera;
}

fn press_button(world: &mut World, _: &mut Commands, tick: &RoomTick) {
    if !tick.controls.interact {
        return;
    }
    let camera = world.get::<Camera>(tick.player).unwrap();
    let eye = Vec3::from_array(camera.position);
    let direction = forward(camera);
    let blockers = world
        .query::<StaticCollider>()
        .map(|(_, collider)| collider.0)
        .chain(
            world
                .query2::<MovingTransform, Door>()
                .map(|(_, pose, door)| Aabb::new(pose.position, door.half)),
        );
    let range = blockers
        .filter_map(|bounds| bounds.ray_distance(eye, direction, USE_RANGE))
        .fold(USE_RANGE, f32::min);
    let hit = world
        .query::<Button>()
        .filter_map(|(entity, button)| {
            let distance = button.bounds.ray_distance(eye, direction, range)?;
            Some((distance, entity, button.door, button.off, button.on))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, entity, door, off, on)) = hit {
        let door = world.get_mut::<Door>(door).unwrap();
        door.target_open = !door.target_open;
        let material = if door.target_open { on } else { off };
        world.get_mut::<MeshRenderer>(entity).unwrap().material = material;
    }
}

fn animate_doors(world: &mut World, _: &mut Commands, tick: &RoomTick) {
    let eye = world.get::<Camera>(tick.player).unwrap().position.into();
    let player = player_bounds(eye);
    // The test room has one sliding door. Read its components before mutating its pose.
    let Some((entity, door, pose)) = world.query2::<Door, MovingTransform>().next() else {
        return;
    };
    let from = pose.position;
    let target = door.base.y + if door.target_open { door.lift } else { 0.0 };
    let step = door.speed * tick.seconds;
    let to = from + Vec3::Y * (target - from.y).clamp(-step, step);
    let swept = Aabb::new(from, door.half).union(Aabb::new(to, door.half));
    let pose = world.get_mut::<MovingTransform>(entity).unwrap();
    pose.previous_position = from;
    if !swept.overlaps(player) {
        pose.position = to;
    }
}

/// Read-only view of the room simulation used by headless rendering and MCP.
pub(crate) struct RoomSnapshot {
    pub door_open: bool,
    pub door_height: f32,
    pub door_lift: f32,
    pub button_color: [f32; 3],
}

pub(crate) fn snapshot(world: &World, assets: &Assets) -> Option<RoomSnapshot> {
    world.query::<Player>().next()?;
    let (_, door, pose) = world.query2::<Door, MovingTransform>().next()?;
    let (button, _) = world.query::<Button>().next()?;
    let color = world
        .get::<MeshRenderer>(button)
        .map(|renderer| assets.material(renderer.material).base_color)
        .unwrap_or_default();
    Some(RoomSnapshot {
        door_open: door.target_open,
        door_height: pose.position.y - door.base.y,
        door_lift: door.lift,
        button_color: color,
    })
}
