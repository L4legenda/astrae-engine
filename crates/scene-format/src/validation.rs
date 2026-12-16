use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use serde_json::Value;

use crate::{Entity, Error, MAX_ENTITIES, MAX_RESOURCES, Resource, Result, ensure};

pub(crate) fn label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control)
}
pub(crate) fn identifier(value: &str, scoped: bool) -> bool {
    !value.is_empty()
        && value.len() <= if scoped { 8192 } else { 128 }
        && !value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '\\' | '#' | '"'))
        && if scoped {
            value
                .split('/')
                .all(|part| !part.is_empty() && part.len() <= 128)
        } else {
            !value.contains('/')
        }
}
pub fn asset_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 4096
        && !value.starts_with('/')
        && !value.contains(['\\', ':', '#', '\0'])
        && value.split('/').all(|part| {
            !part.is_empty() && part != "." && part != ".." && !part.chars().any(char::is_control)
        })
}

pub(crate) fn validate_parts<'a>(
    resources: &BTreeMap<String, Resource>,
    entities: &'a [Entity],
    resolved: bool,
) -> Result<HashSet<&'a str>> {
    ensure(
        entities.len() <= MAX_ENTITIES && resources.len() <= MAX_RESOURCES,
        "Scene entity/resource limit exceeded",
    )?;
    let mut ids = HashSet::with_capacity(entities.len());
    for entity in entities {
        ensure(
            identifier(&entity.id, resolved) && ids.insert(entity.id.as_str()),
            format!("Invalid or duplicate entity ID {}", entity.id),
        )?;
    }
    for (key, resource) in resources {
        ensure(
            identifier(key, resolved) && identifier(&resource.kind, false),
            format!("Invalid resource ID/type {key}"),
        )?;
        ensure(
            resource.path.is_some() != resource.data.is_some(),
            format!("Resource {key} needs either a path or inline data"),
        )?;
        if let Some(path) = &resource.path {
            ensure(asset_path(path), format!("Invalid asset path {path}"))?;
        }
        if let Some(uid) = &resource.uid {
            ensure(label(uid), format!("Invalid asset UID for {key}"))?;
        }
        if let Some(selector) = &resource.selector {
            ensure(
                label(selector),
                format!("Invalid subasset selector for {key}"),
            )?;
        }
        if let Some(data) = &resource.data {
            validate_value(data, &ids, resources, resolved, 0)?;
        }
    }
    for entity in entities {
        if let Some(name) = &entity.name {
            ensure(label(name), format!("Invalid name for {}", entity.id))?;
        }
        entity.transform.validate()?;
        if let Some(parent) = &entity.parent {
            ensure(
                parent != &entity.id
                    && (ids.contains(parent.as_str()) || (!resolved && parent.contains('/'))),
                format!("Missing or self parent {parent} for {}", entity.id),
            )?;
        }
        if let Some(model) = &entity.model {
            ensure(
                resources.get(model).is_some_and(|r| r.kind == "model"),
                format!("Unknown model resource {model}"),
            )?;
        }
        for (kind, value) in &entity.components {
            ensure(
                identifier(kind, false),
                format!("Invalid component type {kind}"),
            )?;
            validate_value(value, &ids, resources, resolved, 0)?;
        }
        if let Some(instance) = &entity.instance {
            ensure(
                !resolved
                    && resources
                        .get(&instance.resource)
                        .is_some_and(|r| r.kind == "scene" && r.path.is_some()),
                format!("Unknown external scene resource {}", instance.resource),
            )?;
            for (target, patch) in &instance.overrides {
                ensure(
                    identifier(target, true)
                        && target.split('/').all(|part| identifier(part, false)),
                    format!("Invalid override target {target}"),
                )?;
                ensure(
                    !(patch.remove_model && patch.model.is_some()),
                    "Cannot set and remove the same model",
                )?;
                ensure(
                    !(patch.detach && patch.parent.is_some()),
                    "Cannot set and detach the same parent",
                )?;
                if let Some(parent) = &patch.parent {
                    ensure(
                        parent.split('/').all(|part| identifier(part, false))
                            && identifier(parent, true)
                            && (ids.contains(parent.as_str()) || parent.contains('/'))
                            && parent != &format!("{}/{}", entity.id, target),
                        format!("Invalid override parent {parent}"),
                    )?;
                }
                ensure(
                    !patch.remove
                        || (patch.name.is_none()
                            && patch.transform.is_none()
                            && patch.parent.is_none()
                            && !patch.detach
                            && patch.order.is_none()
                            && patch.model.is_none()
                            && !patch.remove_model
                            && patch.components.is_empty()
                            && patch.remove_components.is_empty()),
                    "A removed entity cannot also be edited",
                )?;
                if let Some(name) = &patch.name {
                    ensure(label(name), "Invalid override name")?;
                }
                if let Some(transform) = &patch.transform {
                    transform.validate()?;
                }
                if let Some(model) = &patch.model {
                    ensure(
                        resources.get(model).is_some_and(|r| r.kind == "model"),
                        "Unknown override model",
                    )?;
                }
                let mut removals = HashSet::new();
                for kind in &patch.remove_components {
                    ensure(
                        identifier(kind, false)
                            && removals.insert(kind)
                            && !patch.components.contains_key(kind),
                        "Conflicting or duplicate component removal",
                    )?;
                }
                for (kind, value) in &patch.components {
                    ensure(identifier(kind, false), "Invalid override component type")?;
                    validate_value(value, &ids, resources, resolved, 0)?;
                }
            }
        }
    }
    if entities.iter().any(|entity| entity.parent.is_some()) {
        topological_order(entities, !resolved)?;
    }
    Ok(ids)
}

pub(crate) fn validate_value(
    value: &Value,
    entities: &HashSet<&str>,
    resources: &BTreeMap<String, Resource>,
    resolved: bool,
    depth: usize,
) -> Result<()> {
    ensure(
        depth <= 64,
        "Component/resource data nesting exceeds 64 levels",
    )?;
    match value {
        Value::Object(fields) => {
            if fields.contains_key("$entity") || fields.contains_key("$resource") {
                ensure(
                    fields.len() == 1,
                    "A typed reference cannot contain additional fields",
                )?;
                if let Some(reference) = fields.get("$entity") {
                    let key = reference
                        .as_str()
                        .ok_or_else(|| Error("Entity reference must be a string".into()))?;
                    ensure(
                        entities.contains(key) || (!resolved && key.contains('/')),
                        format!("Dangling entity reference {key}"),
                    )?;
                } else {
                    let key = fields["$resource"]
                        .as_str()
                        .ok_or_else(|| Error("Resource reference must be a string".into()))?;
                    ensure(
                        resources.contains_key(key),
                        format!("Dangling resource reference {key}"),
                    )?;
                }
            } else {
                for value in fields.values() {
                    validate_value(value, entities, resources, resolved, depth + 1)?;
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                validate_value(value, entities, resources, resolved, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Iterative traversal: deeply nested files cannot overflow the call stack.
pub(crate) fn topological_order(entities: &[Entity], allow_deferred: bool) -> Result<Vec<usize>> {
    if entities.iter().all(|entity| entity.parent.is_none()) {
        let mut indices: Vec<_> = (0..entities.len()).collect();
        indices.sort_unstable_by(|a, b| {
            entities[*a]
                .order
                .cmp(&entities[*b].order)
                .then_with(|| entities[*a].id.cmp(&entities[*b].id))
        });
        return Ok(indices);
    }
    let index: HashMap<_, _> = entities
        .iter()
        .enumerate()
        .map(|(i, entity)| (entity.id.as_str(), i))
        .collect();
    let mut children = vec![Vec::new(); entities.len()];
    let mut roots = Vec::new();
    for (i, entity) in entities.iter().enumerate() {
        match entity.parent.as_deref() {
            Some(parent) if index.contains_key(parent) => children[index[parent]].push(i),
            Some(parent) if !allow_deferred => {
                return Err(Error(format!("Missing parent {parent}")));
            }
            _ => roots.push(i),
        }
    }
    let compare = |a: &usize, b: &usize| {
        entities[*a]
            .order
            .cmp(&entities[*b].order)
            .then_with(|| entities[*a].id.cmp(&entities[*b].id))
    };
    roots.sort_unstable_by(compare);
    for group in &mut children {
        group.sort_unstable_by(compare);
    }
    let mut pending: VecDeque<_> = roots.into();
    let mut ordered = Vec::with_capacity(entities.len());
    while let Some(i) = pending.pop_front() {
        ordered.push(i);
        pending.extend(children[i].iter().copied());
    }
    ensure(ordered.len() == entities.len(), "Cyclic entity hierarchy")?;
    Ok(ordered)
}
