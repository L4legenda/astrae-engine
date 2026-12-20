//! Local-space rig, limb IK and trunk controls adapted from bevy-editor.
//! Nodes keep their original model index even when parents follow children in a GLB.
use astrae_assets::model::{Model, NodePose as Transform};
#[cfg(test)]
use glam::EulerRot;
use glam::{Affine3A, Quat, Vec3};
use std::collections::{BTreeMap, HashMap, HashSet};
mod ik;
mod pose;
mod trunk;
pub(super) use ik::{Effector, Reach};
pub(super) use pose::{Part, Preset, Side, clamp_offset};
pub(super) use trunk::{Bend, Trunk};
pub(super) type Rotations = BTreeMap<String, [f32; 4]>;

pub(super) fn valid(rotations: &Rotations) -> bool {
    rotations.len() <= 4096
        && rotations.iter().all(|(path, rotation)| {
            !path.is_empty() && path.len() <= 4096 && Quat::from_array(*rotation).is_normalized()
        })
}

struct Node {
    entity: usize,
    parent: Option<usize>,
    rest: Transform,
    key: String,
    name: String,
    joint: bool,
}

#[derive(Default)]
pub(super) struct Rig {
    nodes: Vec<Node>,
    limbs: Vec<ik::Limb>,
    chains: Vec<trunk::Chain>,
}

pub(super) struct Joint<'a> {
    pub key: &'a str,
    pub name: &'a str,
    /// Readable Russian name such as «Левый локоть».
    pub label: String,
    pub part: Part,
    pub side: Side,
    /// Index of the nearest displayed ancestor in the returned list.
    pub parent: Option<usize>,
    pub position: Vec3,
    pub effector: Option<Effector>,
    /// Torso or head control carried by this joint.
    pub trunk: Option<Trunk>,
    /// Converts the saved rotation offset from rest into model space.
    pub basis: Quat,
}

struct JointTransform {
    affine: Affine3A,
    rotation: Quat,
}

impl Rig {
    pub(super) fn new(model: &Model) -> Self {
        let joints: HashSet<_> = model
            .skins
            .iter()
            .flat_map(|s| s.joints.iter().copied())
            .collect();
        if joints.is_empty() {
            return Self::default();
        }
        let mut children = vec![Vec::new(); model.nodes.len() + 1];
        for (index, node) in model.nodes.iter().enumerate() {
            children[node.parent.unwrap_or(model.nodes.len())].push(index);
        }
        let mut nodes: Vec<Node> = Vec::with_capacity(model.nodes.len());
        let mut pending: Vec<_> = children[model.nodes.len()]
            .iter()
            .copied()
            .enumerate()
            .rev()
            .map(|(sibling, node)| (node, None, sibling))
            .collect();
        let poses = model.rest_pose();
        while let Some((entity, parent, sibling)) = pending.pop() {
            let name = &model.nodes[entity].name;
            let prefix = parent.map_or("", |i: usize| nodes[i].key.as_str());
            let key = format!("{prefix}/{sibling}:{}:{name}", name.len());
            let index = nodes.len();
            nodes.push(Node {
                entity,
                parent,
                rest: poses[entity],
                key,
                name: name.clone(),
                joint: joints.contains(&entity),
            });
            pending.extend(
                children[entity]
                    .iter()
                    .copied()
                    .enumerate()
                    .rev()
                    .map(|(sibling, child)| (child, Some(index), sibling)),
            );
        }
        Self::from_nodes(nodes)
    }
    pub(super) fn pose(&self, model: &Model, rotations: &Rotations) -> Vec<Transform> {
        let mut result = model.rest_pose();
        for n in &self.nodes {
            result[n.entity] = Self::local(n, rotations);
        }
        result
    }
}
impl Rig {
    fn from_nodes(nodes: Vec<Node>) -> Self {
        let limbs = ik::Limb::find(&nodes);
        let chains = trunk::Chain::find(&nodes);
        Self {
            nodes,
            limbs,
            chains,
        }
    }

    pub(super) fn contains_pose(&self, rotations: &Rotations) -> bool {
        rotations
            .keys()
            .all(|key| self.nodes.iter().any(|node| node.joint && &node.key == key))
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.nodes.iter().any(|node| node.joint)
    }

    fn local(node: &Node, rotations: &Rotations) -> Transform {
        let mut local = node.rest;
        if node.joint
            && let Some(rotation) = rotations.get(&node.key)
        {
            local.rotation *= Quat::from_array(*rotation);
        }
        local
    }

    fn transforms(&self, rotations: &Rotations) -> Vec<JointTransform> {
        let mut transforms: Vec<JointTransform> = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            let local = Self::local(node, rotations);
            let transform = if let Some(parent) = node.parent {
                JointTransform {
                    affine: transforms[parent].affine
                        * Affine3A::from_scale_rotation_translation(
                            local.scale,
                            local.rotation,
                            local.translation,
                        ),
                    rotation: transforms[parent].rotation * local.rotation,
                }
            } else {
                JointTransform {
                    affine: Affine3A::from_scale_rotation_translation(
                        local.scale,
                        local.rotation,
                        local.translation,
                    ),
                    rotation: local.rotation,
                }
            };
            transforms.push(transform);
        }
        transforms
    }

    pub(super) fn joints(&self, rotations: &Rotations) -> Vec<Joint<'_>> {
        let transforms = self.transforms(rotations);
        let mut shown: Vec<Option<usize>> = vec![None; self.nodes.len()];
        let mut joints: Vec<Joint<'_>> = Vec::new();
        let mut spine = 0;
        for (index, (node, transform)) in self.nodes.iter().zip(&transforms).enumerate() {
            let part = pose::part(&node.name);
            // Leaves only mark bone ends, and the floor root duplicates the
            // model's own transform tools.
            if !node.joint
                || part == Part::Root
                || node.name.ends_with("_leaf")
                || node.name.ends_with("_leaf_l")
                || node.name.ends_with("_leaf_r")
            {
                continue;
            }
            let side = pose::side(&node.name);
            let ordinal = if part == Part::Spine {
                spine += 1;
                spine - 1
            } else {
                0
            };
            shown[index] = Some(joints.len());
            joints.push(Joint {
                key: &node.key,
                name: &node.name,
                label: pose::label(&node.name, part, side, ordinal),
                part,
                side,
                parent: std::iter::successors(node.parent, |i| self.nodes[*i].parent)
                    .find_map(|i| shown[i]),
                // The head handle is drawn where it is dragged.
                position: self
                    .chains
                    .iter()
                    .find(|c| c.handle == index && c.kind == Trunk::Head)
                    .and_then(|c| self.head_point(c.handle, &transforms))
                    .unwrap_or(transform.affine.translation.into()),
                effector: self
                    .limbs
                    .iter()
                    .find(|limb| limb.tip == index)
                    .map(|limb| limb.kind),
                trunk: self
                    .chains
                    .iter()
                    .find(|chain| chain.handle == index)
                    .map(|chain| chain.kind)
                    .or((part == Part::Pelvis).then_some(Trunk::Hips)),
                basis: node
                    .parent
                    .map_or(Quat::IDENTITY, |index| transforms[index].rotation)
                    * node.rest.rotation,
            });
        }
        joints
    }
}

#[cfg(test)]
trait Fixtures: Sized {
    const IDENTITY: Self;
    fn from_xyz(x: f32, y: f32, z: f32) -> Self {
        Self::from_translation(Vec3::new(x, y, z))
    }
    fn from_translation(t: Vec3) -> Self;
    fn from_rotation(q: Quat) -> Self {
        Self::IDENTITY.with_rotation(q)
    }
    fn with_rotation(self, q: Quat) -> Self;
    fn with_scale(self, s: Vec3) -> Self;
    fn transform_point(self, p: Vec3) -> Vec3;
    fn compute_affine(self) -> Affine3A;
}
#[cfg(test)]
impl Fixtures for Transform {
    const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };
    fn from_translation(translation: Vec3) -> Self {
        Self {
            translation,
            ..Self::IDENTITY
        }
    }
    fn with_rotation(self, rotation: Quat) -> Self {
        Self { rotation, ..self }
    }
    fn with_scale(self, scale: Vec3) -> Self {
        Self { scale, ..self }
    }
    fn compute_affine(self) -> Affine3A {
        Affine3A::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
    fn transform_point(self, p: Vec3) -> Vec3 {
        self.rotation * (self.scale * p) + self.translation
    }
}
