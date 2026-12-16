//! Canonical v1 source encoding and JSON decoding helpers.
use std::{collections::BTreeMap, fmt, io::Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Entity, MAX_SOURCE_BYTES, Result, Scene, VERSION, ensure, identity, identity_rotation, one3,
    zero3,
};

impl Scene {
    /// Stable keys and separate property lines keep independent Git edits local.
    /// Only immutable format defaults are omitted. Component data is preserved.
    pub fn to_source(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = Vec::new();
        write!(
            &mut bytes,
            "{{\n  \"format\":\"bevy_scene\",\n  \"version\":{VERSION},\n  \"id\":{},\n  \"name\":{},\n  \"settings\":{},\n  \"resources\":{{",
            serde_json::to_string(&self.id)?,
            serde_json::to_string(&self.name)?,
            serde_json::to_string(&self.settings)?
        )?;
        for (index, (key, resource)) in self.resources.iter().enumerate() {
            if index > 0 {
                bytes.push(b',');
            }
            write!(&mut bytes, "\n    {}:", serde_json::to_string(key)?)?;
            serde_json::to_writer(&mut bytes, resource)?;
        }
        bytes.extend_from_slice(b"\n  },\n  \"entities\":[");
        let mut entities: Vec<_> = self.entities.iter().collect();
        entities.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        for (index, entity) in entities.iter().enumerate() {
            if index > 0 {
                bytes.push(b',');
            }
            bytes.extend_from_slice(b"\n    ");
            write_entity(&mut bytes, entity)?;
        }
        bytes.extend_from_slice(b"\n  ]\n}\n");
        ensure(
            bytes.len() <= MAX_SOURCE_BYTES,
            "Encoded scene exceeds 64 MiB",
        )?;
        Ok(bytes)
    }
}

fn spaces(out: &mut Vec<u8>, indent: usize) {
    out.extend(std::iter::repeat_n(b' ', indent));
}
fn entry(out: &mut Vec<u8>, first: &mut bool, indent: usize, key: &str) -> Result<()> {
    if !*first {
        out.push(b',');
    }
    *first = false;
    out.push(b'\n');
    spaces(out, indent);
    serde_json::to_writer(&mut *out, key)?;
    out.push(b':');
    Ok(())
}
fn field<T: Serialize>(
    out: &mut Vec<u8>,
    first: &mut bool,
    indent: usize,
    key: &str,
    value: &T,
) -> Result<()> {
    entry(out, first, indent, key)?;
    serde_json::to_writer(out, value)?;
    Ok(())
}
fn object_end(out: &mut Vec<u8>, indent: usize) {
    out.push(b'\n');
    spaces(out, indent);
    out.push(b'}');
}
fn write_value(out: &mut Vec<u8>, value: &Value, indent: usize) -> Result<()> {
    if let Value::Object(values) = value
        && !values.is_empty()
        && !values.contains_key("$entity")
        && !values.contains_key("$resource")
    {
        out.push(b'{');
        let mut first = true;
        for (key, value) in values {
            entry(out, &mut first, indent + 2, key)?;
            write_value(out, value, indent + 2)?;
        }
        object_end(out, indent);
        return Ok(());
    }
    serde_json::to_writer(out, value)?;
    Ok(())
}
fn write_entity(out: &mut Vec<u8>, entity: &Entity) -> Result<()> {
    out.push(b'{');
    let mut first = true;
    field(out, &mut first, 6, "id", &entity.id)?;
    if let Some(value) = &entity.name {
        field(out, &mut first, 6, "name", value)?;
    }
    if let Some(value) = &entity.parent {
        field(out, &mut first, 6, "parent", value)?;
    }
    if entity.order != 0 {
        field(out, &mut first, 6, "order", &entity.order)?;
    }
    if !identity(&entity.transform) {
        entry(out, &mut first, 6, "transform")?;
        out.push(b'{');
        let mut pose_first = true;
        if !zero3(&entity.transform.translation) {
            field(
                out,
                &mut pose_first,
                8,
                "translation",
                &entity.transform.translation,
            )?;
        }
        if !identity_rotation(&entity.transform.rotation) {
            field(
                out,
                &mut pose_first,
                8,
                "rotation",
                &entity.transform.rotation,
            )?;
        }
        if !one3(&entity.transform.scale) {
            field(out, &mut pose_first, 8, "scale", &entity.transform.scale)?;
        }
        object_end(out, 6);
    }
    if let Some(value) = &entity.model {
        field(out, &mut first, 6, "model", value)?;
    }
    if let Some(value) = &entity.instance {
        field(out, &mut first, 6, "instance", value)?;
    }
    if !entity.components.is_empty() {
        entry(out, &mut first, 6, "components")?;
        out.push(b'{');
        let mut component_first = true;
        for (key, value) in &entity.components {
            entry(out, &mut component_first, 8, key)?;
            write_value(out, value, 8)?;
        }
        object_end(out, 6);
    }
    object_end(out, 4);
    Ok(())
}

/// serde's normal map decoder silently overwrites duplicate resource IDs.
pub(super) fn unique_map<'de, D, T>(
    deserializer: D,
) -> std::result::Result<BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Visitor<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Visitor<T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map with unique keys")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> std::result::Result<Self::Value, M::Error> {
            let mut result = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, T>()? {
                if result.insert(key.clone(), value).is_some() {
                    return Err(serde::de::Error::custom(format!("Duplicate key {key}")));
                }
            }
            Ok(result)
        }
    }
    deserializer.deserialize_map(Visitor(std::marker::PhantomData))
}

struct UniqueValue(Value);
impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueValue;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON data with unique object keys")
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::Null))
            }
            fn visit_bool<E: serde::de::Error>(
                self,
                v: bool,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> std::result::Result<Self::Value, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| UniqueValue(Value::Number(n)))
                    .ok_or_else(|| E::custom("Non-finite number"))
            }
            fn visit_str<E: serde::de::Error>(
                self,
                v: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_string<E: serde::de::Error>(
                self,
                v: String,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(v.into()))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut access: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = access.next_element::<UniqueValue>()? {
                    values.push(value.0);
                }
                Ok(UniqueValue(Value::Array(values)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut access: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = serde_json::Map::new();
                while let Some(key) = access.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(serde::de::Error::custom(format!(
                            "Duplicate nested key {key}"
                        )));
                    }
                    values.insert(key, access.next_value::<UniqueValue>()?.0);
                }
                Ok(UniqueValue(Value::Object(values)))
            }
        }
        d.deserialize_any(Visitor)
    }
}
pub(super) fn unique_values<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<BTreeMap<String, Value>, D::Error> {
    Ok(unique_map::<D, UniqueValue>(d)?
        .into_iter()
        .map(|(key, value)| (key, value.0))
        .collect())
}
pub(super) fn optional_unique_value<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Value>, D::Error> {
    Ok(Some(UniqueValue::deserialize(d)?.0))
}
