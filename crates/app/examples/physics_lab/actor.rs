use super::shapes::{Draw, Shapes, draw};
use anyhow::Result;
use astrae::physics::*;
use astrae_assets::{Assets, model::*};
use glam::{Mat4, Quat, Vec3, vec3};

const WIDTH: usize = 13;
const HEIGHT: usize = 19;

enum Cape {
    Coupled(Garment),
    #[cfg(feature = "nedo")]
    Neural {
        cloth: Box<nedo::GpuCloth>,
        pattern: Pattern,
        mesh: DynamicMesh,
        targets: Vec<Vec3>,
    },
}

pub struct Actor {
    skeleton: Model,
    pose: Vec<NodePose>,
    nodes: Vec<Mat4>,
    joints: Vec<Mat4>,
    root: Mat4,
    torso: BoneCollider,
    cape: Cape,
}

impl Actor {
    pub fn new(
        physics: &mut Physics,
        assets: &mut Assets,
        gpu: Option<&astrae_render::Gpu>,
    ) -> Result<Self> {
        let root =
            Mat4::from_rotation_translation(Quat::from_rotation_y(-0.95), vec3(-0.23, 0.0, 0.1));
        let skeleton = rig();
        let pose = skeleton.rest_pose();
        let nodes = skeleton.world_matrices(&pose);
        let joints = skeleton.joint_matrices(0, &nodes);
        let torso = BoneCollider::new(
            physics,
            &nodes,
            root,
            1,
            Mat4::IDENTITY,
            Shape::Capsule {
                half_length: 0.16,
                radius: 0.185,
            },
        )?;
        let pins: Vec<_> = (0..WIDTH as u32).collect();
        let pattern = Pattern::new(
            &cape_mesh()?,
            SkinPose {
                root,
                joints: &joints,
            },
            &pins,
            true,
        )?;
        let fabric = Fabric {
            density: 0.18,
            bend_hz: 2.0,
            ..Default::default()
        };
        let cape = if let Some(_gpu) = gpu {
            #[cfg(feature = "nedo")]
            {
                let program = nedo::Nedo::new(&_gpu.device, &_gpu.queue)?;
                let cloth = Box::new(program.cloth(pattern.surface(), fabric, pattern.pins())?);
                let mesh = pattern.render_mesh(assets);
                Cape::Neural {
                    cloth,
                    pattern,
                    mesh,
                    targets: Vec::new(),
                }
            }
            #[cfg(not(feature = "nedo"))]
            anyhow::bail!("rebuild with --features nedo to run --nedo")
        } else {
            Cape::Coupled(pattern.spawn(physics, assets, fabric)?)
        };
        Ok(Self {
            skeleton,
            pose,
            nodes,
            joints,
            root,
            torso,
            cape,
        })
    }

    pub fn animate(&mut self, physics: &mut Physics, time: f32, wind: bool) -> Result<()> {
        self.skeleton
            .sample_animation(0, time % 1.2, &mut self.pose);
        self.nodes = self.skeleton.world_matrices(&self.pose);
        self.skeleton
            .write_joint_matrices(0, &self.nodes, &mut self.joints);
        let skin = SkinPose {
            root: self.root,
            joints: &self.joints,
        };
        self.torso.animate(physics, &self.nodes, self.root)?;
        let breeze = if wind {
            self.root
                .transform_vector3(vec3(0.0, 0.4, -4.0 - (time * 3.0).sin()))
        } else {
            Vec3::ZERO
        };
        match &mut self.cape {
            Cape::Coupled(cape) => {
                cape.animate(physics, skin)?;
                physics.wind(cape.body(), breeze, 1.1)?;
            }
            #[cfg(feature = "nedo")]
            Cape::Neural {
                cloth,
                pattern,
                targets,
                ..
            } => {
                pattern.targets(skin, targets)?;
                let spine = self.root * self.nodes[1];
                cloth.step(&nedo::Frame {
                    targets,
                    capsules: &[nedo::Capsule {
                        a: spine.transform_point3(Vec3::Y * 0.16),
                        b: spine.transform_point3(-Vec3::Y * 0.16),
                        radius: 0.185,
                    }],
                    acceleration: Vec3::NEG_Y * 9.81 + breeze * 2.0,
                    floor_y: Some(0.0),
                    ..Default::default()
                })?;
            }
        }
        Ok(())
    }

    pub fn draw(
        &mut self,
        physics: &Physics,
        assets: &mut Assets,
        s: &Shapes,
        out: &mut Vec<Draw>,
    ) -> Result<()> {
        let mesh = match &mut self.cape {
            Cape::Coupled(cape) => {
                cape.sync(physics, assets)?;
                cape.mesh().id()
            }
            #[cfg(feature = "nedo")]
            Cape::Neural { cloth, mesh, .. } => {
                mesh.write(assets, cloth.read_positions()?.into_iter())?;
                mesh.id()
            }
        };
        out.push(Draw::new(mesh, s.coral, Mat4::IDENTITY));
        let torso = self.root * self.nodes[1];
        let head = torso * Mat4::from_translation(Vec3::Y * 0.595) * Mat4::from_rotation_y(0.58);
        out.push(draw(
            s.round,
            s.ivory,
            torso,
            Vec3::ZERO,
            vec3(0.255, 0.31, 0.18),
        ));
        out.push(draw(
            s.round,
            s.ink,
            torso,
            vec3(0.0, -0.29, 0.0),
            vec3(0.225, 0.11, 0.155),
        ));
        out.push(draw(
            s.round,
            s.coral,
            torso,
            vec3(0.0, 0.285, 0.0),
            vec3(0.265, 0.085, 0.21),
        ));
        out.push(draw(
            s.round,
            s.ivory,
            head,
            Vec3::ZERO,
            vec3(0.285, 0.25, 0.24),
        ));
        out.push(draw(
            s.round,
            s.ink,
            head,
            vec3(0.0, 0.0, 0.148),
            vec3(0.265, 0.155, 0.12),
        ));
        out.push(draw(
            s.round,
            s.brass,
            torso,
            vec3(0.0, 0.06, 0.18),
            vec3(0.08, 0.08, 0.015),
        ));
        for (index, sign) in [-1.0, 1.0].into_iter().enumerate() {
            out.push(draw(
                s.round,
                s.light,
                head,
                vec3(sign * 0.09, 0.01, 0.268),
                vec3(0.021, 0.054, 0.009),
            ));
            out.push(draw(
                s.ball,
                s.brass,
                head,
                vec3(sign * 0.28, 0.0, 0.0),
                vec3(0.045, 0.09, 0.09),
            ));
            for (limb, width, length) in [(2 + index, 0.095, 0.5), (4 + index, 0.108, 0.62)] {
                let m = self.root * self.nodes[limb];
                out.push(draw(s.ball, s.ink, m, Vec3::ZERO, Vec3::splat(width)));
                out.push(draw(
                    s.round,
                    s.ivory,
                    m,
                    Vec3::NEG_Y * (length * 0.49),
                    vec3(width, length * 0.4, width),
                ));
                let foot = limb >= 4;
                let depth = if foot { 0.17 } else { width };
                out.push(draw(
                    s.round,
                    s.ink,
                    m,
                    vec3(0.0, -length, depth - width),
                    vec3(width, width, depth),
                ));
            }
        }
        Ok(())
    }
}

// Two skin joints for the cloth plus four animated limb pivots.
fn rig() -> Model {
    let mut model = Model::default();
    let mut clip = ModelAnimation {
        name: "march".into(),
        channels: vec![],
    };
    let mut add = |node, values| {
        clip.channels.push(AnimationChannel {
            node,
            values,
            times: vec![0.0, 0.3, 0.6, 0.9, 1.2],
            interpolation: AnimationInterpolation::Linear,
        })
    };
    let center = Vec3::Y * 1.09;
    let offsets = [
        Vec3::ZERO,
        center,
        vec3(-0.32, 1.25, 0.0),
        vec3(0.32, 1.25, 0.0),
        vec3(-0.13, 0.73, 0.0),
        vec3(0.13, 0.73, 0.0),
    ];
    for (i, translation) in offsets.into_iter().enumerate() {
        model.nodes.push(ModelNode {
            name: format!("pivot {i}"),
            parent: (i > 0).then_some(0),
            translation,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            mesh_transform: Mat4::IDENTITY,
            primitives: vec![],
            skin: None,
            visible: true,
            weights: vec![],
        });
    }
    let rise = Vec3::Y * 0.05;
    add(
        0,
        AnimationValues::Translations(vec![Vec3::ZERO, rise, Vec3::ZERO, rise, Vec3::ZERO]),
    );
    for (node, swing) in [(1, 0.23), (2, 0.48), (3, -0.48), (4, -0.43), (5, 0.43)] {
        let axis = if node == 1 { Vec3::Y } else { Vec3::X };
        add(
            node,
            AnimationValues::Rotations(
                [0.0, swing, 0.0, -swing, 0.0]
                    .map(|a| Quat::from_axis_angle(axis, a))
                    .to_vec(),
            ),
        );
    }
    model.skins.push(ModelSkin {
        joints: vec![0, 1],
        inverse_bind: vec![Mat4::IDENTITY, Mat4::from_translation(-center)],
    });
    model.animations.push(clip);
    model
}

fn cape_mesh() -> Result<ModelMesh> {
    let grid = Surface::grid(Vec3::ZERO, Vec3::X, Vec3::Y, [WIDTH, HEIGHT])?;
    let vertices = grid
        .positions
        .iter()
        .map(|p| {
            let (u, v) = (p.x, p.y);
            let x = (u - 0.5) * (0.57 + 0.55 * v);
            let z = -0.21 - 0.31 * v + 0.05 * x * x + v * (u * 20.0).sin() * 0.04;
            ModelVertex {
                position: [x, 1.39 - 1.08 * v, z],
                uv: [u, v],
                joints: [0, 1, 0, 0],
                weights: [v, 1.0 - v, 0.0, 0.0],
                color: if v > 0.94 || u == 0.0 || u == 1.0 {
                    [0.46, 0.34, 0.32, 1.0]
                } else {
                    [1.0; 4]
                },
                ..Default::default()
            }
        })
        .collect();
    Ok(ModelMesh {
        vertices,
        indices: grid.triangles.into_iter().flatten().collect(),
        radius: 2.0,
        morph_targets: vec![],
        default_weights: vec![],
    })
}
