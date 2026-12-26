//! Authoring data for bone chains. Only stable joint names and editable curves
//! go in a scene. The rig's sampling positions and simulation state do not.
use crate::model::Model;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum Parameter {
    #[default]
    Inertia,
    Stiffness,
    Damping,
    Gravity,
    Angle,
    Friction,
}

impl Parameter {
    pub const ALL: [Self; 6] = [
        Self::Inertia,
        Self::Stiffness,
        Self::Damping,
        Self::Gravity,
        Self::Angle,
        Self::Friction,
    ];

    pub fn maximum(self) -> u16 {
        match self {
            Self::Angle => 90,
            Self::Friction => 100,
            _ => 300,
        }
    }

    pub fn allows_curve(self) -> bool {
        !matches!(self, Self::Gravity | Self::Friction)
    }

    pub fn initial(self) -> Value {
        match self {
            Self::Angle => Value {
                value: 32,
                keys: vec![Key::new(0, 500, 27), Key::new(1000, 1000, 27)],
                curved: true,
            },
            Self::Friction => Value::constant(20),
            _ => Value::constant(100),
        }
    }
}

/// Positions and ordinates are per mille. Tangents are angles in degrees
/// in normalized graph coordinates. Integer keys round-trip exactly in undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub x: u16,
    pub y: u16,
    pub incoming: i16,
    pub outgoing: i16,
    #[serde(default)]
    pub split: bool,
}

impl Key {
    pub const MAX_ANGLE: i16 = 85;
    pub fn new(x: u16, y: u16, tangent: i16) -> Self {
        Self {
            x,
            y,
            incoming: tangent,
            outgoing: tangent,
            split: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Value {
    /// Percent of authored response, or degrees for an angular limit.
    pub value: u16,
    #[serde(default)]
    pub curved: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
}

impl Value {
    pub const MAX_KEYS: usize = 64;

    pub fn constant(value: u16) -> Self {
        Self {
            value,
            curved: false,
            keys: Vec::new(),
        }
    }

    /// Disabling the curve keeps the artist's keys for a later comparison.
    pub fn set_curved(&mut self, enabled: bool) {
        if enabled && self.keys.is_empty() {
            self.keys = vec![Key::new(0, 1000, 0), Key::new(1000, 1000, 0)];
        }
        self.curved = enabled;
    }

    pub fn factor(&self, depth: f32) -> f32 {
        if !self.curved || self.keys.len() < 2 {
            return 1.;
        }
        let x = depth.clamp(0., 1.) * 1000.;
        let right = self
            .keys
            .partition_point(|p| (p.x as f32) < x)
            .clamp(1, self.keys.len() - 1);
        let a = self.keys[right - 1];
        let b = self.keys[right];
        let width = f32::from(b.x) - f32::from(a.x);
        let t = (x - f32::from(a.x)) / width;
        let u = 1. - t;
        let slope = |angle: i16| (angle as f32).to_radians().tan();
        let y = u * u * (1. + 2. * t) * a.y as f32
            + t * t * (1. + 2. * u) * b.y as f32
            + width * u * t * (u * slope(a.outgoing) - t * slope(b.incoming));
        (y / 1000.).clamp(0., 1.)
    }

    pub fn sample(&self, depth: f32) -> f32 {
        self.value as f32 * self.factor(depth)
    }

    fn validate(&self, param: Parameter) -> Result<()> {
        ensure!(
            self.value <= param.maximum(),
            "{param:?} exceeds {}",
            param.maximum()
        );
        if self.keys.is_empty() {
            ensure!(!self.curved, "{param:?} curve has no keys");
            return Ok(());
        }
        ensure!(param.allows_curve(), "{param:?} is constant along a strand");
        ensure!(
            self.keys.len() <= Self::MAX_KEYS
                && self.keys[0].x == 0
                && self.keys.last().unwrap().x == 1000
                && self.keys.windows(2).all(|pair| pair[0].x < pair[1].x)
                && self.keys.iter().all(|key| key.y <= 1000
                    && [key.incoming, key.outgoing]
                        .iter()
                        .all(|v| (-Key::MAX_ANGLE..=Key::MAX_ANGLE).contains(v))
                    && (key.split || key.incoming == key.outgoing)),
            "invalid {param:?} curve"
        );
        Ok(())
    }
}

pub type Parameters = BTreeMap<Parameter, Value>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub name: String,
    pub roots: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: Parameters,
    /// Sparse per-root changes, independent for each parameter.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub strands: BTreeMap<String, Parameters>,
}

impl Group {
    pub fn inherited(&self, root: &str, param: Parameter) -> bool {
        !self
            .strands
            .get(root)
            .is_some_and(|values| values.contains_key(&param))
    }

    pub fn resolve(&self, root: Option<&str>, param: Parameter) -> Value {
        root.and_then(|r| self.strands.get(r))
            .and_then(|params| params.get(&param))
            .or_else(|| self.parameters.get(&param))
            .cloned()
            .unwrap_or_else(|| param.initial())
    }

    pub fn set(&mut self, root: Option<&str>, param: Parameter, value: Option<Value>) {
        let settings = match root {
            Some(r) => self.strands.entry(r.to_owned()).or_default(),
            None => &mut self.parameters,
        };
        if let Some(value) = value {
            settings.insert(param, value);
        } else {
            settings.remove(&param);
            if let Some(r) = root
                && settings.is_empty()
            {
                self.strands.remove(r);
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub groups: Vec<Group>,
}

impl Profile {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn group(&self, root: &str) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| g.roots.iter().any(|r| r == root))
    }

    pub fn same_rig(&self, other: &Self) -> bool {
        self.groups.len() == other.groups.len()
            && self
                .groups
                .iter()
                .zip(&other.groups)
                .all(|(a, b)| a.name == b.name && a.roots == b.roots)
    }

    pub fn validate(&self) -> Result<()> {
        let mut names = HashSet::new();
        let mut roots = HashSet::new();
        for group in &self.groups {
            ensure!(
                !group.name.trim().is_empty()
                    && names.insert(&group.name)
                    && !group.roots.is_empty(),
                "invalid or empty hair group '{}'",
                group.name
            );
            for root in &group.roots {
                ensure!(
                    !root.trim().is_empty() && roots.insert(root),
                    "duplicate or empty hair root '{root}'"
                );
            }
            ensure!(
                group.strands.keys().all(|r| group.roots.contains(r)),
                "unknown hair override in '{}'",
                group.name
            );
            for values in std::iter::once(&group.parameters).chain(group.strands.values()) {
                for (&param, value) in values {
                    value.validate(param)?;
                }
            }
        }
        Ok(())
    }
}

/// Unambiguous, non-branching chains. A re-export can reorder nodes without
/// changing the mapping. Never assign a stale setting to the next strand.
#[derive(Clone, Default)]
pub struct Layout {
    pub samples: BTreeMap<String, Vec<f32>>,
    /// Model node indices for exactly the chains accepted by measure().
    /// These are resolved again after each import, never serialized.
    pub joints: BTreeMap<String, Vec<usize>>,
}

impl Layout {
    pub fn measure<'a>(model: &Model, roots: impl IntoIterator<Item = &'a str>) -> Self {
        let mut result = Self::default();
        let mut names = HashMap::new();
        let mut children = HashMap::new();
        for (index, node) in model.nodes.iter().enumerate() {
            names
                .entry(node.name.as_str())
                .and_modify(|p| *p = None)
                .or_insert(Some(index));
            if let Some(parent) = node.parent {
                children
                    .entry(parent)
                    .and_modify(|p| *p = None)
                    .or_insert(Some(index));
            }
        }
        let world = model.world_matrices(&model.rest_pose());
        'roots: for root in roots {
            let Some(&Some(mut i)) = names.get(root) else {
                continue;
            };
            let mut joints = vec![i];
            let mut distances = Vec::new();
            let mut length = 0.;
            let mut last = 0.;
            while let Some(child) = children.get(&i) {
                let Some(next) = *child else { continue 'roots };
                last = world[i]
                    .w_axis
                    .truncate()
                    .distance(world[next].w_axis.truncate());
                if last < 1e-5 || !last.is_finite() || distances.len() >= world.len() {
                    continue 'roots;
                }
                length += last;
                distances.push(length);
                i = next;
                joints.push(i);
            }
            let Some(&first) = distances.first() else {
                continue;
            };
            // Joint origins only. The last segment is a virtual tip.
            let end = length + last * TIP_RATIO;
            for d in &mut distances {
                *d = (*d - first) / (end - first);
            }
            distances.push(1.);
            result.samples.insert(root.to_owned(), distances);
            result.joints.insert(root.to_owned(), joints);
        }
        result
    }
}

pub const TIP_RATIO: f32 = 0.9;

#[cfg(test)]
mod tests {
    use super::*;
    use Parameter::*;

    fn profile() -> Profile {
        Profile {
            groups: vec![Group {
                name: "Fringe".into(),
                roots: (0..6).map(|i| format!("root{i}")).collect(),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn per_parameter_override_roundtrips_and_can_resume_inheritance() -> Result<()> {
        let mut scene = profile();
        let g = &mut scene.groups[0];
        let first = Some("root0");
        g.set(None, Inertia, Some(Value::constant(65)));
        g.set(first, Inertia, Some(Value::constant(35)));
        g.set(None, Inertia, Some(Value::constant(75)));
        g.set(None, Damping, Some(Value::constant(125)));
        let mut scene: Profile = serde_json::from_slice(&serde_json::to_vec(&scene)?)?;
        scene.validate()?;
        assert!(scene.same_rig(&profile()));
        let g = &mut scene.groups[0];
        for i in 0..6 {
            let root = format!("root{i}");
            assert_eq!(
                g.resolve(Some(&root), Inertia).value,
                if i == 0 { 35 } else { 75 }
            );
            assert_eq!(g.resolve(Some(&root), Damping).value, 125);
            assert!(g.inherited(&root, Damping));
        }
        g.set(first, Inertia, None);
        assert!(g.strands.is_empty());
        assert_eq!(g.resolve(first, Inertia).value, 75);
        Ok(())
    }

    #[test]
    fn curved_strength_clamps_and_preserves_disabled_handles() -> Result<()> {
        let mut v = Value::constant(60);
        v.set_curved(true);
        v.keys = vec![
            Key::new(0, 100, 0),
            Key {
                x: 250,
                y: 700,
                incoming: 20,
                outgoing: -70,
                split: true,
            },
            Key::new(1000, 500, 0),
        ];
        v.validate(Angle)?;
        assert_eq!(v.sample(-1.), 6.);
        assert_eq!(v.sample(0.25), 42.);
        assert_eq!(v.sample(1.5), 30.);
        assert!(v.sample(0.5) < 30.);
        let before = v.clone();
        v.set_curved(false);
        assert_eq!(v.sample(0.25), 60.);
        let mut restored: Value = serde_json::from_slice(&serde_json::to_vec(&v)?)?;
        restored.set_curved(true);
        assert_eq!(restored, before);
        restored.value = 30;
        for i in 0..=1000 {
            let x = i as f32 / 1000.;
            assert_eq!(restored.sample(x), before.sample(x) * 0.5);
            assert!((0. ..=30.).contains(&restored.sample(x)));
        }
        Ok(())
    }

    #[test]
    fn reject_ambiguous_roots_unknown_overrides_and_corrupt_keys() {
        let mut s = profile();
        s.groups[0]
            .strands
            .insert("absent".into(), Default::default());
        assert!(s.validate().is_err());
        let mut s = profile();
        let mut other = s.groups[0].clone();
        other.name = "Other".into();
        s.groups.push(other);
        assert!(s.validate().is_err());
        assert!(!s.same_rig(&profile()));
        assert!(Value::constant(91).validate(Angle).is_err());
        assert!(Value::constant(101).validate(Friction).is_err());
        for p in [Gravity, Friction] {
            assert!(Angle.initial().validate(p).is_err());
        }
        let mut v = Angle.initial();
        for key in [
            Key::new(0, 0, 0),
            Key::new(1000, 0, 0),
            Key::new(300, 1001, 0),
            Key::new(300, 0, 89),
            Key {
                outgoing: 1,
                ..Key::new(300, 0, 0)
            },
        ] {
            v.keys.insert(1, key);
            assert!(v.validate(Angle).is_err());
            v.keys.remove(1);
        }
        v.keys.clear();
        assert!(v.validate(Angle).is_err());
        assert!(serde_json::from_str::<Value>(r#"{"value":20,"bad":1}"#).is_err());
    }

    #[test]
    fn measured_positions_use_distances_and_survive_reordered_joints() {
        use crate::model::ModelNode;
        use glam::{Mat4, Quat, Vec3};
        let node = |name: &str, parent, dy| ModelNode {
            name: name.into(),
            parent,
            translation: Vec3::Y * dy,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            mesh_transform: Mat4::IDENTITY,
            primitives: vec![],
            skin: None,
            visible: true,
            weights: vec![],
        };
        let mut m = Model {
            nodes: vec![
                node("lock", None, 0.),
                node("mid", Some(0), 0.05),
                node("end", Some(1), 0.02),
                node("tip", Some(2), 0.09),
            ],
            ..Default::default()
        };
        let first = Layout::measure(&m, ["lock", "missing"]);
        assert_eq!(first.samples.len(), 1);
        assert_eq!(first.joints.len(), 1);
        assert_eq!(first.joints["lock"], [0, 1, 2, 3]);
        let samples = &first.samples["lock"];
        assert_eq!(samples.len(), 4);
        assert!((samples[1] - 0.02 / (0.11 + 0.09 * TIP_RATIO)).abs() < 1e-6);
        m.nodes = vec![
            node("end", Some(3), 0.02),
            node("tip", Some(0), 0.09),
            node("lock", None, 0.),
            node("mid", Some(2), 0.05),
        ];
        let reordered = Layout::measure(&m, ["lock"]);
        assert_eq!(reordered.samples, first.samples);
        assert_eq!(reordered.joints["lock"], [2, 3, 0, 1]);
        m.nodes.push(node("lock", None, 0.));
        assert!(Layout::measure(&m, ["lock"]).samples.is_empty());
        assert!(Layout::measure(&m, ["lock"]).joints.is_empty());
        m.nodes[4] = node("fork", Some(3), 0.05);
        assert!(Layout::measure(&m, ["lock"]).samples.is_empty());
    }
}
