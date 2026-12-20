use super::*;
use astrae_assets::{Assets, Camera, DirectionalLight, Scene};
use astrae_ecs::{Commands, Stage, World};
use game_loop::Controls;
use glam::Vec3;

fn empty() -> Runtime {
    Runtime::new(
        Scene {
            camera: Camera {
                position: [0., 1., 4.],
                yaw_degrees: 0.,
                pitch_degrees: 0.,
                fov_degrees: 60.,
                near: 0.1,
                far: 100.,
            },
            light: DirectionalLight {
                direction: [0., -1., -1.],
                color: [1.; 3],
            },
            lighting: Default::default(),
            objects: Vec::new(),
            legacy_lighting: None,
        },
        &Assets::default(),
    )
}

struct Speed(f32);

fn advance(world: &mut World, _: &mut Commands, tick: &FixedUpdate) {
    let speed = world.get::<Speed>(tick.camera).unwrap().0;
    let camera = world.get_mut::<Camera>(tick.camera).unwrap();
    camera.position[0] += tick.controls.movement.x * tick.seconds * speed;
}

#[test]
fn a_custom_stage_moves_the_camera_and_interpolates_only_the_view() {
    let mut runtime = empty();
    let id = runtime.camera_entity();
    runtime.world_mut().insert(id, Speed(4.)).unwrap();
    let controls = Controls {
        movement: Vec3::X,
        ..Default::default()
    };
    runtime.fixed_update(controls, 0.5);
    assert!(!runtime.playing());
    assert_eq!(runtime.camera().position[0], 0.);
    runtime.set_simulation(Stage::new(vec![advance]));
    runtime.fixed_update(controls, 0.5);
    runtime.fixed_update(controls, 0.5);
    runtime.extract_play(1., 0.25);
    assert_eq!(runtime.camera().position[0], 4.);
    let mut reference = empty();
    let mut expected = reference.camera();
    expected.position[0] = 2.5;
    reference.set_camera(expected);
    reference.extract_view(1.);
    assert_eq!(
        runtime.frame.view_projection,
        reference.frame.view_projection
    );
    assert_eq!(runtime.object_counts(), (0, 0));
}

#[test]
fn a_camera_cut_resets_interpolation_history() {
    let mut runtime = empty();
    runtime.set_simulation(Stage::new(Vec::new()));
    let mut next = runtime.camera();
    next.position = [6., 1., 0.];
    runtime.set_camera(next);
    runtime.extract_play(2., 0.);
    let interpolated = runtime.frame.view_projection;
    runtime.extract_view(2.);
    assert_eq!(interpolated, runtime.frame.view_projection);
}

#[test]
fn moving_native_object_keeps_its_parent_matrix_when_interpolating() {
    use astrae_assets::{Material, Mesh, Object, Transform};
    use glam::{Mat4, Quat};

    let mut runtime = empty();
    let mut assets = Assets::default();
    let mesh = assets.add_mesh(Mesh {
        vertices: vec![],
        indices: vec![],
        radius: 1.0,
    });
    let material = assets.add_material(Material {
        version: 1,
        base_color: [1.0; 3],
    });
    let mut model = Mat4::from_scale_rotation_translation(
        Vec3::new(1., 2., 3.),
        Quat::from_rotation_x(0.6),
        Vec3::new(2., 4., -1.),
    );
    let object = Object {
        mesh,
        material,
        model_override: Some(model),
        transform: Transform {
            translation: [0.; 3],
            rotation_degrees: [0.; 3],
            scale: 1.,
        },
    };
    let id = runtime.add_moving(&assets, object);
    let pose = runtime.world_mut().get_mut::<MovingTransform>(id).unwrap();
    assert_eq!(pose.matrix(0.), model);
    pose.position += 4. * Vec3::X;
    model.w_axis.x += 1.;
    assert_eq!(pose.matrix(0.25), model);
    runtime.extract_play(1., 0.25);
    assert_eq!(runtime.moving.len(), 1);
    assert_eq!(runtime.object_counts(), (0, 1));
}
