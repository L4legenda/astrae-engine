//! Skinned character with a small animation state machine matching the Bevy
//! game: idle, walking, sitting and standing transitions with pose blending.

use std::{collections::HashMap, path::Path};

use anyhow::{Context, Result, bail};
use astrae_assets::Assets;
use astrae_assets::model::{Model, ModelId, ModelMeshId, NodePose, PbrMaterialId};
use astrae_render::PbrObject;
use glam::{Mat4, Quat, Vec3};

use crate::reaction::TouchReaction;

pub(crate) mod outfit;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Idle,
    Walk(f32),
    Sit,
    Stand,
}

#[derive(Clone, Copy, Debug)]
pub struct MeshHit {
    pub point: Vec3,
    pub normal: Vec3,
    #[cfg(test)]
    pub distance: f32,
    /// Skeleton node of the dominant skin joint at the hit (or the mesh node).
    pub joint_node: Option<usize>,
}

#[derive(Clone, Copy)]
struct Part {
    motion_id: astrae_render::MotionId,
    mesh: ModelMeshId,
    material: PbrMaterialId,
    node: usize,
    skin: Option<usize>,
}

pub(crate) const ROBE_ASSET: &str = "scenes/character/robe.glb";

const FLOOR_Y: f32 = 0.0;
const SOLE_Y: f32 = FLOOR_Y + 0.0015;
const MAX_PELVIS_DROP: f32 = 0.05;
const JOINT_MARGIN: f32 = 0.0001;

struct SolePoint {
    foot: Vec3,
    ball: Vec3,
    ball_weight: f32,
}

impl SolePoint {
    const fn new(foot: [f32; 3], ball: [f32; 3], ball_weight: f32) -> Self {
        Self {
            foot: Vec3::from_array(foot),
            ball: Vec3::from_array(ball),
            ball_weight,
        }
    }
}

// Ball, toe and heel vertices sampled from the assembled model (ported from
// the original character_feet.rs).
const LEFT_SOLE: [SolePoint; 3] = [
    SolePoint::new(
        [-0.00717, -0.13004, 0.01563],
        [0.05413, 0.00616, 0.01106],
        0.97769,
    ),
    SolePoint::new(
        [0.01610, -0.15157, 0.02236],
        [0.07898, 0.02650, 0.01542],
        0.88565,
    ),
    SolePoint::new(
        [-0.08420, -0.04842, -0.00344],
        [-0.03817, -0.05963, 0.00041],
        0.79740,
    ),
];
const RIGHT_SOLE: [SolePoint; 3] = [
    SolePoint::new(
        [0.00712, 0.13041, -0.01220],
        [-0.05413, -0.00615, -0.01106],
        0.97043,
    ),
    SolePoint::new(
        [-0.01615, 0.15211, -0.01836],
        [-0.07899, -0.02647, -0.01541],
        0.87390,
    ),
    SolePoint::new(
        [0.08420, 0.04838, 0.00471],
        [0.03813, 0.05965, -0.00041],
        0.81230,
    ),
];

#[derive(Clone)]
struct FootBone {
    thigh: usize,
    calf: usize,
    foot: usize,
    ball: usize,
    sole: &'static [SolePoint; 3],
}

#[derive(Clone)]
struct FootRig {
    pelvis: usize,
    pelvis_parent: Option<usize>,
    pelvis_rest: Vec3,
    legs: [FootBone; 2],
}

struct RobeAttachment {
    model: ModelId,
    /// Pairs of robe and hero bones with matching parent chains.
    links: Vec<(usize, usize)>,
    poses: Vec<NodePose>,
    world: Vec<Mat4>,
    joint_sets: Vec<Vec<Mat4>>,
    parts: Vec<Part>,
}

fn armature_bones<'a>(model: &'a Model, armature: &str) -> Option<HashMap<&'a str, usize>> {
    let armature = model.nodes.iter().position(|node| node.name == armature)?;
    let root = model
        .nodes
        .iter()
        .position(|node| node.parent == Some(armature) && node.name == "root")?;
    let mut bones = HashMap::new();
    for (index, node) in model.nodes.iter().enumerate() {
        let mut ancestor = Some(index);
        while let Some(parent) = ancestor {
            if parent == root {
                bones.insert(node.name.as_str(), index);
                break;
            }
            ancestor = model.nodes[parent].parent;
        }
    }
    bones.get("pelvis")?;
    Some(bones)
}

fn robe_pose_links(hero: &Model, robe: &Model) -> Option<Vec<(usize, usize)>> {
    let hero_bones = armature_bones(hero, "Armature_Body_clean")?;
    let robe_bones = armature_bones(robe, "Armature_Халат_clean")?;
    let mut links = Vec::new();
    for (name, robe_index) in robe_bones {
        let Some(&hero_index) = hero_bones.get(name) else {
            continue;
        };
        if name != "root" {
            let hero_parent = hero.nodes[hero_index].parent?;
            let robe_parent = robe.nodes[robe_index].parent?;
            if hero.nodes[hero_parent].name != robe.nodes[robe_parent].name {
                return None;
            }
        }
        links.push((robe_index, hero_index));
    }
    links.sort_unstable();
    Some(links)
}

#[derive(Clone, Copy)]
struct ContactLeg {
    toe: usize,
    heel: usize,
    joints: [usize; 3],
}

#[derive(Clone, Copy)]
struct FloorProbe {
    height: f32,
    minimum: f32,
    joints: [usize; 3],
}

pub struct Character {
    pub model: ModelId,
    pub position: Vec3,
    pub yaw: f32,
    pub scale: f32,
    parts: Vec<Part>,
    animations: AnimationSet,
    motion: Motion,
    poses: Vec<NodePose>,
    blend_from: Option<Vec<NodePose>>,
    blend_elapsed: f32,
    blend_duration: f32,
    time: f32,
    speed: f32,
    looping: bool,
    animation: usize,
    world: Vec<Mat4>,
    joint_sets: Vec<Vec<Mat4>>,
    robe: Option<RobeAttachment>,
    feet: Option<FootRig>,
    chest: Option<(usize, usize)>,
    reaction_contacts: Option<[ContactLeg; 2]>,
    ground_seated: bool,
    reaction: Option<TouchReaction>,
}

struct AnimationSet {
    idle: usize,
    walk: usize,
    sit: usize,
}

impl Character {
    pub fn spawn(
        assets: &mut Assets,
        model_path: &Path,
        position: Vec3,
        yaw: f32,
        scale: f32,
    ) -> Result<Self> {
        let model_id = assets
            .load_model(model_path)
            .with_context(|| format!("loading character {}", model_path.display()))?;
        let outfit = outfit::prepare(assets, model_id);
        let model = assets.model(model_id);
        let find = |name: &str| {
            model
                .animations
                .iter()
                .position(|animation| animation.name == name)
        };
        let animations = AnimationSet {
            idle: find("anim_idle").context("character has no anim_idle clip")?,
            walk: find("anim_walk").context("character has no anim_walk clip")?,
            sit: find("anim_sit").context("character has no anim_sit clip")?,
        };
        if model.skins.is_empty() {
            bail!("character {} has no skin", model_path.display());
        }
        let mut skin_slots = std::collections::HashMap::new();
        let mut parts = Vec::new();
        for (node_index, node) in model.nodes.iter().enumerate() {
            if !node.visible {
                continue;
            }
            for primitive in &node.primitives {
                let skin = node.skin.map(|skin| {
                    if let Some(&slot) = skin_slots.get(&skin) {
                        slot
                    } else {
                        let slot = skin_slots.len();
                        skin_slots.insert(skin, slot);
                        slot
                    }
                });
                let primitive = outfit.primitive(primitive);
                parts.push(Part {
                    motion_id: astrae_render::MotionId::new(),
                    mesh: primitive.mesh,
                    material: primitive.material,
                    node: node_index,
                    skin,
                });
            }
        }
        let find_node = |name: &str| model.nodes.iter().position(|node| node.name == name);
        let feet = (|| {
            let pelvis = find_node("pelvis")?;
            let leg = |[thigh, calf, foot, ball]: [&str; 4], sole: &'static [SolePoint; 3]| {
                Some(FootBone {
                    thigh: find_node(thigh)?,
                    calf: find_node(calf)?,
                    foot: find_node(foot)?,
                    ball: find_node(ball)?,
                    sole,
                })
            };
            Some(FootRig {
                pelvis,
                pelvis_parent: model.nodes[pelvis].parent,
                pelvis_rest: model.nodes[pelvis].translation,
                legs: [
                    leg(["thigh_l", "calf_l", "foot_l", "ball_l"], &LEFT_SOLE)?,
                    leg(["thigh_r", "calf_r", "foot_r", "ball_r"], &RIGHT_SOLE)?,
                ],
            })
        })();
        let reaction_contacts = (|| {
            let leg = |[toe, heel, thigh, shin, foot]: [&str; 5]| {
                Some(ContactLeg {
                    toe: find_node(toe)?,
                    heel: find_node(heel)?,
                    joints: [find_node(thigh)?, find_node(shin)?, find_node(foot)?],
                })
            };
            Some([
                leg(["toe_L", "heel_02_L", "thigh_L", "shin_L", "foot_L"])?,
                leg(["toe_R", "heel_02_R", "thigh_R", "shin_R", "foot_R"])?,
            ])
        })();
        let count = model.nodes.len();
        let skeleton_count = model.skins.len();
        let joint_sets = vec![Vec::new(); skeleton_count];
        let poses = model.rest_pose();
        let mut character = Self {
            model: model_id,
            position,
            yaw,
            scale,
            parts,
            animations,
            motion: Motion::Idle,
            poses: poses.clone(),
            blend_from: None,
            blend_elapsed: 0.0,
            blend_duration: 0.0,
            time: 0.0,
            speed: 1.0,
            looping: true,
            animation: 0,
            world: vec![Mat4::IDENTITY; count],
            joint_sets,
            robe: None,
            feet,
            chest: find_node("spine_003").zip(find_node("spine_005")),
            reaction_contacts,
            ground_seated: false,
            reaction: None,
        };
        character.animation = character.animations.idle;
        character.looping = true;
        character.speed = 1.0;
        character.rebuild(assets);
        Ok(character)
    }

    pub fn has_robe(&self) -> bool {
        self.robe.is_some()
    }

    /// Measure the currently evaluated skeleton. Patients have toe/heel
    /// contacts, while the main character uses a weighted foot/ball sole.
    fn leg_floor_probes(&self) -> [Option<FloorProbe>; 2] {
        let root = self.root_matrix();
        std::array::from_fn(|index| {
            let (height, minimum, joints) = if let Some(rig) = &self.feet {
                let leg = &rig.legs[index];
                let foot = root * self.world[leg.foot];
                let ball = root * self.world[leg.ball];
                let mut lowest = f32::INFINITY;
                for point in leg.sole {
                    let position = foot
                        .transform_point3(point.foot)
                        .lerp(ball.transform_point3(point.ball), point.ball_weight);
                    lowest = lowest.min(position.y);
                }
                (lowest, SOLE_Y, [leg.thigh, leg.calf, leg.foot])
            } else {
                let leg = self.reaction_contacts?[index];
                let height =
                    |node: usize| root.transform_point3(self.world[node].w_axis.truncate()).y;
                (height(leg.toe).min(height(leg.heel)), FLOOR_Y, leg.joints)
            };
            height.is_finite().then_some(FloorProbe {
                height,
                minimum,
                joints,
            })
        })
    }

    /// Two-bone floor solve ported from the original `floor_rotations`: lift
    /// the ankle so toe/heel contacts meet the floor, preserving the foot's
    /// orientation and bending the knee instead of locking the whole leg.
    fn solve_floor_lift(
        &mut self,
        model: &astrae_assets::model::Model,
        root: Mat4,
        joints: [usize; 3],
        lift: f32,
    ) -> bool {
        let world = &self.world;
        let [thigh, calf, foot] = joints;
        let thigh_m = root * world[thigh];
        let calf_m = root * world[calf];
        let foot_m = root * world[foot];
        let thigh_position = thigh_m.w_axis.truncate();
        let calf_position = calf_m.w_axis.truncate();
        let foot_position = foot_m.w_axis.truncate();
        let upper = calf_position - thigh_position;
        let lower = foot_position - calf_position;
        let upper_length = upper.length();
        let lower_length = lower.length();
        if upper_length < 1e-5 || lower_length < 1e-5 {
            return false;
        }
        let Some(axis) = (foot_position - thigh_position).try_normalize() else {
            return false;
        };
        let target = foot_position + Vec3::Y * lift - thigh_position;
        let Some(direction) = target.try_normalize() else {
            return false;
        };
        let distance = target.length().clamp(
            (upper_length - lower_length).abs() + 0.0001,
            upper_length + lower_length - 0.0001,
        );
        let Some(pole) = upper.reject_from_normalized(axis).try_normalize() else {
            return false;
        };
        let pole = Quat::from_rotation_arc(axis, direction) * pole;
        let along = (upper_length * upper_length - lower_length * lower_length
            + distance * distance)
            / (2.0 * distance);
        let bend = (upper_length * upper_length - along * along)
            .max(0.0)
            .sqrt();
        let solved_upper = direction * along + pole * bend;
        let solved_lower = direction * distance - solved_upper;
        let thigh_rotation = Quat::from_rotation_arc(upper.normalize(), solved_upper.normalize())
            * rotation_of(thigh_m);
        let calf_rotation = Quat::from_rotation_arc(lower.normalize(), solved_lower.normalize())
            * rotation_of(calf_m);
        let ankle_rotation = rotation_of(foot_m);
        let parent_rotation = model.nodes[thigh]
            .parent
            .map(|parent| rotation_of(root * world[parent]))
            .unwrap_or(Quat::IDENTITY);
        self.poses[thigh].rotation = (parent_rotation.inverse() * thigh_rotation).normalize();
        self.poses[calf].rotation = (thigh_rotation.inverse() * calf_rotation).normalize();
        self.poses[foot].rotation = (calf_rotation.inverse() * ankle_rotation).normalize();
        true
    }

    pub fn touch_reaction(
        &mut self,
        assets: &Assets,
        contact: Option<crate::office::PatientContact>,
        pressing: bool,
        started: bool,
        strength: f32,
        dt: f32,
    ) {
        if !matches!(self.motion, Motion::Sit) {
            self.reaction = None;
            return;
        }
        let floors = self.leg_floor_probes();
        if !pressing
            && self.reaction.as_ref().is_none_or(TouchReaction::settled)
            && floors
                .iter()
                .flatten()
                .all(|foot| foot.height >= foot.minimum - 0.001)
        {
            return;
        }
        let Some(mut reaction) = self
            .reaction
            .take()
            .or_else(|| TouchReaction::bind(assets, self.model))
        else {
            return;
        };
        let root = self.root_matrix();
        reaction.step(
            &mut self.poses,
            &self.world,
            root,
            self.scale,
            contact.map(|hit| (hit.point, hit.normal)),
            contact.and_then(|hit| hit.bone),
            pressing,
            started,
            strength,
            dt,
        );
        // Measure again *after* the springs and keep each foot at least at its
        // animated height. Only upload the final corrected skinning palette.
        assets.write_world_matrices(self.model, &self.poses, &mut self.world);
        let mut solved = false;
        for (before, after) in floors.into_iter().zip(self.leg_floor_probes()) {
            let (Some(before), Some(after)) = (before, after) else {
                continue;
            };
            let lift = before.height.max(before.minimum) - after.height;
            if lift > 0.001 {
                solved |=
                    self.solve_floor_lift(assets.model(self.model), root, before.joints, lift);
            }
        }
        if solved {
            assets.write_world_matrices(self.model, &self.poses, &mut self.world);
        }
        // Fall back to the original animation if a degenerate chain cannot
        // be solved. Ordinary contact leaves the leg springs active.
        if self
            .leg_floor_probes()
            .iter()
            .flatten()
            .any(|p| p.height < p.minimum - 0.002)
        {
            reaction.clear_legs(&mut self.poses);
            assets.write_world_matrices(self.model, &self.poses, &mut self.world);
        }
        self.update_joints(assets);
        self.reaction = Some(reaction);
    }

    /// Raycast the current skinned pose. Vertices are skinned on the CPU and
    /// triangles are tested with Möller–Trumbore; returns the nearest hit.
    pub fn raycast(
        &self,
        assets: &Assets,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
    ) -> Option<MeshHit> {
        let direction = direction.normalize_or_zero();
        if direction == Vec3::ZERO || max_distance <= 0.0 {
            return None;
        }
        let root = self.root_matrix();
        let model = assets.model(self.model);
        let ray = crate::picking::Ray { origin, direction };
        let mut limit = max_distance;
        let mut best = None;
        for part in &self.parts {
            let joints = part.skin.map(|slot| self.joint_sets[slot].as_slice());
            let transform = if joints.is_some() {
                root
            } else {
                root * self.world[part.node]
            };
            let Some(hit) = ray.mesh(assets, part.mesh, transform, joints, true, limit) else {
                continue;
            };
            limit = hit.distance;
            let joint_node = match part.skin {
                Some(skin) => hit
                    .joint
                    .and_then(|j| model.skins[skin].joints.get(j).copied()),
                None => Some(part.node),
            };
            best = Some(MeshHit {
                point: origin + direction * limit,
                normal: hit.normal,
                #[cfg(test)]
                distance: limit,
                joint_node,
            });
        }
        best
    }

    #[cfg(test)]
    pub fn max_reaction_angle(&self) -> f32 {
        self.reaction
            .as_ref()
            .map(TouchReaction::max_angle)
            .unwrap_or(0.0)
    }

    /// Keep grounding the feet while sitting (low seats such as the toilet).
    pub fn set_ground_seated(&mut self, enabled: bool) {
        self.ground_seated = enabled;
    }

    /// Attach a skinned garment whose bones share names with the character's
    /// skeleton (the authored robe uses the hero's pelvis/spine/limb chain).
    pub fn wear_robe(&mut self, assets: &mut Assets, path: &Path) -> Result<()> {
        if self.robe.is_some() {
            return Ok(());
        }
        let model_id = outfit::load_robe(assets, path)
            .with_context(|| format!("loading robe {}", path.display()))?;
        let robe_model = assets.model(model_id);
        let links = robe_pose_links(assets.model(self.model), robe_model)
            .context("the authored hero and robe skeletons do not match")?;
        let mut parts = Vec::new();
        for (node_index, node) in robe_model.nodes.iter().enumerate() {
            if !node.visible {
                continue;
            }
            for primitive in &node.primitives {
                parts.push(Part {
                    motion_id: astrae_render::MotionId::new(),
                    mesh: primitive.mesh,
                    material: primitive.material,
                    node: node_index,
                    skin: node.skin,
                });
            }
        }
        anyhow::ensure!(
            parts.iter().any(|part| part.skin.is_some()
                && assets.pbr_material(part.material).name == "RobeMaterial"),
            "the authored skinned robe surface is missing"
        );
        let skins = robe_model.skins.len();
        self.robe = Some(RobeAttachment {
            model: model_id,
            links,
            poses: robe_model.rest_pose(),
            world: Vec::new(),
            joint_sets: vec![Vec::new(); skins],
            parts,
        });
        self.rebuild(assets);
        Ok(())
    }

    #[cfg(test)]
    pub fn motion(&self) -> Motion {
        self.motion
    }

    pub fn set_motion(&mut self, motion: Motion, assets: &Assets) {
        if motion == self.motion {
            if let Motion::Walk(speed) = motion {
                self.speed = normalized_walk_speed(speed);
            }
            return;
        }
        let (animation, looping, speed, blend) = match motion {
            Motion::Idle => (self.animations.idle, true, 1.0, 0.18),
            Motion::Walk(speed) => (
                self.animations.walk,
                true,
                normalized_walk_speed(speed),
                0.18,
            ),
            Motion::Sit => (self.animations.sit, false, 1.8, 0.18),
            Motion::Stand => (self.animations.idle, true, 1.0, 0.65),
        };
        self.motion = motion;
        if !matches!(motion, Motion::Sit) {
            self.ground_seated = false;
        }
        if animation == self.animation && self.looping == looping {
            self.speed = speed;
            return;
        }
        self.blend_from = Some(self.poses.clone());
        self.blend_elapsed = 0.0;
        self.blend_duration = blend;
        self.animation = animation;
        self.looping = looping;
        self.speed = speed;
        self.time = 0.0;
        let _ = assets;
    }

    pub fn advance(&mut self, dt: f32, assets: &Assets) {
        let model = assets.model(self.model);
        let duration = model.animation_duration(self.animation);
        self.time += dt * self.speed;
        if duration > 0.0 {
            if self.looping {
                self.time %= duration;
            } else if self.time > duration {
                self.time = duration;
            }
        }
        model.reset_pose(&mut self.poses);
        model.sample_animation(self.animation, self.time, &mut self.poses);
        if let Some(from) = self.blend_from.as_ref() {
            self.blend_elapsed += dt;
            let alpha = if self.blend_duration > 0.0 {
                (self.blend_elapsed / self.blend_duration).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let smoothed = alpha * alpha * (3.0 - 2.0 * alpha);
            for (from, to) in from.iter().zip(&mut self.poses) {
                to.translation = from.translation.lerp(to.translation, smoothed);
                to.rotation = from
                    .rotation
                    .normalize()
                    .slerp(to.rotation.normalize(), smoothed);
                to.scale = from.scale.lerp(to.scale, smoothed);
            }
        }
        if self.blend_from.is_some() && self.blend_elapsed >= self.blend_duration {
            self.blend_from = None;
        }
        if (!matches!(self.motion, Motion::Sit) || self.ground_seated)
            && let Some(rig) = self.feet.clone()
        {
            self.ground_feet(assets, &rig);
        }
        self.rebuild(assets);
    }

    /// Ground the feet: drop the pelvis within reach and solve the two-bone
    /// leg IK so the supporting soles meet the floor. Ported from the original
    /// `character_feet.rs`, performed in model space scaled by `self.scale`.
    fn ground_feet(&mut self, assets: &Assets, rig: &FootRig) {
        self.poses[rig.pelvis].translation = rig.pelvis_rest;
        assets.write_world_matrices(self.model, &self.poses, &mut self.world);
        let world = &self.world;
        let scale = self.scale.max(1e-4);
        let target = (SOLE_Y - self.position.y) / scale;
        let margin = JOINT_MARGIN / scale;
        let max_drop = MAX_PELVIS_DROP / scale;
        let poses: [LegPose; 2] = std::array::from_fn(|i| LegPose::read(&rig.legs[i], world));
        let [left, right] = [&poses[0], &poses[1]];
        let lowest = left.sole_y.min(right.sole_y);
        let offsets = [left, right].map(|pose| {
            let lift = ((pose.sole_y - lowest - 0.008 / scale) / (0.027 / scale)).clamp(0.0, 1.0);
            let contact = 1.0 - lift * lift * (3.0 - 2.0 * lift);
            let gap = target - pose.sole_y;
            gap.max(gap * contact)
        });
        let drop = left
            .pelvis_drop(offsets[0], margin)
            .max(right.pelvis_drop(offsets[1], margin))
            .min(max_drop);
        if drop > 0.0 {
            let parent = rig
                .pelvis_parent
                .map(|index| world[index])
                .unwrap_or(Mat4::IDENTITY);
            self.poses[rig.pelvis].translation +=
                parent.inverse().transform_vector3(Vec3::NEG_Y * drop);
        }
        let pelvis_rotation = rotation_of(world[rig.pelvis]);
        let forward = Vec3::Z;
        for (index, leg) in rig.legs.iter().enumerate() {
            if offsets[index].abs() + drop < 1e-6 {
                continue;
            }
            let rotations =
                poses[index].solve(offsets[index], drop, pelvis_rotation, forward, margin);
            self.poses[leg.thigh].rotation = rotations[0];
            self.poses[leg.calf].rotation = rotations[1];
            self.poses[leg.foot].rotation = rotations[2];
        }
    }

    #[cfg(test)]
    fn lowest_contact(&self) -> Option<f32> {
        self.leg_floor_probes()
            .into_iter()
            .flatten()
            .map(|p| p.height)
            .reduce(f32::min)
    }

    fn rebuild(&mut self, assets: &Assets) {
        assets.write_world_matrices(self.model, &self.poses, &mut self.world);
        self.update_joints(assets);
    }

    fn update_joints(&mut self, assets: &Assets) {
        let model = assets.model(self.model);
        for (index, set) in self.joint_sets.iter_mut().enumerate() {
            model.write_joint_matrices(index, &self.world, set);
        }
        if let Some(robe) = self.robe.as_mut() {
            let robe_model = assets.model(robe.model);
            for &(robe_bone, hero_bone) in &robe.links {
                robe.poses[robe_bone] = self.poses[hero_bone];
            }
            assets.write_world_matrices(robe.model, &robe.poses, &mut robe.world);
            for (index, set) in robe.joint_sets.iter_mut().enumerate() {
                robe_model.write_joint_matrices(index, &robe.world, set);
            }
        }
    }

    pub fn root_matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            Vec3::splat(self.scale),
            Quat::from_rotation_y(self.yaw),
            self.position,
        )
    }

    pub fn chest_center(&self) -> Option<Vec3> {
        let (lower, upper) = self.chest?;
        let center = (self.world[lower].w_axis + self.world[upper].w_axis).truncate() * 0.5;
        Some(self.root_matrix().transform_point3(center))
    }

    /// Test in actor space so a turn, scale change or touch reaction moves the
    /// listening region with the animated thoracic spine.
    pub fn on_chest(&self, world_point: Vec3) -> bool {
        let Some((lower, upper)) = self.chest else {
            return false;
        };
        let point = self.root_matrix().inverse().transform_point3(world_point);
        let lower = self.world[lower].w_axis.truncate();
        let upper = self.world[upper].w_axis.truncate();
        let Some(up) = (upper - lower).try_normalize() else {
            return false;
        };
        let Some(right) = (Vec3::X - up * up.x).try_normalize() else {
            return false;
        };
        let forward = right.cross(up);
        let delta = point - (lower + upper) * 0.5;
        delta.dot(right).abs() < 0.105
            && delta.dot(up).abs() < lower.distance(upper) * 0.5 + 0.025
            && delta.dot(forward).abs() < 0.125
    }

    /// Append this character's primitives to a render list. Joint palettes are
    /// borrowed from `self`, so the caller must build the list after advancing.
    pub fn append_objects<'a>(&'a self, out: &mut Vec<PbrObject<'a>>) {
        let root = self.root_matrix();
        for part in &self.parts {
            let transform = match part.skin {
                Some(_) => root,
                None => root * self.world[part.node],
            };
            let object =
                PbrObject::new(part.mesh, part.material, transform).track_motion(part.motion_id);
            match part.skin {
                Some(slot) => out.push(object.skinned(&self.joint_sets[slot])),
                None => out.push(object),
            }
        }
        if let Some(robe) = &self.robe {
            for part in &robe.parts {
                let transform = match part.skin {
                    Some(_) => root,
                    None => root * robe.world[part.node],
                };
                let object = PbrObject::new(part.mesh, part.material, transform)
                    .track_motion(part.motion_id);
                match part.skin {
                    Some(slot) => out.push(object.skinned(&robe.joint_sets[slot])),
                    None => out.push(object),
                }
            }
        }
    }
}

fn rotation_of(matrix: Mat4) -> Quat {
    let (_, rotation, _) = matrix.to_scale_rotation_translation();
    rotation.normalize()
}

/// World-space (model-space) leg pose used by the foot IK solver.
struct LegPose {
    thigh: Mat4,
    calf: Mat4,
    foot: Mat4,
    sole_y: f32,
}

impl LegPose {
    fn read(leg: &FootBone, world: &[Mat4]) -> Self {
        let foot = world[leg.foot];
        let ball = world[leg.ball];
        let sole_y = leg
            .sole
            .iter()
            .map(|point| {
                foot.transform_point3(point.foot)
                    .lerp(ball.transform_point3(point.ball), point.ball_weight)
                    .y
            })
            .fold(f32::INFINITY, f32::min);
        Self {
            thigh: world[leg.thigh],
            calf: world[leg.calf],
            foot,
            sole_y,
        }
    }

    fn pelvis_drop(&self, offset: f32, margin: f32) -> f32 {
        let hip = self.thigh.w_axis.truncate();
        let knee = self.calf.w_axis.truncate();
        let ankle = self.foot.w_axis.truncate();
        let reach = hip.distance(knee) + knee.distance(ankle) - margin;
        let hip_xz = glam::Vec2::new(hip.x, hip.z);
        let ankle_xz = glam::Vec2::new(ankle.x, ankle.z);
        let xz_distance_sq = hip_xz.distance_squared(ankle_xz);
        let vertical_reach = (reach * reach - xz_distance_sq).max(0.0).sqrt();
        (hip.y - (ankle.y + offset) - vertical_reach).max(0.0)
    }

    fn solve(&self, offset: f32, drop: f32, pelvis: Quat, forward: Vec3, margin: f32) -> [Quat; 3] {
        let hip = self.thigh.w_axis.truncate();
        let knee = self.calf.w_axis.truncate();
        let ankle = self.foot.w_axis.truncate();
        let upper = knee - hip;
        let lower = ankle - knee;
        let upper_length = upper.length();
        let lower_length = lower.length();
        let axis = (ankle - hip).normalize();
        let to_target = ankle - hip + Vec3::Y * (offset + drop);
        let direction = to_target.normalize_or(axis);
        let distance = to_target.length().clamp(
            (upper_length - lower_length).abs() + margin,
            upper_length + lower_length - margin,
        );
        let pole = upper
            .reject_from_normalized(axis)
            .try_normalize()
            .unwrap_or_else(|| forward.reject_from_normalized(axis).normalize());
        let pole = Quat::from_rotation_arc(axis, direction) * pole;
        let along = (upper_length * upper_length - lower_length * lower_length
            + distance * distance)
            / (2.0 * distance);
        let bend = (upper_length * upper_length - along * along)
            .max(0.0)
            .sqrt();
        let solved_upper = direction * along + pole * bend;
        let solved_lower = direction * distance - solved_upper;
        let thigh_rotation = rotation_of(self.thigh);
        let calf_rotation = rotation_of(self.calf);
        let foot_rotation = rotation_of(self.foot);
        let thigh =
            Quat::from_rotation_arc(upper.normalize(), solved_upper.normalize()) * thigh_rotation;
        let calf =
            Quat::from_rotation_arc(lower.normalize(), solved_lower.normalize()) * calf_rotation;
        [
            (pelvis.inverse() * thigh).normalize(),
            (thigh.inverse() * calf).normalize(),
            (calf.inverse() * foot_rotation).normalize(),
        ]
    }
}

fn normalized_walk_speed(speed: f32) -> f32 {
    if speed.is_finite() {
        speed.clamp(0.35, 1.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod garment_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stethoscope_follows_the_animated_spine_and_excludes_head_and_limbs() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        for id in [1, 4, 3] {
            let mut actor = Character::spawn(
                &mut assets,
                &root.join(format!("scenes/npc/npc_{id}.glb")),
                Vec3::new(2.0, 0.3, -1.0),
                0.7,
                1.7,
            )
            .unwrap();
            actor.set_motion(Motion::Sit, &assets);
            actor.advance(0.65, &assets);
            let (lower, upper) = actor.chest.expect("patient chest bones");
            let mid = (actor.world[lower].w_axis + actor.world[upper].w_axis).truncate() * 0.5;
            let world = |offset| actor.root_matrix().transform_point3(mid + offset);
            assert!(actor.on_chest(world(Vec3::new(0.06, 0.0, 0.08))));
            for offset in [
                Vec3::Y * 0.35,
                Vec3::X * 0.3,
                -Vec3::Y * 0.35,
                Vec3::Z * 0.3,
            ] {
                assert!(!actor.on_chest(world(offset)));
            }
        }
    }

    #[test]
    fn skinned_raycast_hits_the_seated_patient_and_returns_a_bone() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut patient = Character::spawn(
            &mut assets,
            &root.join("scenes/npc/npc_1.glb"),
            Vec3::ZERO,
            0.0,
            1.7,
        )
        .unwrap();
        patient.set_motion(Motion::Sit, &assets);
        patient.advance(0.6, &assets);
        let origin = Vec3::new(0.0, 0.9, 3.0);
        let hit = patient
            .raycast(&assets, origin, Vec3::new(0.0, 0.0, -1.0), 10.0)
            .expect("a ray from the front hits the seated patient");
        assert!(
            hit.distance > 0.5 && hit.distance < 3.0,
            "distance {}",
            hit.distance
        );
        assert!(hit.point.distance(origin) < 3.0);
        assert!(hit.normal.is_finite() && hit.normal.length() > 0.9);
        assert!(hit.joint_node.is_some(), "the hit reports a skeleton joint");
        assert!(
            patient
                .raycast(&assets, origin, Vec3::new(0.0, 1.0, 0.0), 10.0)
                .is_none(),
            "a ray aimed above the patient misses"
        );
    }

    #[test]
    fn ragdoll_leg_reaction_keeps_the_feet_above_the_floor() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut patient = Character::spawn(
            &mut assets,
            &root.join("scenes/npc/npc_1.glb"),
            Vec3::ZERO,
            0.0,
            1.7,
        )
        .unwrap();
        patient.set_motion(Motion::Sit, &assets);
        patient.advance(0.8, &assets);
        let foot_node = patient.reaction_contacts.expect("toe/heel contacts")[0].toe;
        let contact = patient
            .root_matrix()
            .transform_point3(patient.world[foot_node].w_axis.truncate());
        for _ in 0..60 {
            patient.touch_reaction(
                &assets,
                Some(crate::office::PatientContact {
                    point: contact,
                    normal: Vec3::X,
                    chest: false,
                    bone: None,
                }),
                true,
                true,
                1.0,
                1.0 / 60.0,
            );
        }
        let lowest = patient
            .lowest_contact()
            .expect("the NPC has toe/heel contact bones");
        assert!(
            lowest >= -0.003,
            "the leg reaction does not push the foot bones through the floor, lowest={lowest}"
        );
    }

    #[test]
    fn pressure_preserves_the_animated_foot_height_and_lateral_recoil() {
        let mut assets = Assets::default();
        let mut patient = Character::spawn(
            &mut assets,
            &crate::test_assets_root().join("scenes/npc/npc_1.glb"),
            Vec3::Y * 0.06,
            0.0,
            1.7,
        )
        .unwrap();
        patient.set_motion(Motion::Sit, &assets);
        patient.advance(0.8, &assets);
        let foot = patient.reaction_contacts.unwrap()[0];
        let mut lateral = 0.0_f32;
        let mut angle = 0.0_f32;
        let contact_point = |patient: &Character| {
            patient
                .root_matrix()
                .transform_point3(patient.world[foot.toe].w_axis.truncate())
        };
        for frame in 0..60 {
            patient.advance(1.0 / 60.0, &assets);
            let start = contact_point(&patient);
            let before = patient.leg_floor_probes()[0].unwrap().height;
            patient.touch_reaction(
                &assets,
                Some(crate::office::PatientContact {
                    point: start,
                    normal: Vec3::new(0.5, 1.0, 0.0).normalize(),
                    chest: false,
                    bone: Some(foot.toe),
                }),
                true,
                frame == 0,
                1.0,
                1.0 / 60.0,
            );
            let after = patient.leg_floor_probes()[0].unwrap().height;
            assert!(after > before - 0.002, "frame {frame}: {before} -> {after}");
            angle = angle.max(patient.max_reaction_angle());
            lateral = lateral.max((contact_point(&patient) - start).x.abs());
        }
        assert!(
            angle > 0.01 && lateral > 0.001,
            "angle {angle}, lateral {lateral}"
        );
    }

    #[test]
    fn floor_ik_lifts_sunken_feet_back_to_the_floor() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut patient = Character::spawn(
            &mut assets,
            &root.join("scenes/npc/npc_1.glb"),
            Vec3::new(0.0, -0.025, 0.0),
            0.0,
            1.7,
        )
        .unwrap();
        patient.set_motion(Motion::Sit, &assets);
        patient.advance(0.8, &assets);
        let before = patient.lowest_contact().unwrap();
        assert!(
            before < -0.005,
            "the test pose starts below the floor: {before}"
        );
        for _ in 0..12 {
            patient.touch_reaction(&assets, None, false, false, 0.0, 1.0 / 60.0);
        }
        let after = patient.lowest_contact().unwrap();
        assert!(
            after > before + 0.01 && after >= -0.004,
            "the two-bone floor solve lifts the feet ({before} -> {after})"
        );
    }

    #[test]
    fn standing_and_walking_keep_the_lowest_sole_on_the_floor() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut character = Character::spawn(
            &mut assets,
            &root.join("scenes/character/assembled.glb"),
            Vec3::new(0.0, 0.0, 0.0),
            0.0,
            1.5,
        )
        .unwrap();
        character.advance(0.8, &assets);
        let idle = character.lowest_contact().unwrap();
        assert!(
            (idle - SOLE_Y).abs() < 0.004,
            "idle lowest sole {idle} should touch the floor"
        );
        character.set_motion(Motion::Walk(0.8), &assets);
        let mut lowest = f32::INFINITY;
        let mut highest = f32::NEG_INFINITY;
        for _ in 0..60 {
            character.advance(1.0 / 60.0, &assets);
            let sole = character.lowest_contact().unwrap();
            lowest = lowest.min(sole);
            highest = highest.max(sole);
        }
        assert!(
            lowest > -0.01 && highest < 0.03,
            "walking soles stay near the floor ({lowest}..{highest})"
        );
    }

    #[test]
    fn robe_attaches_to_the_hero_skeleton_and_animates_with_it() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut character = Character::spawn(
            &mut assets,
            &root.join("scenes/character/assembled.glb"),
            Vec3::ZERO,
            0.0,
            1.5,
        )
        .unwrap();
        assert!(!character.has_robe());
        let hero_objects = {
            let mut objects = Vec::new();
            character.append_objects(&mut objects);
            objects.len()
        };
        character
            .wear_robe(&mut assets, &root.join(ROBE_ASSET))
            .expect("robe loads after attribute sanitising");
        assert!(character.has_robe());
        character.set_motion(Motion::Walk(0.8), &assets);
        character.advance(0.5, &assets);
        let robe_objects = {
            let mut objects = Vec::new();
            character.append_objects(&mut objects);
            objects.len()
        };
        assert!(robe_objects > hero_objects, "robe primitives are rendered");
        let robe = character.robe.as_ref().unwrap();
        let robe_model = assets.model(robe.model);
        let &(robe_pelvis, hero_pelvis) = robe
            .links
            .iter()
            .find(|(node, _)| robe_model.nodes[*node].name == "pelvis")
            .expect("pelvis has a pose link");
        assert_eq!(
            robe.poses[robe_pelvis].rotation,
            character.poses[hero_pelvis].rotation,
        );
        assert!(robe.joint_sets.iter().any(|joints| !joints.is_empty()));
    }

    #[test]
    fn assembled_character_loads_clips_and_animates() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut character = Character::spawn(
            &mut assets,
            &root.join("scenes/character/assembled.glb"),
            Vec3::ZERO,
            0.0,
            1.5,
        )
        .expect("character loads");
        assert_eq!(character.animations.idle, 0);
        character.set_motion(Motion::Walk(0.8), &assets);
        character.advance(0.5, &assets);
        assert!(!character.world.is_empty());
        assert!(character.joint_sets.iter().any(|joints| !joints.is_empty()));
        let model = assets.model(character.model);
        assert!(model.animation_duration(character.animations.walk) > 1.0);
    }
}

#[cfg(test)]
mod dump_tests {
    use super::*;

    fn skinned_min_y(ch: &Character, assets: &Assets) -> f32 {
        let mut min_y = f32::INFINITY;
        let root = ch.root_matrix();
        for part in &ch.parts {
            let mesh = assets.model_mesh(part.mesh);
            let Some(palette) = part.skin.and_then(|slot| ch.joint_sets.get(slot)) else {
                continue;
            };
            for v in &mesh.vertices {
                let mut skin = Mat4::ZERO;
                for slot in 0..4 {
                    let w = v.weights[slot];
                    if w > 0.0
                        && let Some(m) = palette.get(v.joints[slot] as usize)
                    {
                        skin += *m * w;
                    }
                }
                let p = root.transform_point3(skin.transform_point3(Vec3::from_array(v.position)));
                min_y = min_y.min(p.y);
            }
        }
        min_y
    }

    #[test]
    fn dump_geometry() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        for npc in ["npc_1", "npc_2", "npc_3", "npc_4"] {
            let mut p = Character::spawn(
                &mut assets,
                &root.join(format!("scenes/npc/{npc}.glb")),
                Vec3::ZERO,
                0.0,
                1.7,
            )
            .unwrap();
            p.set_motion(Motion::Sit, &assets);
            let mut rows = vec![];
            for _i in 0..60 {
                p.advance(0.8 / 60.0, &assets);
                let m = skinned_min_y(&p, &assets);
                let contacts = p.lowest_contact().unwrap();
                rows.push((m, contacts));
            }
            let mesh_min = rows.iter().map(|r| r.0).fold(f32::INFINITY, f32::min);
            let contact_min = rows.iter().map(|r| r.1).fold(f32::INFINITY, f32::min);
            let contact_max = rows.iter().map(|r| r.1).fold(f32::NEG_INFINITY, f32::max);
            println!(
                "{npc}: mesh_min_y={mesh_min:.4} contact_min={contact_min:.4} contact_max={contact_max:.4}"
            );
        }

        // downward press on patient leg
        let mut patient = Character::spawn(
            &mut assets,
            &root.join("scenes/npc/npc_1.glb"),
            Vec3::ZERO,
            0.0,
            1.7,
        )
        .unwrap();
        patient.set_motion(Motion::Sit, &assets);
        patient.advance(0.8, &assets);
        let node_map: std::collections::HashMap<String, usize> = assets
            .model(patient.model)
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.name.clone(), i))
            .collect();
        for (target, normal) in [
            ("thigh_L", Vec3::NEG_Y),
            ("shin_L", Vec3::NEG_Y),
            ("foot_L", Vec3::Y),
            ("foot_L", Vec3::NEG_Y),
            ("thigh_L", Vec3::X),
        ] {
            let mut c = Character::spawn(
                &mut assets,
                &root.join("scenes/npc/npc_1.glb"),
                Vec3::ZERO,
                0.0,
                1.7,
            )
            .unwrap();
            c.set_motion(Motion::Sit, &assets);
            c.advance(0.8, &assets);
            let node_idx = node_map[target];
            let base = c
                .root_matrix()
                .transform_point3(c.world[node_idx].w_axis.truncate());
            let contact = base + Vec3::new(0.02, 0.0, 0.10);
            let mut min = f32::INFINITY;
            let mut max_angle = 0.0f32;
            let start = c.lowest_contact().unwrap();
            for step in 0..120 {
                c.touch_reaction(
                    &assets,
                    Some(crate::office::PatientContact {
                        point: contact,
                        normal,
                        chest: false,
                        bone: Some(node_idx),
                    }),
                    true,
                    step == 0,
                    1.0,
                    1.0 / 60.0,
                );
                min = min.min(c.lowest_contact().unwrap());
                max_angle = max_angle.max(c.max_reaction_angle());
            }
            println!(
                "press {target} normal={normal:?}: start={start:.4} min={min:.4} end={:.4} max_angle={max_angle:.3}",
                c.lowest_contact().unwrap()
            );
        }
    }
}
