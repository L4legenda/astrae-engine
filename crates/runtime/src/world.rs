use astrae_assets::authoring::matrix as transform_matrix;
use astrae_assets::{
    Assets, Camera, DirectionalLight, MaterialId, MeshId, Object, Scene, SceneLighting,
};
use astrae_ecs::{Commands, Entity, Stage, World};
use astrae_render::{Frame, RenderObject};
use glam::{Mat4, Vec3};

use crate::game_loop::Controls;

/// Input shared by all fixed-step systems. The game maps movement to world space.
pub struct FixedUpdate {
    pub camera: Entity,
    pub controls: Controls,
    pub seconds: f32,
}

struct Simulation {
    stage: Stage<FixedUpdate>,
    previous_eye: Vec3,
}

struct ModelTransform(Mat4);

/// Per-instance translating object. Update previous_position before advancing
/// position each tick so rendering can interpolate between simulation samples.
pub struct MovingTransform {
    pub previous_position: Vec3,
    pub position: Vec3,
    basis: Mat4,
}

pub struct MeshRenderer {
    mesh: MeshId,
    pub material: MaterialId,
    world_radius: f32,
}

impl MeshRenderer {
    // A native scene can supply a full parent-composed matrix with shear.
    // Static and moving objects must use the same pose and conservative bounds.
    fn from_object(assets: &Assets, object: Object) -> (Mat4, Self) {
        let (model, radius_scale) = match object.model_override {
            Some(model) => {
                let bound = (model.x_axis.length_squared()
                    + model.y_axis.length_squared()
                    + model.z_axis.length_squared())
                .sqrt();
                (model, bound)
            }
            None => (transform_matrix(object.transform), object.transform.scale),
        };
        let renderer = Self {
            mesh: object.mesh,
            material: object.material,
            world_radius: assets.mesh(object.mesh).radius * radius_scale,
        };
        (model, renderer)
    }
}

impl MovingTransform {
    /// Interpolate translation while preserving the authored basis, including nonuniform scale.
    pub fn matrix(&self, alpha: f32) -> Mat4 {
        let mut model = self.basis;
        model.w_axis = self
            .previous_position
            .lerp(self.position, alpha)
            .extend(1.0);
        model
    }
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
    simulation: Option<Simulation>,
    pub frame: Frame,
    pub lighting: astrae_assets::lighting::Lighting,
    pub moving: Vec<RenderObject>,
    pub(crate) legacy_lighting: Option<SceneLighting>,
}

impl Runtime {
    pub fn new(scene: Scene, assets: &Assets) -> Self {
        let mut world = World::default();
        let camera = world.spawn();
        world.insert(camera, scene.camera).unwrap();
        let light = world.spawn();
        world.insert(light, scene.light).unwrap();
        let count = scene.objects.len();
        for object in scene.objects {
            let entity = world.spawn();
            let (model, renderer) = MeshRenderer::from_object(assets, object);
            world.insert(entity, ModelTransform(model)).unwrap();
            world.insert(entity, renderer).unwrap();
        }
        Self {
            world,
            camera,
            light,
            update_stage: Stage::new(vec![update_camera]),
            simulation: None,
            lighting: scene.lighting,
            frame: Frame {
                view_projection: Mat4::IDENTITY,
                light_direction: Vec3::ZERO,
                light_color: Vec3::ZERO,
                objects: Vec::with_capacity(count),
            },
            moving: Vec::new(),
            legacy_lighting: scene.legacy_lighting,
        }
    }

    /// Enable fixed-step simulation for this scene. Static scenes need no stage.
    pub fn set_simulation(&mut self, stage: Stage<FixedUpdate>) {
        self.simulation = Some(Simulation {
            stage,
            previous_eye: self.camera().position.into(),
        });
    }

    /// Add components and entities. Systems must keep the runtime camera and
    /// directional light alive and retain their components.
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    pub fn camera_entity(&self) -> Entity {
        self.camera
    }

    /// Register a dynamic instance for the mixed static/dynamic rendering path.
    /// Install a simulation before uploading the scene to the renderer.
    pub fn add_moving(&mut self, assets: &Assets, object: Object) -> Entity {
        let entity = self.world.spawn();
        let (model, renderer) = MeshRenderer::from_object(assets, object);
        let position = model.w_axis.truncate();
        self.world
            .insert(
                entity,
                MovingTransform {
                    previous_position: position,
                    position,
                    basis: model,
                },
            )
            .unwrap();
        self.world.insert(entity, renderer).unwrap();
        entity
    }

    pub fn playing(&self) -> bool {
        self.simulation.is_some()
    }

    pub fn camera(&self) -> Camera {
        *self
            .world
            .get::<Camera>(self.camera)
            .expect("runtime camera")
    }

    pub fn set_camera(&mut self, camera: Camera) {
        if let Some(simulation) = &mut self.simulation {
            simulation.previous_eye = camera.position.into();
        }
        *self
            .world
            .get_mut::<Camera>(self.camera)
            .expect("runtime camera") = camera;
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// Static and player-driven object counts, for tooling state dumps.
    pub fn object_counts(&self) -> (usize, usize) {
        (
            self.world.query2::<ModelTransform, MeshRenderer>().count(),
            self.world.query2::<MovingTransform, MeshRenderer>().count(),
        )
    }

    pub fn fixed_update(&mut self, controls: Controls, seconds: f32) {
        if let Some(simulation) = &mut self.simulation {
            simulation.previous_eye = self
                .world
                .get::<Camera>(self.camera)
                .expect("runtime camera")
                .position
                .into();
            simulation.stage.run(
                &mut self.world,
                &FixedUpdate {
                    camera: self.camera,
                    controls,
                    seconds,
                },
            );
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

    pub fn extract_play(&mut self, aspect: f32, alpha: f32) {
        let camera = *self.world.get::<Camera>(self.camera).unwrap();
        let previous_eye = self
            .simulation
            .as_ref()
            .map_or_else(|| camera.position.into(), |sim| sim.previous_eye);
        self.set_view(
            camera,
            previous_eye.lerp(camera.position.into(), alpha),
            aspect,
        );
        self.moving.clear();
        self.moving
            .extend(
                self.world
                    .query2::<MovingTransform, MeshRenderer>()
                    .map(|(_, pose, mesh)| {
                        RenderObject::new(
                            mesh.mesh,
                            mesh.material,
                            pose.matrix(alpha),
                            mesh.world_radius,
                        )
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

pub fn forward(camera: &Camera) -> Vec3 {
    camera.forward()
}

pub fn turn(camera: &mut Camera, yaw: f32, pitch: f32) {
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
