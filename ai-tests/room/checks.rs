use std::path::Path;

use astrae_assets::{Assets, Camera};
use astrae_render::{Capture, Gpu, RenderOptions, Renderer, platform_instance};
use glam::Vec3;

use crate::game_loop::{Controls, GameLoop};
use crate::room::{self, Door};
use crate::runtime::{MovingTransform, Runtime};

const TICK: f32 = 1.0 / 60.0;

fn fixture() -> (Runtime, Assets) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ai-tests/room/room.json");
    let mut assets = Assets::default();
    let runtime = room::load(&path, &mut assets).unwrap();
    (runtime, assets)
}

fn advance(runtime: &mut Runtime, controls: Controls, ticks: usize) {
    for _ in 0..ticks {
        runtime.fixed_update(controls, TICK);
    }
}

fn eye(runtime: &mut Runtime) -> Vec3 {
    let (world, camera) = runtime.test_world();
    world.get::<Camera>(camera).unwrap().position.into()
}

fn door(runtime: &mut Runtime) -> (f32, bool) {
    let (world, _) = runtime.test_world();
    let (_, door, pose) = world.query2::<Door, MovingTransform>().next().unwrap();
    (pose.position.y - door.base.y, door.target_open)
}

fn open_room(runtime: &mut Runtime) {
    let start = eye(runtime);
    let direction = Vec3::new(1.50, 1.60, -1.306) - start;
    let yaw = direction.x.atan2(-direction.z).to_degrees();
    runtime.fixed_update(
        Controls {
            yaw,
            interact: true,
            ..Default::default()
        },
        TICK,
    );
    assert!(door(runtime).1);
    runtime.fixed_update(
        Controls {
            yaw: -yaw,
            ..Default::default()
        },
        TICK,
    );
    advance(runtime, Controls::default(), 65);
}

#[test]
fn fixed_steps_keep_remainder_and_bound_catch_up() {
    let mut clock = GameLoop::default();
    let mut ticks = 0;
    let a = clock.advance(1.0 / 120.0, |_| ticks += 1);
    assert_eq!(ticks, 0);
    assert!((a - 0.5).abs() < 1e-6);
    let b = clock.advance(1.0 / 120.0, |dt| {
        assert_eq!(dt, TICK);
        ticks += 1;
    });
    assert_eq!(ticks, 1);
    assert!(b < 1e-6);
    clock.advance(1.0, |_| ticks += 1);
    assert_eq!(ticks, 9);
    clock.advance(0.0, |_| ticks += 1);
    assert_eq!(ticks, 9);
}

#[test]
fn closed_door_blocks_player_and_button_opens_a_passage() {
    let (mut runtime, _) = fixture();
    runtime.fixed_update(
        Controls {
            interact: true,
            ..Default::default()
        },
        TICK,
    );
    assert_eq!(
        door(&mut runtime),
        (0.0, false),
        "button is out of range at spawn"
    );

    let forward = Controls {
        movement: Vec3::Z,
        ..Default::default()
    };
    advance(&mut runtime, forward, 140);
    assert!(
        (-1.19..-1.17).contains(&eye(&mut runtime).z),
        "closed door blocks movement"
    );
    runtime.fixed_update(
        Controls {
            interact: true,
            ..Default::default()
        },
        TICK,
    );
    assert!(!door(&mut runtime).1, "pressing E requires aiming");

    open_room(&mut runtime);
    assert!(door(&mut runtime).0 > 2.1);
    advance(&mut runtime, forward, 55);
    assert!(eye(&mut runtime).z < -3.0, "walk through the open doorway");
    advance(&mut runtime, forward, 200);
    assert!(
        (-6.74..-6.70).contains(&eye(&mut runtime).z),
        "rear wall stops the player"
    );
}

#[test]
fn door_does_not_close_through_player() {
    let (mut runtime, _) = fixture();
    let forward = Controls {
        movement: Vec3::Z,
        ..Default::default()
    };
    advance(&mut runtime, forward, 140);
    open_room(&mut runtime);
    advance(&mut runtime, forward, 8);
    assert!((-1.7..-1.45).contains(&eye(&mut runtime).z));
    let (world, _) = runtime.test_world();
    let entity = world.query::<Door>().next().unwrap().0;
    world.get_mut::<Door>(entity).unwrap().target_open = false;
    advance(&mut runtime, Controls::default(), 110);
    let stopped = door(&mut runtime).0;
    assert!(
        (1.57..2.0).contains(&stopped),
        "door stops above the player: {stopped}"
    );
    advance(&mut runtime, forward, 60);
    assert!(
        door(&mut runtime).0 < 0.01,
        "door closes when the player leaves"
    );
}

#[test]
#[ignore = "requires a graphics device"]
fn gpu_mixed_pass_matches_one_buffer_and_renders_the_door_motion() {
    let (mut runtime, assets) = fixture();
    let instance = platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false)).unwrap();
    let capture = Capture::new(&gpu, 640, 360);
    let mut renderer = Renderer::new(&gpu, Capture::FORMAT, 640, 360);
    let aspect = 640.0 / 360.0;

    advance(
        &mut runtime,
        Controls {
            movement: Vec3::Z,
            ..Default::default()
        },
        54,
    );
    runtime.extract(aspect);
    renderer
        .upload_static(&gpu, &assets, &runtime.frame)
        .unwrap();

    let mut images = Vec::new();
    for opened in [false, true] {
        if opened {
            open_room(&mut runtime);
        }
        runtime.extract_play(aspect, 1.0);
        renderer.upload(&gpu, &assets, &runtime.moving);
        let stats = renderer
            .prepare_mixed(&gpu, &runtime.frame, &runtime.moving)
            .unwrap();
        assert!(stats.submitted >= 2 && stats.draws >= 2);
        let mixed = draw(&gpu, &renderer, &capture, true);
        let static_count = runtime.frame.objects.len();
        runtime.frame.objects.append(&mut runtime.moving);
        renderer
            .prepare(&gpu, &runtime.frame, RenderOptions::default())
            .unwrap();
        let reference = draw(&gpu, &renderer, &capture, false);
        runtime.frame.objects.truncate(static_count);
        assert!(
            mixed == reference,
            "mixed buffers changed the resulting pixels"
        );
        images.push(mixed);
    }
    let changed = images[0]
        .chunks_exact(4)
        .zip(images[1].chunks_exact(4))
        .filter(|(closed, open)| closed != open)
        .count();
    assert!(
        changed > 1_000,
        "door movement should visibly change the frame"
    );
}

fn draw(gpu: &Gpu, renderer: &Renderer, capture: &Capture, mixed: bool) -> Vec<u8> {
    let mut encoder = gpu.encoder();
    if mixed {
        renderer.encode_mixed(&mut encoder, &capture.view);
    } else {
        renderer.encode(&mut encoder, &capture.view, None);
    }
    capture.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    capture.rgba(gpu).unwrap()
}
