//! Pose authoring aids for the canvas overlay: readable joint names, body
//! roles, left/right mirroring, rotation limits and preset poses. Every edit
//! is expressed as the same sparse local rotation offsets the gizmos write,
//! so a preset or a mirror is one ordinary undo step.
use super::ik::{Segment, role};
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui::images::pose) enum Side {
    Center,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui::images::pose) enum Part {
    Root,
    Pelvis,
    Spine,
    Neck,
    Head,
    Clavicle,
    Upper(Effector),
    Middle(Effector),
    Tip(Effector),
    Finger,
    Toe,
    Other,
}

impl Part {
    /// Largest rotation away from the imported rest pose a single joint may
    /// take. Generous enough for expressive poses, tight enough that the torso,
    /// neck and digits cannot fold through the body by accident.
    pub(in crate::ui::images::pose) fn limit(self) -> f32 {
        match self {
            Part::Spine => 50f32,
            Part::Neck => 60.,
            Part::Head => 80.,
            Part::Clavicle => 35.,
            Part::Middle(_) => 160.,
            Part::Tip(_) => 100.,
            Part::Finger => 110.,
            Part::Toe => 70.,
            Part::Root | Part::Pelvis | Part::Upper(_) | Part::Other => 180.,
        }
        .to_radians()
    }

    /// Small digits are revealed on demand so they never bury the wrist and
    /// ankle handles.
    pub(in crate::ui::images::pose) fn is_digit(self) -> bool {
        matches!(self, Part::Finger | Part::Toe)
    }
}

/// Returns the offset clamped to the part's limit and whether it was clamped.
pub(in crate::ui::images::pose) fn clamp_offset(offset: Quat, limit: f32) -> (Quat, bool) {
    let offset = if offset.w < 0.0 { -offset } else { offset }.normalize();
    let (axis, angle) = offset.to_axis_angle();
    if angle <= limit + 1e-4 || !axis.is_finite() {
        (offset, false)
    } else {
        (Quat::from_axis_angle(axis, limit), true)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui::images::pose) enum Preset {
    T,
    A,
    Stand,
    Sit,
    Walk,
}

impl Preset {
    pub(in crate::ui::images::pose) const ALL: [Self; 5] =
        [Self::T, Self::A, Self::Stand, Self::Sit, Self::Walk];

    pub(in crate::ui::images::pose) fn label(self) -> &'static str {
        match self {
            Self::T => "T-поза",
            Self::A => "A-поза",
            Self::Stand => "Стоя",
            Self::Sit => "Сидя",
            Self::Walk => "Шаг",
        }
    }

    /// Target model-space directions of the upper and lower limb segments in
    /// the character's own frame: `forward`, `up` and `out` (away from the
    /// body on that limb's side).
    fn directions(self, kind: Effector, side: Side, f: Vec3, up: Vec3, out: Vec3) -> [Vec3; 2] {
        let down = -up;
        // Walking swings the left leg and right arm forward together.
        let lead = if side == Side::Left { 1.0 } else { -1.0 };
        match (self, kind) {
            (Self::T, Effector::Hand) => [out, out],
            (Self::A, Effector::Hand) => [out + down, out + down],
            (Self::Stand, Effector::Hand) => [down + out * 0.12, down + f * 0.3 + out * 0.05],
            (Self::Sit, Effector::Hand) => [down + f * 0.35 + out * 0.1, f + down * 0.35],
            (Self::Walk, Effector::Hand) => {
                if lead < 0.0 {
                    [down + f * 0.4 + out * 0.1, down * 0.6 + f * 0.8]
                } else {
                    [down - f * 0.35 + out * 0.1, down - f * 0.15]
                }
            }
            (Self::T | Self::Stand, Effector::Foot) => [down + out * 0.04, down],
            (Self::A, Effector::Foot) => [down + out * 0.1, down + out * 0.05],
            (Self::Sit, Effector::Foot) => [f + out * 0.12, down + f * 0.05],
            (Self::Walk, Effector::Foot) => {
                if lead > 0.0 {
                    [down + f * 0.45, down + f * 0.1]
                } else {
                    [down - f * 0.3, down - f * 0.75]
                }
            }
        }
    }
}

fn local_name(name: &str) -> &str {
    name.rsplit([':', '|']).next().unwrap_or(name)
}

fn tokens(name: &str) -> impl Iterator<Item = String> + '_ {
    local_name(name)
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_lowercase)
}

pub(in crate::ui::images::pose) fn side(name: &str) -> Side {
    for token in tokens(name) {
        if token == "l" || token.starts_with("left") {
            return Side::Left;
        }
        if token == "r" || token.starts_with("right") {
            return Side::Right;
        }
    }
    Side::Center
}

/// The name of the joint on the other side of the body, if the name has one.
pub(in crate::ui::images::pose) fn mirror_name(name: &str) -> Option<String> {
    let mut out = String::with_capacity(name.len());
    let mut changed = false;
    let mut run = String::new();
    let mut flush = |run: &mut String, out: &mut String| {
        let lower = run.to_ascii_lowercase();
        let upper = run.starts_with(|c: char| c.is_ascii_uppercase());
        let swapped = match lower.as_str() {
            "l" => Some(if upper { "R" } else { "r" }.to_string()),
            "r" => Some(if upper { "L" } else { "l" }.to_string()),
            _ if lower.starts_with("left") => Some(format!(
                "{}{}",
                if upper { "Right" } else { "right" },
                &run[4..]
            )),
            _ if lower.starts_with("right") => Some(format!(
                "{}{}",
                if upper { "Left" } else { "left" },
                &run[5..]
            )),
            _ => None,
        };
        match swapped {
            Some(s) if !changed => {
                changed = true;
                out.push_str(&s);
            }
            _ => out.push_str(run),
        }
        run.clear();
    };
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    changed.then_some(out)
}

pub(in crate::ui::images::pose) fn part(name: &str) -> Part {
    if let Some((kind, segment)) = role(name) {
        return match segment {
            Segment::Upper => Part::Upper(kind),
            Segment::Middle => Part::Middle(kind),
            Segment::Tip => Part::Tip(kind),
        };
    }
    let body: String = tokens(name)
        .filter(|t| t != "l" && t != "r")
        .collect::<String>()
        .chars()
        .filter(char::is_ascii_alphabetic)
        .collect();
    let body = ["mixamorig", "jbip", "bip", "def", "left", "right"]
        .iter()
        .fold(body.as_str(), |b, prefix| {
            b.strip_prefix(prefix).unwrap_or(b)
        });
    let starts = |words: &[&str]| words.iter().any(|w| body.starts_with(w));
    if starts(&["root", "armature"]) {
        Part::Root
    } else if starts(&["pelvis", "hips", "hip"]) {
        Part::Pelvis
    } else if starts(&["spine", "chest", "abdomen", "torso", "waist"]) {
        Part::Spine
    } else if starts(&["neck"]) {
        Part::Neck
    } else if starts(&["head"]) {
        Part::Head
    } else if starts(&["clavicle", "shoulder", "collar"]) {
        Part::Clavicle
    } else if ["thumb", "index", "middle", "ring", "pinky", "finger"]
        .iter()
        .any(|w| body.contains(w))
    {
        Part::Finger
    } else if starts(&["ball", "toe"]) {
        Part::Toe
    } else {
        Part::Other
    }
}

/// A readable Russian name. `ordinal` numbers spine joints from the pelvis up.
pub(in crate::ui::images::pose) fn label(
    name: &str,
    part: Part,
    side: Side,
    ordinal: usize,
) -> String {
    // Grammatical gender: 0 masculine, 1 feminine, 2 neuter.
    let (noun, gender) = match part {
        Part::Root => return "Корень".into(),
        Part::Pelvis => return "Таз".into(),
        Part::Spine => {
            return ["Поясница", "Спина", "Грудь"][ordinal.min(2)].into();
        }
        Part::Neck => return "Шея".into(),
        Part::Head => return "Голова".into(),
        Part::Clavicle => ("ключица".to_string(), 1),
        Part::Upper(Effector::Hand) => ("плечо".into(), 2),
        Part::Middle(Effector::Hand) => ("локоть".into(), 0),
        Part::Tip(Effector::Hand) => ("кисть".into(), 1),
        Part::Upper(Effector::Foot) => ("бедро".into(), 2),
        Part::Middle(Effector::Foot) => ("колено".into(), 2),
        Part::Tip(Effector::Foot) => ("стопа".into(), 1),
        Part::Toe => ("носок".into(), 0),
        Part::Finger => {
            let body: String = tokens(name).collect();
            let finger = [
                ("thumb", "большой палец"),
                ("index", "указательный палец"),
                ("middle", "средний палец"),
                ("ring", "безымянный палец"),
                ("pinky", "мизинец"),
            ]
            .iter()
            .find(|(key, _)| body.contains(key))
            .map_or("палец", |(_, name)| name);
            let digits: String = local_name(name)
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
                .trim_start_matches('0')
                .into();
            let noun = if digits.is_empty() {
                finger.to_string()
            } else {
                format!("{finger} · {digits}")
            };
            (noun, 0)
        }
        Part::Other => return name.into(),
    };
    let adjective = match (side, gender) {
        (Side::Left, 0) => "Левый ",
        (Side::Left, 1) => "Левая ",
        (Side::Left, _) => "Левое ",
        (Side::Right, 0) => "Правый ",
        (Side::Right, 1) => "Правая ",
        (Side::Right, _) => "Правое ",
        (Side::Center, _) => "",
    };
    let mut text = format!("{adjective}{noun}");
    if let Some(first) = text.chars().next() {
        text.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
    }
    text
}

/// Reflects a rotation through the plane with unit normal `n`.
fn reflect(q: Quat, n: Vec3) -> Quat {
    let v = q.xyz();
    let r = 2.0 * v.dot(n) * n - v;
    Quat::from_xyzw(r.x, r.y, r.z, q.w)
}

fn store(rotations: &mut Rotations, key: &str, offset: Quat) {
    let offset = if offset.w < 0.0 { -offset } else { offset }.normalize();
    if offset.xyz().length_squared() < 1e-10 {
        rotations.remove(key);
    } else {
        rotations.insert(key.to_owned(), offset.to_array());
    }
}

struct Body {
    up: Vec3,
    forward: Vec3,
    left: Vec3,
}

impl Rig {
    fn position(transforms: &[JointTransform], index: usize) -> Vec3 {
        transforms[index].affine.translation.into()
    }

    /// For every node, the index of its mirror partner, or itself.
    fn mirror_map(&self) -> Vec<usize> {
        let by_name: HashMap<&str, usize> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.joint)
            .map(|(i, n)| (n.name.as_str(), i))
            .collect();
        self.nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                mirror_name(&node.name)
                    .and_then(|name| by_name.get(name.as_str()).copied())
                    .filter(|_| node.joint)
                    .unwrap_or(i)
            })
            .collect()
    }

    /// Unit vector from the character's right side to its left, at rest.
    fn mirror_normal(&self, rest: &[JointTransform], map: &[usize]) -> Option<Vec3> {
        map.iter()
            .enumerate()
            .filter(|(i, m)| **m != *i && side(&self.nodes[*i].name) == Side::Left)
            .map(|(i, m)| Self::position(rest, i) - Self::position(rest, *m))
            .sum::<Vec3>()
            .try_normalize()
    }

    fn body(&self, rest: &[JointTransform]) -> Option<Body> {
        let map = self.mirror_map();
        let left = self.mirror_normal(rest, &map)?;
        let parts: Vec<Part> = self.nodes.iter().map(|n| part(&n.name)).collect();
        let mean = |wanted: &dyn Fn(Part) -> bool| {
            let points: Vec<Vec3> = (0..self.nodes.len())
                .filter(|i| self.nodes[*i].joint && wanted(parts[*i]))
                .map(|i| Self::position(rest, i))
                .collect();
            (!points.is_empty()).then(|| points.iter().sum::<Vec3>() / points.len() as f32)
        };
        let top = mean(&|p| matches!(p, Part::Head | Part::Neck))
            .or_else(|| mean(&|p| p == Part::Upper(Effector::Hand)))?;
        let bottom =
            mean(&|p| p == Part::Pelvis).or_else(|| mean(&|p| p == Part::Upper(Effector::Foot)))?;
        let up = (top - bottom)
            .reject_from_normalized(left)
            .try_normalize()?;
        let mut forward = left.cross(up);
        // Toes point the way the character faces.
        if let Some(toes) = (0..self.nodes.len())
            .filter(|i| self.nodes[*i].joint && parts[*i] == Part::Toe)
            .find_map(|i| {
                let foot = std::iter::successors(self.nodes[i].parent, |p| self.nodes[*p].parent)
                    .find(|p| matches!(parts[*p], Part::Tip(Effector::Foot)))?;
                Some(Self::position(rest, i) - Self::position(rest, foot))
            })
            && toes.dot(forward) < 0.0
        {
            forward = -forward;
        }
        Some(Body { up, forward, left })
    }

    fn mirror_offset(
        &self,
        rotations: &Rotations,
        rest: &[JointTransform],
        normal: Vec3,
        from: usize,
        to: usize,
    ) -> Quat {
        // A joint's offset is a model-space turn B·o·B⁻¹ about its rest basis B.
        // Reflecting that turn and re-expressing it in the partner's rest basis
        // mirrors the whole chain, whatever axis convention each side uses.
        let offset = rotations
            .get(&self.nodes[from].key)
            .map_or(Quat::IDENTITY, |q| Quat::from_array(*q));
        let basis = rest[from].rotation;
        let turn = reflect(basis * offset * basis.inverse(), normal);
        let target = rest[to].rotation;
        (target.inverse() * turn * target).normalize()
    }

    /// The whole pose seen in a mirror: left and right swap.
    pub(in crate::ui::images::pose) fn mirrored(&self, rotations: &Rotations) -> Option<Rotations> {
        let rest = self.transforms(&Rotations::new());
        let map = self.mirror_map();
        let normal = self.mirror_normal(&rest, &map)?;
        let mut result = Rotations::new();
        for (from, node) in self.nodes.iter().enumerate() {
            if node.joint && rotations.contains_key(&node.key) {
                let to = map[from];
                let offset = self.mirror_offset(rotations, &rest, normal, from, to);
                store(&mut result, &self.nodes[to].key, offset);
            }
        }
        Some(result)
    }

    /// Copies the pose of `key` and everything below it onto the matching
    /// joints of the other side. `None` when the joint has no partner.
    pub(in crate::ui::images::pose) fn copy_side(
        &self,
        rotations: &Rotations,
        key: &str,
    ) -> Option<Rotations> {
        let source = self.nodes.iter().position(|n| n.joint && n.key == key)?;
        let rest = self.transforms(&Rotations::new());
        let map = self.mirror_map();
        if map[source] == source {
            return None;
        }
        let normal = self.mirror_normal(&rest, &map)?;
        let mut result = rotations.clone();
        for (from, &to) in map.iter().enumerate() {
            let inside =
                std::iter::successors(Some(from), |i| self.nodes[*i].parent).any(|i| i == source);
            if inside && self.nodes[from].joint && to != from {
                let offset = self.mirror_offset(rotations, &rest, normal, from, to);
                store(&mut result, &self.nodes[to].key, offset);
            }
        }
        Some(result)
    }

    fn set_world(&self, rotations: &mut Rotations, joint: usize, world: Quat) {
        let transforms = self.transforms(rotations);
        let node = &self.nodes[joint];
        let parent = node
            .parent
            .map_or(Quat::IDENTITY, |p| transforms[p].rotation);
        store(
            rotations,
            &node.key,
            (parent * node.rest.rotation).inverse() * world,
        );
    }

    /// Swings `joint` so the segment towards `child` points along `desired`.
    fn aim(&self, rotations: &mut Rotations, joint: usize, child: usize, desired: Vec3) {
        let transforms = self.transforms(rotations);
        let current = Self::position(&transforms, child) - Self::position(&transforms, joint);
        let (Some(current), Some(desired)) = (current.try_normalize(), desired.try_normalize())
        else {
            return;
        };
        let world = Quat::from_rotation_arc(current, desired) * transforms[joint].rotation;
        self.set_world(rotations, joint, world);
    }

    /// A complete pose built from the rig's own proportions. Hands follow
    /// their forearms; soles stay level with the floor.
    pub(in crate::ui::images::pose) fn preset(&self, preset: Preset) -> Option<Rotations> {
        let rest = self.transforms(&Rotations::new());
        let body = self.body(&rest)?;
        let mut rotations = Rotations::new();
        let mut posed = false;
        for limb in &self.limbs {
            let out = match side(&self.nodes[limb.tip].name) {
                Side::Left => body.left,
                Side::Right => -body.left,
                Side::Center => continue,
            };
            let [upper, lower] = preset.directions(
                limb.kind,
                side(&self.nodes[limb.tip].name),
                body.forward,
                body.up,
                out,
            );
            self.aim(&mut rotations, limb.upper, limb.middle, upper);
            self.aim(&mut rotations, limb.middle, limb.tip, lower);
            if limb.kind == Effector::Foot {
                self.set_world(&mut rotations, limb.tip, rest[limb.tip].rotation);
            }
            posed = true;
        }
        posed.then_some(rotations)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::f32::consts::PI;

    /// A symmetric humanoid facing +Z with Y up. Right-side joints use flipped
    /// local axes, as exported Unreal-style skeletons do.
    pub(in super::super) fn humanoid(armature: Transform) -> Rig {
        let flip = Quat::from_rotation_y(PI);
        let mut nodes = vec![
            ("Armature", None, armature, false),
            ("root", Some(0), Transform::IDENTITY, true),
            ("pelvis", Some(1), Transform::from_xyz(0., 1., 0.), true),
            ("spine_01", Some(2), Transform::from_xyz(0., 0.2, 0.), true),
            (
                "spine_02",
                Some(3),
                Transform::from_xyz(0., 0.15, 0.).with_rotation(Quat::from_rotation_x(0.1)),
                true,
            ),
            ("spine_03", Some(4), Transform::from_xyz(0., 0.15, 0.), true),
            ("neck_01", Some(5), Transform::from_xyz(0., 0.1, 0.), true),
            ("head", Some(6), Transform::from_xyz(0., 0.1, 0.), true),
        ];
        for (side, sign, rotation) in [("l", 1.0, Quat::IDENTITY), ("r", -1.0, flip)] {
            let base = nodes.len();
            let x = |v: f32| Transform::from_xyz(v, 0., 0.);
            nodes.extend([
                (
                    format!("upperarm_{side}").leak() as &str,
                    Some(5),
                    Transform::from_xyz(0.2 * sign, 0.05, 0.).with_rotation(rotation),
                    true,
                ),
                (format!("lowerarm_{side}").leak(), Some(base), x(0.3), true),
                (format!("hand_{side}").leak(), Some(base + 1), x(0.25), true),
                (
                    format!("index_01_{side}").leak(),
                    Some(base + 2),
                    x(0.08),
                    true,
                ),
                (
                    format!("thigh_{side}").leak(),
                    Some(2),
                    Transform::from_xyz(0.1 * sign, -0.05, 0.)
                        .with_rotation(rotation * Quat::from_rotation_z(-PI / 2.)),
                    true,
                ),
            ]);
            let thigh = nodes.len() - 1;
            nodes.extend([
                (
                    format!("calf_{side}").leak() as &str,
                    Some(thigh),
                    x(0.45),
                    true,
                ),
                (
                    format!("foot_{side}").leak(),
                    Some(thigh + 1),
                    x(0.45),
                    true,
                ),
                (
                    format!("ball_{side}").leak(),
                    Some(thigh + 2),
                    // Toes point forward (+Z) on both sides.
                    Transform::from_xyz(0., 0., 0.12 * sign),
                    true,
                ),
            ]);
        }
        Rig::from_nodes(
            nodes
                .into_iter()
                .map(|(name, parent, rest, joint)| Node {
                    entity: 0,
                    parent,
                    rest,
                    key: format!("/{name}"),
                    name: name.into(),
                    joint,
                })
                .collect(),
        )
    }

    fn positions(rig: &Rig, rotations: &Rotations) -> HashMap<String, Vec3> {
        let transforms = rig.transforms(rotations);
        rig.nodes
            .iter()
            .zip(&transforms)
            .map(|(n, t)| (n.name.clone(), Vec3::from(t.affine.translation)))
            .collect()
    }

    fn reflect_x(v: Vec3) -> Vec3 {
        Vec3::new(-v.x, v.y, v.z)
    }

    #[test]
    fn names_sides_and_parts_are_readable() {
        assert_eq!(side("hand_l"), Side::Left);
        assert_eq!(side("mixamorig:RightForeArm"), Side::Right);
        assert_eq!(side("Hand.L"), Side::Left);
        assert_eq!(side("spine_02"), Side::Center);
        assert_eq!(side("ring_01_r"), Side::Right);
        assert_eq!(mirror_name("hand_l").as_deref(), Some("hand_r"));
        assert_eq!(mirror_name("ring_02_r").as_deref(), Some("ring_02_l"));
        assert_eq!(
            mirror_name("mixamorig:LeftHandIndex1").as_deref(),
            Some("mixamorig:RightHandIndex1")
        );
        assert_eq!(mirror_name("Hand.L").as_deref(), Some("Hand.R"));
        assert_eq!(mirror_name("pelvis"), None);
        assert_eq!(part("spine_03"), Part::Spine);
        assert_eq!(part("ball_l"), Part::Toe);
        assert_eq!(part("pinky_02_r"), Part::Finger);
        assert_eq!(part("mixamorig:Hips"), Part::Pelvis);
        assert_eq!(part("clavicle_l"), Part::Clavicle);
        assert_eq!(part("calf_r"), Part::Middle(Effector::Foot));
        assert_eq!(part("hand_l"), Part::Tip(Effector::Hand));
        assert_eq!(part("root"), Part::Root);
        assert_eq!(part("mixamorig:LeftHandIndex1"), Part::Finger);
        let named = |name: &str| label(name, part(name), side(name), 0);
        assert_eq!(named("upperarm_l"), "Левое плечо");
        assert_eq!(named("lowerarm_r"), "Правый локоть");
        assert_eq!(named("hand_l"), "Левая кисть");
        assert_eq!(named("calf_l"), "Левое колено");
        assert_eq!(named("index_02_r"), "Правый указательный палец · 2");
        assert_eq!(named("Head"), "Голова");
        assert_eq!(label("spine_03", Part::Spine, Side::Center, 2), "Грудь");
        assert_eq!(named("tail_07"), "tail_07");
    }

    #[test]
    fn rotation_limits_clamp_only_beyond_the_part_range() {
        let small = Quat::from_rotation_x(0.3);
        let (kept, hit) = clamp_offset(small, Part::Spine.limit());
        assert!(!hit && kept.abs_diff_eq(small, 1e-6));
        let (clamped, hit) = clamp_offset(Quat::from_rotation_z(2.0), Part::Spine.limit());
        assert!(hit);
        assert!((clamped.angle_between(Quat::IDENTITY) - 50f32.to_radians()).abs() < 1e-4);
        assert!((clamped * Vec3::X).z.abs() < 1e-5, "the axis is kept");
        // The double cover must not turn a small negative-w rotation into a large one.
        assert!(!clamp_offset(-small, Part::Spine.limit()).1);
        assert!(
            !clamp_offset(
                Quat::from_rotation_y(3.0),
                Part::Upper(Effector::Hand).limit()
            )
            .1
        );
    }

    #[test]
    fn mirroring_reflects_the_whole_pose_and_copies_one_side() {
        for armature in [
            Transform::IDENTITY,
            Transform::from_rotation(Quat::from_rotation_x(-PI / 2.)).with_scale(Vec3::splat(0.01)),
        ] {
            let rig = humanoid(armature);
            let world = armature.compute_affine();
            let local = |p: Vec3| world.inverse().transform_point3(p);
            let mut pose = Rotations::new();
            for (key, q) in [
                (
                    "/upperarm_l",
                    Quat::from_euler(EulerRot::XYZ, 0.4, -0.7, 0.9),
                ),
                ("/lowerarm_l", Quat::from_rotation_y(-1.1)),
                ("/thigh_r", Quat::from_euler(EulerRot::XYZ, 0.2, 0.5, -0.3)),
                ("/spine_01", Quat::from_rotation_y(0.3)),
            ] {
                pose.insert(key.into(), q.to_array());
            }
            let before = positions(&rig, &pose);
            let mirrored = rig.mirrored(&pose).unwrap();
            assert!(valid(&mirrored));
            let after = positions(&rig, &mirrored);
            for (name, point) in &before {
                let partner = mirror_name(name).unwrap_or(name.clone());
                let expected = reflect_x(local(*point));
                assert!(
                    local(after[&partner]).distance(expected) < 1e-4,
                    "{name} → {partner}: {:?} vs {expected:?}",
                    local(after[&partner])
                );
            }
            // Mirroring twice restores the original pose.
            let twice = positions(&rig, &rig.mirrored(&mirrored).unwrap());
            for (name, point) in &before {
                assert!(twice[name].distance(*point) < 1e-4, "{name}");
            }

            // Copying the left arm leaves the left side and the legs alone.
            // The copy is relative to the torso, so check it on a level spine.
            let mut pose = pose.clone();
            pose.remove("/spine_01");
            let before = positions(&rig, &pose);
            let copied = rig.copy_side(&pose, "/upperarm_l").unwrap();
            let after = positions(&rig, &copied);
            for name in ["upperarm", "lowerarm", "hand", "index_01"] {
                let (l, r) = (format!("{name}_l"), format!("{name}_r"));
                assert!(after[&l].distance(before[&l]) < 1e-5);
                assert!(
                    local(after[&r]).distance(reflect_x(local(before[&l]))) < 1e-4,
                    "{r}"
                );
            }
            assert_eq!(copied.get("/thigh_r"), pose.get("/thigh_r"));
            assert!(rig.copy_side(&pose, "/spine_01").is_none());
        }
    }

    #[test]
    fn presets_place_limbs_from_the_rigs_own_frame() {
        let armature =
            Transform::from_rotation(Quat::from_rotation_x(-PI / 2.)).with_scale(Vec3::splat(0.01));
        let rig = humanoid(armature);
        let local = |p: &HashMap<String, Vec3>, a: &str, b: &str| {
            let inverse = armature.compute_affine().inverse();
            (inverse.transform_point3(p[b]) - inverse.transform_point3(p[a])).normalize()
        };
        let rest = positions(&rig, &Rotations::new());
        for preset in Preset::ALL {
            let pose = rig.preset(preset).unwrap();
            assert!(valid(&pose), "{preset:?}");
            let p = positions(&rig, &pose);
            // Bone lengths survive every preset.
            for (a, b) in [("upperarm_l", "lowerarm_l"), ("thigh_r", "calf_r")] {
                assert!(
                    (p[a].distance(p[b]) - rest[a].distance(rest[b])).abs() < 1e-5,
                    "{preset:?} {a}"
                );
            }
            // Soles stay level: the toe sits forward of the ankle at its height.
            for side in ["l", "r"] {
                let toe = local(&p, &format!("foot_{side}"), &format!("ball_{side}"));
                assert!(toe.abs_diff_eq(Vec3::Z, 1e-3), "{preset:?} {toe:?}");
            }
            match preset {
                Preset::T => {
                    assert!(local(&p, "upperarm_l", "hand_l").abs_diff_eq(Vec3::X, 1e-3));
                    assert!(local(&p, "upperarm_r", "hand_r").abs_diff_eq(Vec3::NEG_X, 1e-3));
                }
                Preset::A => {
                    let arm = local(&p, "upperarm_r", "lowerarm_r");
                    assert!(arm.x < -0.6 && arm.y < -0.6, "{arm:?}");
                }
                Preset::Stand => {
                    assert!(local(&p, "upperarm_l", "lowerarm_l").y < -0.95);
                    assert!(
                        local(&p, "lowerarm_l", "hand_l").z > 0.2,
                        "elbows bend forward"
                    );
                }
                Preset::Sit => {
                    assert!(local(&p, "thigh_l", "calf_l").z > 0.95, "thighs forward");
                    assert!(local(&p, "calf_r", "foot_r").y < -0.95, "shins down");
                }
                Preset::Walk => {
                    assert!(local(&p, "thigh_l", "calf_l").z > 0.3);
                    assert!(local(&p, "thigh_r", "calf_r").z < -0.2);
                    assert!(local(&p, "upperarm_r", "lowerarm_r").z > 0.3);
                }
            }
            // Untouched joints keep their rest pose.
            assert!(!pose.contains_key("/spine_01") && !pose.contains_key("/index_01_l"));
        }
    }
}
