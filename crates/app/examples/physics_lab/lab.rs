use super::{actor::Actor, shapes::*};
use anyhow::Result;
use astrae::physics::*;
use astrae_assets::Assets;
use astrae_render::{AntiAliasing, Gpu, Light, PbrFrame, PbrRenderer, PostProcess};
use glam::{Mat4, Quat, Vec3, vec3};

pub struct Lab {
    physics: Physics,
    assets: Assets,
    shapes: Shapes,
    actor: Actor,
    sheet: (SoftId, DynamicMesh),
    block: (SoftId, DynamicMesh),
    ball: RigidId,
    press: RigidId,
    tick: u64,
    pub wind: bool,
    pub yaw: f32,
    pub distance: f32,
}

const LEFT: f32 = -1.98;
const RIGHT: f32 = 1.98;

impl Lab {
    pub fn new(neural: Option<&Gpu>) -> Result<Self> {
        let mut physics = Physics::default();
        let mut assets = Assets::default();
        let shapes = Shapes::new(&mut assets);
        physics.add_rigid(Rigid::new(
            Motion::Fixed,
            Shape::Box {
                half_extents: vec3(5.0, 0.1, 4.0),
            },
            Vec3::NEG_Y * 0.1,
        ))?;

        let n = 15;
        let mut patch = Surface::grid(
            vec3(LEFT - 0.74, 0.91, -0.68),
            Vec3::X * 1.48,
            Vec3::Z * 1.36,
            [n, n],
        )?;
        for v in &mut patch.positions {
            v.y -= 0.23 * (1.0 - ((v.x - LEFT) / 0.74).powi(2)) * (1.0 - (v.z / 0.68).powi(2));
        }
        let pins = [0, n - 1, n * (n - 1), n * n - 1].map(|i| i as u32);
        let hammock = physics.add_cloth(
            &patch,
            Fabric {
                stretch_hz: 95.0,
                ..Default::default()
            },
            &pins,
        )?;
        let ball = physics.add_rigid(Rigid {
            mass: 0.52,
            ccd: true,
            restitution: 0.08,
            ..Rigid::new(Motion::Dynamic, Shape::Sphere(0.31), vec3(LEFT, 1.65, 0.0))
        })?;

        let solid = Volume::cuboid(vec3(RIGHT, 0.39, 0.0), vec3(0.51, 0.38, 0.48), [5, 5, 5])?;
        let block = physics.add_solid(
            &solid,
            Solid {
                density: 80.0,
                young: 6000.0,
                ..Default::default()
            },
        )?;
        let press = physics.add_rigid(Rigid::new(
            Motion::Kinematic,
            Shape::Box {
                half_extents: vec3(0.55, 0.09, 0.52),
            },
            vec3(RIGHT, 1.21, 0.0),
        ))?;
        let sheet = (
            hammock,
            DynamicMesh::from_body(&mut assets, &physics, hammock)?,
        );
        let block = (block, DynamicMesh::from_body(&mut assets, &physics, block)?);
        let actor = Actor::new(&mut physics, &mut assets, neural)?;
        Ok(Self {
            physics,
            assets,
            shapes,
            actor,
            sheet,
            block,
            ball,
            press,
            tick: 0,
            wind: true,
            yaw: 0.12,
            distance: 7.65,
        })
    }

    pub fn step(&mut self) -> Result<()> {
        self.tick += 1;
        let time = self.tick as f32 * STEP;
        self.actor.animate(&mut self.physics, time, self.wind)?;
        let y = 0.9 + 0.31 * (time * 2.4).cos();
        self.physics
            .move_kinematic(self.press, vec3(RIGHT, y, 0.0), Quat::IDENTITY)?;
        self.physics.step();
        Ok(())
    }

    pub fn kick(&mut self) -> Result<()> {
        let center = self
            .physics
            .rigid_matrix(self.ball)
            .unwrap()
            .w_axis
            .truncate();
        self.physics.impulse(self.ball, center, Vec3::Y * 2.2, 0.0)
    }

    pub fn draw(
        &mut self,
        gpu: &Gpu,
        renderer: &mut PbrRenderer,
        view: &wgpu::TextureView,
        size: [u32; 2],
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<()> {
        let mut objects = Vec::new();
        let s = &self.shapes;
        let p = &self.physics;
        self.actor.draw(p, &mut self.assets, s, &mut objects)?;
        self.sheet.1.sync(&mut self.assets, p, self.sheet.0)?;
        self.block.1.sync(&mut self.assets, p, self.block.0)?;
        objects.push(Draw::new(self.sheet.1.id(), s.gold, Mat4::IDENTITY));
        objects.push(Draw::new(self.block.1.id(), s.mint, Mat4::IDENTITY));
        let base = Mat4::IDENTITY;
        for x in [LEFT, 0.0, RIGHT] {
            objects.push(draw(
                s.block,
                s.slate,
                base,
                vec3(x, -0.10, 0.0),
                vec3(0.95, 0.1, 0.95),
            ));
            objects.push(draw(
                s.block,
                s.light,
                base,
                vec3(x, -0.09, 0.95),
                vec3(0.22, 0.008, 0.009),
            ));
        }
        for x in [LEFT - 0.74, LEFT + 0.74] {
            for z in [-0.68, 0.68] {
                objects.push(draw(
                    s.round,
                    s.ink,
                    base,
                    vec3(x, 0.45, z),
                    vec3(0.036, 0.49, 0.036),
                ));
                objects.push(draw(
                    s.ball,
                    s.brass,
                    base,
                    vec3(x, 0.91, z),
                    Vec3::splat(0.061),
                ));
            }
        }
        objects.push(draw(
            s.ball,
            s.ivory,
            p.rigid_matrix(self.ball).unwrap(),
            Vec3::ZERO,
            Vec3::splat(0.31),
        ));
        let press = p.rigid_matrix(self.press).unwrap();
        objects.push(draw(
            s.block,
            s.ivory,
            press,
            Vec3::ZERO,
            vec3(0.55, 0.09, 0.52),
        ));
        objects.push(draw(
            s.round,
            s.brass,
            press,
            vec3(0.0, 0.42, 0.0),
            vec3(0.105, 0.43, 0.105),
        ));
        objects.push(draw(
            s.block,
            s.slate,
            base,
            vec3(RIGHT, 1.53, -0.23),
            vec3(0.48, 0.11, 0.55),
        ));
        objects.push(draw(
            s.block,
            s.ink,
            base,
            vec3(RIGHT, 0.74, -0.71),
            vec3(0.23, 0.77, 0.12),
        ));
        objects.push(draw(
            s.round,
            s.ink,
            base,
            vec3(RIGHT, 1.34, 0.0),
            vec3(0.2, 0.15, 0.2),
        ));
        for i in -2..=2 {
            objects.push(draw(
                s.round,
                s.ink,
                base,
                vec3(RIGHT + i as f32 * 0.09, 1.53, 0.32),
                vec3(0.021, 0.05, 0.008),
            ));
        }
        let target = vec3(0.0, 0.82, 0.0);
        let eye =
            target + Quat::from_rotation_y(self.yaw) * vec3(0.0, 0.355, 0.935) * self.distance;
        let [w, h] = size.map(|v| v as f32);
        let lights = [
            Light::directional(vec3(1.5, -4.0, -2.5), vec3(1.0, 0.92, 0.8), 4.2).with_shadows(),
            Light::directional(vec3(-1.0, -0.4, 0.6), vec3(0.56, 0.74, 1.0), 2.8),
            Light::point(vec3(-1.0, 3.0, -2.0), vec3(0.65, 0.9, 1.0), 12.0, 6.0),
        ];
        let frame = PbrFrame {
            view_projection: Mat4::perspective_rh(0.5, w / h, 0.05, 60.0)
                * Mat4::look_at_rh(eye, target, Vec3::Y),
            camera_position: eye,
            ambient: [0.15, 0.18, 0.23],
            lights: &lights,
            objects: &objects,
            clear: wgpu::Color {
                r: 0.019,
                g: 0.027,
                b: 0.05,
                a: 1.0,
            },
            viewport: [w, h],
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            time: self.tick as f32 * STEP,
            post: PostProcess {
                anti_aliasing: AntiAliasing::Fxaa,
                ao_strength: 1.0,
                ao_radius: 0.28,
                ..Default::default()
            },
            environment: [0.0; 2],
        };
        renderer.render_into(gpu, &self.assets, encoder, view, &frame)
    }
}
