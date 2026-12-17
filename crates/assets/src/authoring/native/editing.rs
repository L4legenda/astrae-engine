use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use super::{Document, Entity, PLAY_CAMERA, Source, project_source, resolve, save};

pub fn duplicate_branches(
    document: &Document,
    root: &Path,
    roots: &HashSet<u64>,
) -> Result<(Document, HashMap<u64, u64>)> {
    let (_, source) = save(document, false)?;
    ensure!(
        roots.iter().all(|id| !source.is_inherited(*id)),
        "Для копирования унаследованного узла выберите корень экземпляра"
    );
    let all = owned_branches(document, &source, roots);
    let original_keys: HashSet<_> = roots.iter().map(|id| source.ids[id].as_str()).collect();
    let mut scene = (*source.scene).clone();
    let mut reserved: HashSet<_> = scene
        .entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect();
    let mut originals: Vec<_> = scene
        .entities
        .iter()
        .filter(|entity| all.contains(entity.id.as_str()))
        .cloned()
        .collect();
    let mut ids = HashMap::new();
    let mut next = 0;
    for entity in &originals {
        let id = loop {
            next += 1;
            let candidate = format!("copy_{next}");
            if reserved.insert(candidate.clone()) {
                break candidate;
            }
        };
        ids.insert(entity.id.clone(), id);
    }
    for entity in &mut originals {
        if original_keys.contains(entity.id.as_str()) {
            let name = entity.name.as_deref().unwrap_or(&entity.id);
            let short: String = name.chars().take(115).collect();
            entity.name = Some(format!("{short} — копия"));
        }
        remap_entity(entity, &ids, &HashMap::new());
    }
    scene.entities.extend(originals);
    let copy = project_source(scene, root, Some(&source))?;
    let mapped: HashMap<_, _> = copy
        .native
        .as_ref()
        .context("Копия сцены потеряла источник")?
        .ids
        .iter()
        .map(|(id, name)| (name.as_str(), *id))
        .collect();
    let replacements = source
        .ids
        .iter()
        .filter_map(|(id, name)| {
            let replacement = replacement_id(name, &ids)?;
            Some((*id, *mapped.get(replacement.as_str())?))
        })
        .collect();
    Ok((copy, replacements))
}

pub(super) fn owned_branches<'a>(
    document: &Document,
    source: &'a Source,
    roots: &HashSet<u64>,
) -> HashSet<&'a str> {
    let by_key: HashMap<_, _> = source
        .ids
        .iter()
        .map(|(&id, key)| (key.as_str(), id))
        .collect();
    let mut children = HashMap::<_, Vec<_>>::new();
    for node in &document.nodes {
        if let Some(parent) = node.parent {
            children.entry(parent).or_default().push(node.id);
        }
        let key = &source.ids[&node.id];
        if let Some((mount, _)) = key.rsplit_once('/')
            && let Some(&owner) = by_key.get(mount)
            && node.parent != Some(owner)
        {
            children.entry(owner).or_default().push(node.id);
        }
    }
    let mut seen = roots.clone();
    let mut pending: Vec<_> = roots.iter().copied().collect();
    while let Some(id) = pending.pop() {
        pending.extend(
            children
                .get(&id)
                .into_iter()
                .flatten()
                .copied()
                .filter(|id| seen.insert(*id)),
        );
    }
    seen.into_iter()
        .map(|id| source.ids[&id].as_str())
        .collect()
}

pub fn unpack_instance(document: &Document, root: &Path, id: u64) -> Result<Document> {
    let (_, mut source) = save(document, false)?;
    let owner = source
        .ids
        .get(&id)
        .context("Выберите корень вложенной сцены")?
        .clone();
    let mut scene = (*source.scene).clone();
    let original_index = scene
        .entities
        .iter()
        .position(|entity| entity.id == owner && entity.instance.is_some())
        .context("Выберите корень вложенной сцены")?;
    let instance_resource = scene.entities[original_index]
        .instance
        .as_ref()
        .unwrap()
        .resource
        .clone();
    let prefix = format!("{owner}/");
    let resolved = resolve(&scene, root)?;
    let mut entities: Vec<_> = resolved
        .entities
        .into_iter()
        .filter(|entity| entity.id == owner || entity.id.starts_with(&prefix))
        .collect();
    ensure!(!entities.is_empty(), "Экземпляр сцены не найден");
    let mut ids = HashMap::new();
    let mut reserved: HashSet<_> = scene
        .entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect();
    let mut next = 0;
    for entity in entities.iter().filter(|entity| entity.id != owner) {
        let name = loop {
            next += 1;
            let candidate = format!("unpacked_{next}");
            if reserved.insert(candidate.clone()) {
                break candidate;
            }
        };
        ids.insert(entity.id.clone(), name);
    }
    let mut resources = HashMap::new();
    let mut next = 0;
    for (key, resource) in resolved
        .resources
        .into_iter()
        .filter(|(key, _)| key.starts_with(&prefix))
    {
        let name = loop {
            next += 1;
            let candidate = format!("unpacked_resource_{next}");
            if !scene.resources.contains_key(&candidate) {
                break candidate;
            }
        };
        resources.insert(key, name.clone());
        scene.resources.insert(name, resource);
    }
    scene.entities.remove(original_index);
    for entity in &mut entities {
        if entity.name.is_none()
            && let Some((_, name)) = entity.id.rsplit_once('/')
        {
            entity.name = Some(name.into());
        }
    }
    for entity in scene.entities.iter_mut().chain(&mut entities) {
        remap_entity(entity, &ids, &resources);
    }
    scene.entities.append(&mut entities);
    for value in scene.settings.values_mut() {
        remap_value(value, &ids, &resources);
    }
    if let Some(Value::String(launch)) = scene.settings.get_mut(PLAY_CAMERA) {
        remap_id(launch, &ids);
    }
    for resource in scene.resources.values_mut() {
        if let Some(data) = &mut resource.data {
            remap_value(data, &ids, &resources);
        }
    }
    if !scene.entities.iter().any(|entity| {
        entity
            .instance
            .as_ref()
            .is_some_and(|instance| instance.resource == instance_resource)
    }) && let Some(resource) = scene.resources.remove(&instance_resource)
        && scene.validate().is_err()
    {
        scene.resources.insert(instance_resource, resource);
    }
    for key in std::sync::Arc::make_mut(&mut source.ids).values_mut() {
        remap_id(key, &ids);
    }
    project_source(scene, root, Some(&source))
}

fn replacement_id(address: &str, ids: &HashMap<String, String>) -> Option<String> {
    if let Some(replacement) = ids.get(address) {
        return Some(replacement.clone());
    }
    let (mount, rest) = address.split_once('/')?;
    ids.get(mount).map(|mount| format!("{mount}/{rest}"))
}

fn remap_id(address: &mut String, ids: &HashMap<String, String>) {
    if let Some(replacement) = replacement_id(address, ids) {
        *address = replacement;
    }
}

fn remap_entity(
    entity: &mut Entity,
    ids: &HashMap<String, String>,
    resources: &HashMap<String, String>,
) {
    remap_id(&mut entity.id, ids);
    if let Some(parent) = &mut entity.parent {
        remap_id(parent, ids);
    }
    if let Some(model) = &mut entity.model
        && let Some(new) = resources.get(model)
    {
        model.clone_from(new);
    }
    for value in entity.components.values_mut() {
        remap_value(value, ids, resources);
    }
    if let Some(instance) = &mut entity.instance {
        if let Some(new) = resources.get(&instance.resource) {
            instance.resource.clone_from(new);
        }
        for patch in instance.overrides.values_mut() {
            if let Some(parent) = &mut patch.parent {
                remap_id(parent, ids);
            }
            if let Some(model) = &mut patch.model
                && let Some(new) = resources.get(model)
            {
                model.clone_from(new);
            }
            for value in patch.components.values_mut() {
                remap_value(value, ids, resources);
            }
        }
    }
}

fn remap_value(
    value: &mut Value,
    ids: &HashMap<String, String>,
    resources: &HashMap<String, String>,
) {
    match value {
        Value::Object(fields) => {
            if let Some(Value::String(id)) = fields.get_mut("$entity") {
                remap_id(id, ids);
            } else if let Some(Value::String(id)) = fields.get_mut("$resource") {
                if let Some(new) = resources.get(id) {
                    id.clone_from(new);
                }
            } else {
                for value in fields.values_mut() {
                    remap_value(value, ids, resources);
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                remap_value(value, ids, resources);
            }
        }
        _ => {}
    }
}
