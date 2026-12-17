use astrae_assets::authoring::matrix as transform_matrix;
use astrae_assets::{Assets, Camera, DirectionalLight, MaterialId, MeshId, PbrScene, Scene};
use astrae_ecs::{Commands, Entity, Stage, World};
use astrae_render::{Frame, RenderObject};
use glam::{Mat4, Vec3};

use crate::game_loop::Controls;
use crate::room::{Player, RoomSimulation};

struct ModelTransform(Mat4);

pub(crate) struct MovingTransform {
    pub previous_position: Vec3,
    pub position: Vec3,
    basis: Mat4,
}

pub(crate) struct MeshRenderer {
    mesh: MeshId,
    pub material: MaterialId,
    world_radius: f32,
}

pub enum CameraUpdate {
    Fly {
        movement: Vec3,
        yaw: f32,
        pitch: f32,
        seconds: f32,
        fast: bool,
    },
    Benchmark {
        phase: f32,
        start: Camera,
    },
}

struct Update {
    camera: Entity,
    input: CameraUpdate,
}

pub struct Runtime {
    world: World,
    camera: Entity,
    light: Entity,
    update_stage: Stage<Update>,
    simulation: Option<RoomSimulation>,
    pub frame: Frame,
    pub moving: Vec<RenderObject>,
    pbr: Option<PbrScene>,
    eye: Vec3,
}

impl Runtime {
    pub fn new(scene: Scene, assets: &Assets) -> Self {
        let scene_pbr = scene.pbr;
        let mut world = World::default();
        let camera = world.spawn();
        world.insert(camera, scene.camera).unwrap();
        let light = world.spawn();
        world.insert(light, scene.light).unwrap();
        let count = scene.objects.len();
        for object in scene.objects {
            let entity = world.spawn();
            let model = object
                .model_override
                .unwrap_or_else(|| transform_matrix(object.transform));
            let radius_scale = if object.model_override.is_some() {
                (model.x_axis.length_squared()
                    + model.y_axis.length_squared()
                    + model.z_axis.length_squared())
                .sqrt()
            } else {
                object.transform.scale
            };
            world.insert(entity, ModelTransform(model)).unwrap();
            world
                .insert(
                    entity,
                    MeshRenderer {
                        mesh: object.mesh,
                        material: object.material,
                        world_radius: assets.mesh(object.mesh).radius * radius_scale,
                    },
                )
                .unwrap();
        }
        Self {
            world,
            camera,
            light,
            update_stage: Stage::new(vec![update_camera]),
            simulation: None,
            frame: Frame {
                view_projection: Mat4::IDENTITY,
                light_direction: Vec3::ZERO,
                light_color: Vec3::ZERO,
                objects: Vec::with_capacity(count),
            },
            moving: Vec::new(),
            pbr: scene_pbr,
            eye: Vec3::ZERO,
        }
    }

    pub(crate) fn enable_play(&mut self) -> (&mut World, Entity) {
        self.simulation = Some(RoomSimulation::new(self.camera));
        (&mut self.world, self.camera)
    }

    pub(crate) fn add_moving(&mut self, assets: &Assets, object: astrae_assets::Object) -> Entity {
        let entity = self.world.spawn();
        let position = object.transform.translation.into();
        self.world
            .insert(
                entity,
                MovingTransform {
                    previous_position: position,
                    position,
                    basis: transform_matrix(astrae_assets::Transform {
                        translation: [0.0; 3],
                        ..object.transform
                    }),
                },
            )
            .unwrap();
        self.world
            .insert(
                entity,
                MeshRenderer {
                    mesh: object.mesh,
                    material: object.material,
                    world_radius: assets.mesh(object.mesh).radius * object.transform.scale,
                },
            )
            .unwrap();
        entity
    }

    pub(crate) fn playing(&self) -> bool {
        self.simulation.is_some()
    }

    /// Textured level content, present for native scenes with material-bearing
    /// models. Rooms and flat legacy scenes keep flat-colour rendering.
    pub(crate) fn pbr(&self) -> Option<&PbrScene> {
        self.pbr.as_ref()
    }

    pub(crate) fn eye(&self) -> Vec3 {
        self.eye
    }

    pub(crate) fn camera(&self) -> Camera {
        *self
            .world
            .get::<Camera>(self.camera)
            .expect("runtime camera")
    }

    pub(crate) fn set_camera(&mut self, camera: Camera) {
        *self
            .world
            .get_mut::<Camera>(self.camera)
            .expect("runtime camera") = camera;
    }

    pub(crate) fn world(&self) -> &World {
        &self.world
    }

    /// Static and player-driven object counts, for tooling state dumps.
    pub(crate) fn object_counts(&self) -> (usize, usize) {
        (
            self.world.query2::<ModelTransform, MeshRenderer>().count(),
            self.world.query2::<MovingTransform, MeshRenderer>().count(),
        )
    }

    #[cfg(test)]
    pub(crate) fn test_world(&mut self) -> (&mut World, Entity) {
        (&mut self.world, self.camera)
    }

    pub(crate) fn fixed_update(&mut self, controls: Controls, seconds: f32) {
        if let Some(simulation) = &mut self.simulation {
            simulation.step(&mut self.world, controls, seconds);
        }
    }

    pub fn update(&mut self, input: CameraUpdate) {
        self.update_stage.run(
            &mut self.world,
            &Update {
                camera: self.camera,
                input,
            },
        );
    }

    pub fn extract_view(&mut self, aspect: f32) {
        let camera = self.world.get::<Camera>(self.camera).unwrap();
        self.set_view(*camera, camera.position.into(), aspect);
    }

    pub(crate) fn extract_play(&mut self, aspect: f32, alpha: f32) {
        let camera = *self.world.get::<Camera>(self.camera).unwrap();
        let player = self.world.get::<Player>(self.camera).unwrap();
        self.set_view(
            camera,
            player.previous_eye.lerp(camera.position.into(), alpha),
            aspect,
        );
        self.moving.clear();
        self.moving
            .extend(
                self.world
                    .query2::<MovingTransform, MeshRenderer>()
                    .map(|(_, pose, mesh)| {
                        let mut model = pose.basis;
                        model.w_axis = pose
                            .previous_position
                            .lerp(pose.position, alpha)
                            .extend(1.0);
                        RenderObject::new(mesh.mesh, mesh.material, model, mesh.world_radius)
                    }),
            );
    }

    fn set_view(&mut self, camera: Camera, eye: Vec3, aspect: f32) {
        let view = Mat4::look_to_rh(eye, forward(&camera), Vec3::Y);
        let projection = Mat4::perspective_rh(
            camera.fov_degrees.to_radians(),
            aspect,
            camera.near,
            camera.far,
        );
        self.frame.view_projection = projection * view;
        self.eye = eye;
        let light = self.world.get::<DirectionalLight>(self.light).unwrap();
        self.frame.light_direction = Vec3::from(light.direction).normalize();
        self.frame.light_color = light.color.into();
    }

    pub fn extract(&mut self, aspect: f32) {
        self.extract_view(aspect);
        self.frame.objects.clear();
        self.frame
            .objects
            .extend(self.world.query2::<ModelTransform, MeshRenderer>().map(
                |(_, transform, mesh)| {
                    RenderObject::new(mesh.mesh, mesh.material, transform.0, mesh.world_radius)
                },
            ));
    }
}

pub(crate) fn forward(camera: &Camera) -> Vec3 {
    let (sin_yaw, cos_yaw) = camera.yaw_degrees.to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = camera.pitch_degrees.to_radians().sin_cos();
    Vec3::new(sin_yaw * cos_pitch, sin_pitch, -cos_yaw * cos_pitch)
}

pub(crate) fn turn(camera: &mut Camera, yaw: f32, pitch: f32) {
    camera.yaw_degrees = (camera.yaw_degrees + yaw).rem_euclid(360.0);
    camera.pitch_degrees = (camera.pitch_degrees + pitch).clamp(-89.0, 89.0);
}

fn update_camera(world: &mut World, _: &mut Commands, update: &Update) {
    let camera = world.get_mut::<Camera>(update.camera).unwrap();
    match update.input {
        CameraUpdate::Fly {
            movement,
            yaw,
            pitch,
            seconds,
            fast,
        } => {
            turn(camera, yaw, pitch);
            let forward = forward(camera);
            let right = forward.cross(Vec3::Y).normalize();
            let velocity = right * movement.x + Vec3::Y * movement.y + forward * movement.z;
            let speed = if fast { 24.0 } else { 8.0 };
            camera.position = (Vec3::from_array(camera.position)
                + velocity.normalize_or_zero() * speed * seconds)
                .into();
        }
        CameraUpdate::Benchmark { phase, start } => {
            let angle = phase * std::f32::consts::TAU;
            *camera = start;
            camera.position[0] += 8.0 * angle.sin();
            camera.position[2] += 2.5 * angle.cos();
            camera.yaw_degrees += 24.0 * angle.sin();
        }
    }
}
