//! Standalone FBX takes can have no geometry at all. Resolve their tracks to
//! unique joints of the chosen model, without modifying either imported asset.
use super::*;

#[derive(Clone, Copy)]
struct Joint {
    node: usize,
    rest: NodePose,
    parent_world: Mat4,
    parent_rotation: Quat,
}

/// A small, owned rest skeleton. Safe to send to a decoder without copying
/// textures, vertices or the target's existing animation data.
pub struct MotionTarget {
    joints: HashMap<String, Option<Joint>>,
}

impl Model {
    pub fn motion_target(&self) -> MotionTarget {
        let mut indices = HashSet::new();
        for skin in &self.skins {
            for &index in &skin.joints {
                let mut next = Some(index);
                while let Some(i) = next {
                    if !indices.insert(i) {
                        break;
                    }
                    next = self.nodes[i].parent;
                }
            }
        }
        MotionTarget::new(
            self,
            indices
                .into_iter()
                .filter(|&i| self.nodes[i].primitives.is_empty()),
        )
    }
}

impl MotionTarget {
    fn new(model: &Model, indices: impl Iterator<Item = usize>) -> Self {
        let rest = model.rest_pose();
        let world = model.world_matrices(&rest);
        let mut joints = HashMap::new();
        for i in indices {
            let node = &model.nodes[i];
            let key = joint_name(&node.name);
            if key.is_empty() {
                continue;
            }
            let parent_world = node.parent.map_or(Mat4::IDENTITY, |index| world[index]);
            if !parent_world.is_finite() || !parent_world.inverse().is_finite() {
                continue;
            }
            let parent_rotation = parent_world.to_scale_rotation_translation().1.normalize();
            if !parent_rotation.is_finite() {
                continue;
            }
            joints
                .entry(key)
                .and_modify(|j| *j = None)
                .or_insert(Some(Joint {
                    node: i,
                    rest: rest[i],
                    parent_world,
                    parent_rotation,
                }));
        }
        Self { joints }
    }

    /// Decode all compatible transformation takes, including animation-only FBX.
    pub fn load_fbx(&self, file: &Path) -> Result<Vec<ModelAnimation>> {
        let data = std::fs::read(file)?;
        let imported = read_scene(file, &data, true)?;
        let scene: &ufbx::Scene = &imported;
        let mut clips = animation::clips(scene)?;
        ensure!(!clips.is_empty(), "В FBX нет анимации костей или объектов");
        let model = Model {
            nodes: scene.nodes.iter().map(|n| model_node(n)).collect(),
            ..Default::default()
        };
        let source = Self::new(&model, 0..model.nodes.len());
        let mut pairs = HashMap::new();
        for (name, joint) in source.joints {
            if let (Some(src), Some(Some(dst))) = (joint, self.joints.get(&name)) {
                pairs.insert(src.node, (src, *dst));
            }
        }
        for clip in &mut clips {
            clip.channels.retain_mut(|track| {
                let Some(&(source, target)) = pairs.get(&track.node) else {
                    return false;
                };
                retarget(track, source, target)
            });
        }
        clips.retain(|clip| !clip.channels.is_empty());
        ensure!(
            !clips.is_empty(),
            "Нет совместимых анимированных костей. Проверьте имена костей FBX и персонажа"
        );
        Ok(clips)
    }
}

fn retarget(track: &mut AnimationChannel, src: Joint, dst: Joint) -> bool {
    track.node = dst.node;
    // Transfer deltas relative to rest, in the destination parent's basis.
    // Positions use the full linear map (including cm to m); rotations do not.
    match &mut track.values {
        AnimationValues::Translations(values) => {
            let basis = dst.parent_world.inverse() * src.parent_world;
            for v in values.iter_mut() {
                *v = dst.rest.translation + basis.transform_vector3(*v - src.rest.translation);
            }
            values.iter().all(|v| v.is_finite())
                && values
                    .iter()
                    .any(|v| !v.abs_diff_eq(dst.rest.translation, 1e-6))
        }
        AnimationValues::Rotations(values) => {
            let basis = dst.parent_rotation.inverse() * src.parent_rotation;
            let offset = src.rest.rotation.inverse() * basis.inverse() * dst.rest.rotation;
            for q in values.iter_mut() {
                *q = (basis * *q * offset).normalize();
            }
            values.iter().all(|q| q.is_finite())
                && values
                    .iter()
                    .any(|q| (q.inverse() * dst.rest.rotation).xyz().length_squared() > 1e-12)
        }
        AnimationValues::Scales(values) => {
            if src.rest.scale.abs().min_element() < 1e-9 {
                return false;
            }
            for v in values.iter_mut() {
                *v = dst.rest.scale * (*v / src.rest.scale);
            }
            values.iter().all(|v| v.is_finite())
                && values.iter().any(|v| !v.abs_diff_eq(dst.rest.scale, 1e-6))
        }
        AnimationValues::Weights(_) => false,
    }
}

// Namespaces are exporter-specific. Keep generic rigs name-based, and account
// for the common LeftArm / upper_arm.L conventions for humanoid limbs.
fn joint_name(name: &str) -> String {
    let name = name
        .rsplit([':', '|'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    let name = name.strip_prefix("mixamorig").unwrap_or(&name);
    for (side, suffix) in [("left", "l"), ("right", "r")] {
        if let Some(limb) = name.strip_prefix(side) {
            let part = match limb {
                "arm" | "upperarm" => "upperarm",
                "forearm" | "lowerarm" => "lowerarm",
                "upleg" | "thigh" | "upperleg" => "upperleg",
                "leg" | "shin" | "lowerleg" => "lowerleg",
                "shoulder" | "hand" | "foot" => limb,
                _ => continue,
            };
            return format!("{part}{suffix}");
        }
    }
    name.to_owned()
}
