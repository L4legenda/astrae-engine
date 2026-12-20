//! Authoring documents are canonical UTF-8 JSON; runtime data is derived, checked
//! binary. Neither representation contains engine entity IDs or executable code.
mod files;
mod packed;
mod resolve;
mod source;
mod validation;
pub use files::{
    Revision, atomic_create, atomic_replace, atomic_replace_with, atomic_write, read_limited,
};
pub use packed::{EntityView, PackedScene, ResourceView, compress, cook, decompress};
pub use resolve::{
    Dependency, ResolveLimits, ResolvedScene, SceneLoader, resolve, resolve_with_limits,
};

pub use validation::asset_path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, fmt, io};

use source::{optional_unique_value, unique_map, unique_values};
use validation::{label, validate_parts, validate_value};

pub const VERSION: u32 = 1;
pub const MAX_SOURCE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ENTITIES: usize = 1_000_000;
pub const MAX_RESOURCES: usize = 100_000;
pub const MAX_INSTANCE_DEPTH: usize = 64;
pub fn content_digest(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self(error.to_string())
    }
}
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self(error.to_string())
    }
}
pub type Result<T> = std::result::Result<T, Error>;
pub(crate) fn ensure(condition: bool, message: impl Into<String>) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error(message.into()))
    }
}

/// Defaults belong to format version 1, independently of engine defaults.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Transform {
    #[serde(skip_serializing_if = "zero3")]
    pub translation: [f32; 3],
    #[serde(skip_serializing_if = "identity_rotation")]
    pub rotation: [f32; 4],
    #[serde(skip_serializing_if = "one3")]
    pub scale: [f32; 3],
}
fn zero3(value: &[f32; 3]) -> bool {
    *value == [0.0; 3]
}
fn one3(value: &[f32; 3]) -> bool {
    *value == [1.0; 3]
}
fn identity_rotation(value: &[f32; 4]) -> bool {
    *value == [0.0, 0.0, 0.0, 1.0]
}
fn identity(value: &Transform) -> bool {
    *value == Transform::default()
}
impl Default for Transform {
    fn default() -> Self {
        Self {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }
    }
}
impl Transform {
    pub fn validate(&self) -> Result<()> {
        let norm: f32 = self.rotation.iter().map(|value| value * value).sum();
        ensure(
            self.translation
                .iter()
                .chain(&self.rotation)
                .chain(&self.scale)
                .all(|v| v.is_finite())
                && (0.999..=1.001).contains(&norm)
                && self.scale.iter().all(|v| v.abs() >= 1.0e-6),
            "Non-finite, singular or non-unit transform",
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sharing {
    #[default]
    Shared,
    Local,
}
fn shared(value: &Sharing) -> bool {
    *value == Sharing::Shared
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    /// Stable, extensible resource type; the codec does not invoke a loader.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(
        default,
        deserialize_with = "optional_unique_value",
        skip_serializing_if = "Option::is_none"
    )]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "shared")]
    pub sharing: Sharing,
}
impl Resource {
    pub fn external(kind: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            path: Some(path.into()),
            uid: None,
            selector: None,
            data: None,
            sharing: Sharing::Shared,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EntityPatch {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remove: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<Transform>,
    /// New parent ID in the document declaring the override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Move the node to the root of the document declaring the override.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub detach: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remove_model: bool,
    /// Set replaces a whole component. JSON null is a value, never deletion.
    #[serde(
        deserialize_with = "unique_values",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub components: BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove_components: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Instance {
    pub resource: String,
    #[serde(
        default,
        deserialize_with = "unique_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub overrides: BTreeMap<String, EntityPatch>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entity {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Sibling order is explicit and independent of canonical file ordering.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub order: i32,
    #[serde(default, skip_serializing_if = "identity")]
    pub transform: Transform,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<Instance>,
    #[serde(
        default,
        deserialize_with = "unique_values",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub components: BTreeMap<String, Value>,
}
fn is_zero(value: &i32) -> bool {
    *value == 0
}
impl Entity {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: None,
            parent: None,
            order: 0,
            transform: Transform::default(),
            model: None,
            instance: None,
            components: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub name: String,
    #[serde(
        default,
        deserialize_with = "unique_values",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub settings: BTreeMap<String, Value>,
    #[serde(default, deserialize_with = "unique_map")]
    pub resources: BTreeMap<String, Resource>,
    pub entities: Vec<Entity>,
}
impl Scene {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            format: "bevy_scene".into(),
            version: VERSION,
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            settings: BTreeMap::new(),
            resources: BTreeMap::new(),
            entities: Vec::new(),
        }
    }
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        ensure(
            bytes.len() <= MAX_SOURCE_BYTES,
            "Scene source exceeds 64 MiB",
        )?;
        let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
        let scene: Self = serde_json::from_slice(bytes)?;
        scene.validate()?;
        Ok(scene)
    }
    pub fn validate(&self) -> Result<()> {
        ensure(
            self.format == "bevy_scene" && self.version == VERSION,
            format!(
                "Unsupported scene format/version: {}/{}",
                self.format, self.version
            ),
        )?;
        ensure(
            uuid::Uuid::parse_str(&self.id).is_ok_and(|id| !id.is_nil()),
            "Scene ID must be a non-nil UUID",
        )?;
        ensure(label(&self.name), "Invalid scene name")?;
        let ids = validate_parts(&self.resources, &self.entities, false)?;
        for value in self.settings.values() {
            validate_value(value, &ids, &self.resources, false, 0)?;
        }
        Ok(())
    }
}
