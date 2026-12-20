//! Rigify-style torso and head controls. Dragging the chest bends the whole
//! spine in one smooth curve while the neck keeps its world orientation, so
//! the head goes on looking where it looked. Dragging the head bends neck and
//! head together. A ring on either control spreads its turn over the same
//! chain. All results are ordinary local rotation offsets.
use super::ik::JointRotation;
use super::pose::part;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui::images::pose) enum Trunk {
    Chest,
    Head,
    /// Moves the whole body while the feet stay planted.
    Hips,
}

pub(super) struct Chain {
    pub(super) kind: Trunk,
    /// The joint that carries the handle.
    pub(super) handle: usize,
    /// Joints that bend, from the root of the chain outwards.
    joints: Vec<usize>,
    /// Joint whose position the chest drags; the neck above the spine.
    top: Option<usize>,
}

impl Chain {
    pub(super) fn find(nodes: &[Node]) -> Vec<Self> {
        let parts: Vec<Part> = nodes
            .iter()
            .map(|n| if n.joint { part(&n.name) } else { Part::Other })
            .collect();
        let ancestors = |i: usize| std::iter::successors(nodes[i].parent, |p| nodes[*p].parent);
        let below = |i: usize, root: usize| ancestors(i).any(|p| p == root);
        let mut chains = Vec::new();
        let chest = (0..nodes.len())
            .filter(|i| parts[*i] == Part::Spine)
            .max_by_key(|i| ancestors(*i).filter(|p| parts[*p] == Part::Spine).count());
        if let Some(chest) = chest {
            let mut joints: Vec<usize> = ancestors(chest)
                .filter(|p| parts[*p] == Part::Spine)
                .collect();
            joints.reverse();
            joints.push(chest);
            // Nodes are stored parents first, so this is the nearest neck.
            let top = (0..nodes.len())
                .find(|i| matches!(parts[*i], Part::Neck | Part::Head) && below(*i, chest));
            chains.push(Self {
                kind: Trunk::Chest,
                handle: chest,
                joints,
                top,
            });
        }
        if let Some(head) = (0..nodes.len()).find(|i| parts[*i] == Part::Head) {
            let mut joints: Vec<usize> = ancestors(head)
                .take_while(|p| parts[*p] == Part::Neck || !nodes[*p].joint)
                .filter(|p| parts[*p] == Part::Neck)
                .collect();
            joints.reverse();
            joints.push(head);
            chains.push(Self {
                kind: Trunk::Head,
                handle: head,
                joints,
                top: None,
            });
        }
        chains
    }
}

/// Rotation as an axis and a signed angle in `[0, π]`.
fn axis_angle(q: Quat) -> (Vec3, f32) {
    let q = if q.w < 0.0 { -q } else { q };
    let (axis, angle) = q.to_axis_angle();
    if axis.is_finite() && angle.is_finite() {
        (axis, angle)
    } else {
        (Vec3::X, 0.0)
    }
}

/// A chain captured at mouse-down, in rig space.
pub(in crate::ui::images::pose) struct Bend {
    /// Chain joint positions followed by the point the handle drags.
    points: Vec<Vec3>,
    joints: Vec<JointRotation>,
    /// The neck above a bending spine keeps its world orientation.
    keep: Option<JointRotation>,
    /// Largest turn of a single joint.
    limit: f32,
}

impl Rig {
    pub(in crate::ui::images::pose) fn bend(
        &self,
        key: &str,
        rotations: &Rotations,
    ) -> Option<Bend> {
        let chain = self
            .chains
            .iter()
            .find(|chain| self.nodes[chain.handle].key == key)?;
        let transforms = self.transforms(rotations);
        let position = |i: usize| Vec3::from(transforms[i].affine.translation);
        let capture = |i: usize| {
            let node = &self.nodes[i];
            JointRotation {
                key: node.key.clone(),
                basis: (node
                    .parent
                    .map_or(Quat::IDENTITY, |p| transforms[p].rotation)
                    * node.rest.rotation)
                    .normalize(),
                initial: rotations
                    .get(&node.key)
                    .map_or(Quat::IDENTITY, |q| Quat::from_array(*q)),
            }
        };
        let mut points: Vec<Vec3> = chain.joints.iter().map(|i| position(*i)).collect();
        let tip = match chain.kind {
            Trunk::Chest => position(chain.top?),
            Trunk::Head => self.head_point(chain.handle, &transforms)?,
            Trunk::Hips => return None,
        };
        if points.last().is_some_and(|p| p.distance(tip) < 1e-6) {
            return None;
        }
        points.push(tip);
        Some(Bend {
            points,
            joints: chain.joints.iter().map(|i| capture(*i)).collect(),
            keep: chain.top.map(capture),
            limit: chain
                .joints
                .iter()
                .map(|i| part(&self.nodes[*i].name).limit())
                .fold(std::f32::consts::PI, f32::min),
        })
    }
}

impl Rig {
    /// The head has no end joint, so its handle sits inside the skull: two
    /// neck lengths above the head joint, turning with the head.
    pub(super) fn head_point(&self, head: usize, transforms: &[JointTransform]) -> Option<Vec3> {
        let rest = self.transforms(&Rotations::new());
        let parent = self.nodes[head].parent?;
        let neck = Vec3::from(rest[head].affine.translation - rest[parent].affine.translation);
        let local = rest[head].rotation.inverse() * (neck * 2.0);
        Some(Vec3::from(transforms[head].affine.translation) + transforms[head].rotation * local)
    }
}

impl Rig {
    /// Leg reaches that keep both feet where they stand while the whole body
    /// moves. Moving the body by `d` means reaching each foot by `-d`.
    pub(in crate::ui::images::pose) fn planted_feet(&self, rotations: &Rotations) -> Vec<Reach> {
        self.limbs
            .iter()
            .filter(|limb| limb.kind == Effector::Foot)
            .filter_map(|limb| self.reach(&self.nodes[limb.tip].key, rotations))
            .collect()
    }
}

impl Bend {
    fn count(&self) -> f32 {
        self.joints.len() as f32
    }

    /// Where the dragged point lands when every joint turns by `angle`.
    fn tip(&self, axis: Vec3, angle: f32) -> Vec3 {
        let mut point = self.points[0];
        for k in 1..self.points.len() {
            point += Quat::from_axis_angle(axis, angle * k as f32)
                * (self.points[k] - self.points[k - 1]);
        }
        point
    }

    fn pose(&self, axis: Vec3, angle: f32, rotations: &mut Rotations) {
        let angle = angle.clamp(-self.limit, self.limit);
        let turn = |k: usize| Quat::from_axis_angle(axis, angle * k as f32);
        for (i, joint) in self.joints.iter().enumerate() {
            joint.write(turn(i), turn(i + 1), rotations);
        }
        if let Some(keep) = &self.keep {
            keep.write(turn(self.joints.len()), Quat::IDENTITY, rotations);
        }
    }

    /// Bends the chain so the dragged point follows `model_delta`.
    pub(in crate::ui::images::pose) fn apply(&self, model_delta: Vec3, rotations: &mut Rotations) {
        let pivot = self.points[0];
        let Some(wanted) = (*self.points.last().unwrap() + model_delta - pivot)
            .try_normalize()
            .filter(|_| model_delta != Vec3::ZERO)
        else {
            return;
        };
        let (mut axis, mut angle) = (Vec3::X, 0.0);
        // Every joint shares one turn, so the chain curves evenly. A few
        // fixed-point steps settle the curved chain on the target direction.
        for _ in 0..32 {
            let Some(current) = (self.tip(axis, angle) - pivot).try_normalize() else {
                break;
            };
            let (step_axis, step) = axis_angle(Quat::from_rotation_arc(current, wanted));
            if step < 1e-6 {
                break;
            }
            let next = Quat::from_axis_angle(step_axis, step / self.count())
                * Quat::from_axis_angle(axis, angle);
            (axis, angle) = axis_angle(next.normalize());
        }
        self.pose(axis, angle, rotations);
    }

    /// Spreads a rig-space turn of the handle over the whole chain.
    pub(in crate::ui::images::pose) fn turn(&self, turn: Quat, rotations: &mut Rotations) {
        let (axis, angle) = axis_angle(turn);
        self.pose(axis, angle / self.count(), rotations);
    }
}

#[cfg(test)]
mod tests {
    use super::super::pose::tests::humanoid;
    use super::*;

    fn world(rig: &Rig, pose: &Rotations, name: &str) -> (Vec3, Quat) {
        let i = rig.nodes.iter().position(|n| n.name == name).unwrap();
        let t = &rig.transforms(pose)[i];
        (t.affine.translation.into(), t.rotation)
    }

    #[test]
    fn chains_cover_the_spine_and_the_neck() {
        let rig = humanoid(Transform::IDENTITY);
        let name = |i: usize| rig.nodes[i].name.as_str();
        let chest = &rig.chains[0];
        assert_eq!(chest.kind, Trunk::Chest);
        assert_eq!(
            chest.joints.iter().map(|i| name(*i)).collect::<Vec<_>>(),
            ["spine_01", "spine_02", "spine_03"]
        );
        assert_eq!(chest.top.map(name), Some("neck_01"));
        let head = &rig.chains[1];
        assert_eq!(
            head.joints.iter().map(|i| name(*i)).collect::<Vec<_>>(),
            ["neck_01", "head"]
        );
        let joints = rig.joints(&Rotations::new());
        let handle = |n: &str| joints.iter().find(|j| j.name == n).unwrap().trunk;
        assert_eq!(handle("spine_03"), Some(Trunk::Chest));
        assert_eq!(handle("head"), Some(Trunk::Head));
        assert_eq!(handle("spine_01"), None);
        // The head handle sits inside the skull, above the head joint.
        let head = joints.iter().find(|j| j.name == "head").unwrap();
        let (joint, _) = world(&rig, &Rotations::new(), "head");
        let (neck, _) = world(&rig, &Rotations::new(), "neck_01");
        let crown = joint + (joint - neck) * 2.0;
        assert!(
            head.position.abs_diff_eq(crown, 1e-5),
            "{:?}",
            head.position
        );
    }

    #[test]
    fn dragging_the_chest_bends_the_spine_evenly_and_keeps_the_head_upright() {
        let armature =
            Transform::from_rotation(Quat::from_rotation_x(-0.4)).with_scale(Vec3::splat(0.5));
        let rig = humanoid(armature);
        let start = Rotations::from([("/head".into(), Quat::from_rotation_y(0.3).to_array())]);
        let bend = rig.bend("/spine_03", &start).unwrap();
        let (neck, neck_rotation) = world(&rig, &start, "neck_01");
        let (pivot, _) = world(&rig, &start, "spine_01");
        let forward = armature.rotation * Vec3::Z * 0.1;
        let mut pose = start.clone();
        bend.apply(forward, &mut pose);
        assert!(valid(&pose));
        let (moved, moved_rotation) = world(&rig, &pose, "neck_01");
        // The torso leans towards the drag along a curve.
        let aim = (neck + forward - pivot).normalize();
        assert!((moved - pivot).normalize().dot(aim) > 0.9999, "{moved:?}");
        assert!(moved.distance(neck) > 0.05);
        // Each spine joint takes an equal share of the bend.
        let angle = |n: &str| Quat::from_array(pose[n]).angle_between(Quat::IDENTITY);
        let share = angle("/spine_01");
        assert!(share > 0.05);
        for joint in ["/spine_02", "/spine_03"] {
            assert!((angle(joint) - share).abs() < 1e-4, "{joint}");
        }
        // Rigify's head follow off: the neck and head keep their world turn.
        assert!(moved_rotation.dot(neck_rotation).abs() > 0.99999);
        assert_eq!(pose["/head"], start["/head"]);
        // Bone lengths survive.
        let (a, b) = (
            world(&rig, &pose, "spine_02").0,
            world(&rig, &pose, "spine_03").0,
        );
        assert!((a.distance(b) - 0.075).abs() < 1e-5);
        // A click without motion changes nothing.
        let mut still = start.clone();
        bend.apply(Vec3::ZERO, &mut still);
        assert_eq!(still, start);
    }

    #[test]
    fn moving_the_hips_keeps_the_feet_planted() {
        for armature in [
            Transform::IDENTITY,
            Transform::from_rotation(Quat::from_rotation_x(-0.5)).with_scale(Vec3::splat(0.5)),
        ] {
            let rig = humanoid(armature);
            let joints = rig.joints(&Rotations::new());
            let hips = joints.iter().find(|j| j.name == "pelvis").unwrap();
            assert_eq!(hips.trunk, Some(Trunk::Hips));
            let feet = rig.planted_feet(&Rotations::new());
            assert_eq!(feet.len(), 2);
            // Crouch: the body drops and shifts sideways.
            let body = armature.rotation * Vec3::new(0.05, -0.15, 0.0) * armature.scale.x;
            let mut pose = Rotations::new();
            for foot in &feet {
                foot.apply(-body, &mut pose);
            }
            assert!(valid(&pose));
            for name in ["foot_l", "foot_r", "ball_l", "ball_r"] {
                let (before, _) = world(&rig, &Rotations::new(), name);
                let (after, _) = world(&rig, &pose, name);
                assert!((after + body).distance(before) < 1e-4, "{name}");
            }
            // The knees bend forward to absorb the drop.
            let (knee, _) = world(&rig, &pose, "calf_l");
            let forward = armature.rotation * Vec3::Z;
            let (rest_knee, _) = world(&rig, &Rotations::new(), "calf_l");
            assert!((knee + body - rest_knee).dot(forward) > 0.01);
            // Arms and spine follow the body untouched.
            assert!(
                !pose
                    .keys()
                    .any(|k| k.contains("arm") || k.contains("spine"))
            );
        }
    }

    #[test]
    fn head_drag_and_rings_spread_over_the_chain_within_limits() {
        let rig = humanoid(Transform::IDENTITY);
        let bend = rig.bend("/head", &Rotations::new()).unwrap();
        let mut pose = Rotations::new();
        bend.apply(Vec3::new(0.08, 0., 0.), &mut pose);
        let (head, _) = world(&rig, &pose, "head");
        assert!(head.x > 0.005, "the head leans towards the drag: {head:?}");
        assert!(pose.contains_key("/neck_01") && pose.contains_key("/head"));
        assert!(!pose.contains_key("/spine_03"));
        // A huge drag stops at the neck limit for each joint.
        let mut far = Rotations::new();
        bend.apply(Vec3::new(0., -10., 3.), &mut far);
        for joint in ["/neck_01", "/head"] {
            let angle = Quat::from_array(far[joint]).angle_between(Quat::IDENTITY);
            assert!(angle <= Part::Neck.limit() + 1e-4, "{joint} {angle}");
        }
        // A ring turn of the chest is shared by the three spine joints.
        let chest = rig.bend("/spine_03", &Rotations::new()).unwrap();
        let mut twist = Rotations::new();
        chest.turn(Quat::from_rotation_y(0.9), &mut twist);
        for joint in ["/spine_01", "/spine_02", "/spine_03"] {
            let angle = Quat::from_array(twist[joint]).angle_between(Quat::IDENTITY);
            assert!((angle - 0.3).abs() < 1e-4, "{joint} {angle}");
        }
        let (_, spine) = world(&rig, &twist, "spine_03");
        let (_, rest) = world(&rig, &Rotations::new(), "spine_03");
        assert!((spine * rest.inverse()).abs_diff_eq(Quat::from_rotation_y(0.9), 1e-4));
        assert!(rig.bend("/hand_l", &Rotations::new()).is_none());
    }
}
