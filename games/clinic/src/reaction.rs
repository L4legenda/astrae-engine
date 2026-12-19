//! Seated patient reaction to palpation. The skinned triangle selects the
//! affected bone, angular springs propagate the force up the skeleton, and
//! Character resolves foot contact against the animated pose.

use astrae_assets::Assets;
use astrae_assets::model::{ModelId, NodePose};
use glam::{Mat4, Quat, Vec3};

const PHYSICS_STEP: f32 = 1.0 / 120.0;
const POKE_IMPULSE: f32 = 12.0;
const PRESS_FORCE: f32 = 65.0;
const PARENT_RESPONSE: f32 = 0.5;
const MAX_LEVER: f32 = 0.65;

#[derive(Clone, Copy)]
struct Profile {
    stiffness: f32,
    damping: f32,
    limit: f32,
}

const BACK: Profile = Profile {
    stiffness: 110.0,
    damping: 11.0,
    limit: 0.10,
};
const NECK: Profile = Profile {
    stiffness: 95.0,
    damping: 10.0,
    limit: 0.14,
};
const HEAD: Profile = Profile {
    stiffness: 75.0,
    damping: 9.0,
    limit: 0.26,
};
const ARM: Profile = Profile {
    stiffness: 90.0,
    damping: 10.0,
    limit: 0.24,
};
const HAND: Profile = Profile {
    stiffness: 110.0,
    damping: 12.0,
    limit: 0.16,
};
const LEG: Profile = Profile {
    stiffness: 140.0,
    damping: 13.0,
    limit: 0.14,
};

const JOINTS: [(&str, Profile); 18] = [
    ("spine_001", BACK),
    ("spine_003", BACK),
    ("spine_004", NECK),
    ("spine_005", HEAD),
    ("shoulder_L", NECK),
    ("upper_arm_L", ARM),
    ("forearm_L", ARM),
    ("hand_L", HAND),
    ("shoulder_R", NECK),
    ("upper_arm_R", ARM),
    ("forearm_R", ARM),
    ("hand_R", HAND),
    ("thigh_L", LEG),
    ("shin_L", LEG),
    ("foot_L", HAND),
    ("thigh_R", LEG),
    ("shin_R", LEG),
    ("foot_R", HAND),
];

#[derive(Clone, Copy, Default)]
struct AngularSpring {
    angle: Vec3,
    velocity: Vec3,
}

impl AngularSpring {
    fn impulse(&mut self, impulse: Vec3) {
        self.velocity = (self.velocity + impulse).clamp_length_max(5.0);
    }

    fn advance(&mut self, force: Vec3, profile: Profile, dt: f32) {
        let acceleration = force - self.angle * profile.stiffness - self.velocity * profile.damping;
        self.velocity = (self.velocity + acceleration * dt).clamp_length_max(5.0);
        self.angle += self.velocity * dt;
        if self.angle.length_squared() > profile.limit * profile.limit {
            let normal = self.angle.normalize();
            self.angle = normal * profile.limit;
            self.velocity -= normal * self.velocity.dot(normal).max(0.0);
        }
        if force.length_squared() < 1e-8
            && self.angle.length_squared() + self.velocity.length_squared() < 1e-8
        {
            *self = Self::default();
        }
    }
}

struct Joint {
    node: usize,
    parent: Option<usize>,
    profile: Profile,
    spring: AngularSpring,
    leg: bool,
    animated: Quat,
}

pub struct TouchReaction {
    joints: Vec<Joint>,
    model_parents: Vec<Option<usize>>,
    pressing: bool,
}

impl TouchReaction {
    pub fn bind(assets: &Assets, model_id: ModelId) -> Option<Self> {
        let model = assets.model(model_id);
        let mut joints: Vec<Joint> = Vec::new();
        for (name, profile) in JOINTS {
            let Some(node) = model.nodes.iter().position(|node| node.name == name) else {
                continue;
            };
            let mut parent = None;
            let mut cursor = model.nodes[node].parent;
            while let Some(index) = cursor {
                if let Some(found) = joints.iter().position(|joint| joint.node == index) {
                    parent = Some(found);
                    break;
                }
                cursor = model.nodes[index].parent;
            }
            joints.push(Joint {
                node,
                parent,
                profile,
                spring: AngularSpring::default(),
                leg: matches!(
                    name,
                    "thigh_L" | "shin_L" | "foot_L" | "thigh_R" | "shin_R" | "foot_R"
                ),
                animated: Quat::IDENTITY,
            });
        }
        (!joints.is_empty()).then_some(Self {
            joints,
            model_parents: model.nodes.iter().map(|node| node.parent).collect(),
            pressing: false,
        })
    }

    #[cfg(test)]
    pub fn max_angle(&self) -> f32 {
        self.joints
            .iter()
            .map(|joint| joint.spring.angle.length())
            .fold(0.0, f32::max)
    }

    pub fn settled(&self) -> bool {
        !self.pressing
            && self.joints.iter().all(|joint| {
                joint.spring.angle == Vec3::ZERO && joint.spring.velocity == Vec3::ZERO
            })
    }

    /// Restore the animation if the knee solve could not prevent penetration.
    pub fn clear_legs(&mut self, poses: &mut [NodePose]) {
        for joint in &mut self.joints {
            if joint.leg {
                joint.spring = AngularSpring::default();
                if let Some(pose) = poses.get_mut(joint.node) {
                    pose.rotation = joint.animated;
                }
            }
        }
    }

    /// Advance the springs and apply their rotations to the sampled poses.
    /// `contact` is a world-space (point, normal) when touching the patient.
    /// `touched_bone` is the skeleton node from the mesh raycast; it selects
    /// the joint (or its nearest ancestor) before falling back to proximity.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        poses: &mut [NodePose],
        world: &[Mat4],
        root: Mat4,
        scale: f32,
        contact: Option<(Vec3, Vec3)>,
        touched_bone: Option<usize>,
        pressing: bool,
        started: bool,
        strength: f32,
        dt: f32,
    ) {
        let dt = dt.min(0.1);
        let inv_root = root.inverse();
        let contact_model = contact
            .filter(|(p, n)| pressing && p.is_finite() && n.is_finite())
            .map(|(point, normal)| {
                (
                    inv_root.transform_point3(point),
                    inv_root.transform_vector3(normal).normalize_or_zero(),
                )
            });
        let selected = contact_model.and_then(|(point, _)| {
            touched_bone
                .and_then(|bone| {
                    let mut cursor = Some(bone);
                    while let Some(node) = cursor {
                        if let Some(index) = self.joints.iter().position(|joint| joint.node == node)
                        {
                            return Some(index);
                        }
                        cursor = self.model_parents.get(node).copied().flatten();
                    }
                    None
                })
                .or_else(|| {
                    self.joints
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            let da = (world[a.node].w_axis.truncate() - point).length_squared();
                            let db = (world[b.node].w_axis.truncate() - point).length_squared();
                            da.total_cmp(&db)
                        })
                        .map(|(index, _)| index)
                })
        });
        let mut torques = [Vec3::ZERO; JOINTS.len()];
        if let (Some((point, normal)), Some(mut index)) = (contact_model, selected) {
            let inward = -normal;
            let mut share = 1.0f32;
            loop {
                let world_rotation = rotation_of(world[self.joints[index].node]);
                let joint_position = world[self.joints[index].node].w_axis.truncate();
                let lever = ((point - joint_position) * scale).clamp_length_max(MAX_LEVER);
                torques[index] = world_rotation.inverse() * lever.cross(inward) * share;
                if let Some(parent) = self.joints[index].parent {
                    index = parent;
                    share *= PARENT_RESPONSE;
                } else {
                    break;
                }
            }
        }
        if selected.is_some() && pressing && (started || !self.pressing) {
            for (joint, torque) in self.joints.iter_mut().zip(&torques) {
                joint.spring.impulse(*torque * POKE_IMPULSE);
            }
        }
        self.pressing = selected.is_some() && pressing;
        if dt > 0.0 {
            let strength = if pressing && strength.is_finite() {
                strength.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut remaining = dt;
            while remaining > 0.0 {
                let step = remaining.min(PHYSICS_STEP);
                for (joint, torque) in self.joints.iter_mut().zip(&torques) {
                    joint
                        .spring
                        .advance(*torque * (PRESS_FORCE * strength), joint.profile, step);
                }
                remaining -= step;
            }
        }
        for joint in &mut self.joints {
            if joint.node >= poses.len() {
                continue;
            }
            joint.animated = poses[joint.node].rotation;
            if joint.spring.angle.length_squared() > 0.0 {
                poses[joint.node].rotation =
                    (joint.animated * Quat::from_scaled_axis(joint.spring.angle)).normalize();
            }
        }
    }
}

fn rotation_of(matrix: Mat4) -> Quat {
    let (_, rotation, _) = matrix.to_scale_rotation_translation();
    rotation.normalize()
}
