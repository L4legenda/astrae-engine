//! Merge edits into the source scene, preserving unknown data, IDs and sibling order.
use super::*;

fn authored_transform(node: &Node) -> format::Transform {
    let [x, y, z] = node.transform.rotation_degrees.map(f32::to_radians);
    format::Transform {
        translation: node.transform.translation,
        rotation: Quat::from_euler(glam::EulerRot::XYZ, x, y, z).into(),
        scale: node
            .axis_scale
            .unwrap_or([1.; 3])
            .map(|axis| axis * node.transform.scale),
    }
}

fn sync_settings(document: &Document, scene: &mut Scene) -> Result<()> {
    if document
        .native
        .as_ref()
        .is_none_or(|source| source.camera != document.camera)
    {
        scene
            .settings
            .insert(CAMERA.into(), serde_json::to_value(document.camera)?);
    }
    // An explicit reset to defaults must take precedence over an imported environment on reopen.
    if scene.settings.contains_key(ENVIRONMENT)
        || scene.settings.contains_key("environment")
        || document.environment != Environment::default()
    {
        scene.settings.insert(
            ENVIRONMENT.into(),
            serde_json::to_value(&document.environment)?,
        );
    }
    if document
        .native
        .as_ref()
        .is_none_or(|source| source.light != document.light)
    {
        scene
            .settings
            .insert(LIGHT.into(), serde_json::to_value(document.light)?);
    }
    Ok(())
}

fn merge_node(
    scene: &mut Scene,
    mut entity: Entity,
    node: &Node,
    ids: &HashMap<u64, String>,
) -> Result<Entity> {
    if entity.name.is_some() || node.name != entity.id {
        entity.name = Some(node.name.clone());
    }
    entity.parent = node.parent.map(|id| ids[&id].clone());
    if project_transform(entity.transform) != (node.transform, node.axis_scale) {
        entity.transform = authored_transform(node);
    }
    if let Some(mesh) = &node.mesh {
        let path = path_string(mesh);
        let current = entity
            .model
            .as_ref()
            .and_then(|key| scene.resources.get(key))
            .and_then(|resource| resource.path.as_deref());
        if current != Some(path.as_str()) {
            let key = scene
                .resources
                .iter()
                .find(|(_, resource)| {
                    resource.kind == "model"
                        && resource.selector.is_none()
                        && resource.path.as_ref() == Some(&path)
                })
                .map(|(key, _)| key.clone())
                .unwrap_or_else(|| {
                    let mut key = format!("model_{}", node.id);
                    while scene.resources.contains_key(&key) {
                        key.push('_');
                    }
                    scene
                        .resources
                        .insert(key.clone(), Resource::external("model", &path));
                    key
                });
            entity.model = Some(key);
        }
        if let Some(resource) = entity
            .model
            .as_ref()
            .and_then(|key| scene.resources.get_mut(key))
        {
            resource.path = Some(path);
            if node.mesh_uid.is_some() {
                resource.uid = node.mesh_uid.clone();
            }
        }
    }
    if entity.components.contains_key(DISPLAY) || !node.visible || node.color != Node::DEFAULT_COLOR
    {
        let mut display = entity
            .components
            .remove(DISPLAY)
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        display.insert("color".into(), serde_json::to_value(node.color)?);
        display.insert("visible".into(), node.visible.into());
        entity.components.insert(DISPLAY.into(), display.into());
    }
    if let Some(material) = &node.material {
        entity
            .components
            .insert(MATERIAL.into(), serde_json::to_value(material)?);
    } else {
        entity.components.remove(MATERIAL);
    }
    if let Some(character) = &node.character {
        entity
            .components
            .insert(CHARACTER.into(), serde_json::to_value(character)?);
    } else {
        entity.components.remove(CHARACTER);
    }
    let imported = entity.components.get("light").and_then(import_light);
    if entity.components.contains_key(SCENE_LIGHT) || node.light != imported {
        entity
            .components
            .insert(SCENE_LIGHT.into(), serde_json::to_value(node.light)?);
    }
    let imported_camera = entity.components.get("camera").and_then(import_camera);
    if entity.components.contains_key(CAMERA_LENS) || node.camera != imported_camera {
        entity
            .components
            .insert(CAMERA_LENS.into(), serde_json::to_value(node.camera)?);
    }
    Ok(entity)
}

// Native scenes load by (order, ID). Keep existing metadata for branches whose
// sibling order already matches the editor, and assign ranks only where needed.
fn preserve_sibling_order(entities: &mut [Entity]) {
    let mut siblings = HashMap::<_, Vec<usize>>::new();
    for (index, entity) in entities.iter().enumerate() {
        siblings
            .entry(entity.parent.clone())
            .or_default()
            .push(index);
    }
    for indices in siblings.values() {
        if indices.windows(2).all(|pair| {
            let [a, b] = [&entities[pair[0]], &entities[pair[1]]];
            (a.order, &a.id) <= (b.order, &b.id)
        }) {
            continue;
        }
        for (rank, &index) in indices.iter().enumerate() {
            entities[index].order = rank as i32;
        }
    }
}

fn sync_inherited(
    document: &Document,
    scene: &mut Scene,
    ids: &HashMap<u64, String>,
) -> Result<()> {
    let Some(source) = &document.native else {
        return Ok(());
    };
    let current: HashMap<_, _> = document.nodes.iter().map(|node| (node.id, node)).collect();
    let mounts: HashMap<_, _> = scene
        .entities
        .iter()
        .enumerate()
        .filter(|(_, entity)| entity.instance.is_some())
        .map(|(index, entity)| (entity.id.clone(), index))
        .collect();
    for (&id, old) in source.inherited.iter() {
        let (mount, path) = source.ids[&id].split_once('/').unwrap();
        let Some(&index) = mounts.get(mount) else {
            continue;
        };
        let overrides = &mut scene.entities[index].instance.as_mut().unwrap().overrides;
        let Some(node) = current.get(&id) else {
            if old
                .parent
                .is_some_and(|parent| source.is_inherited(parent) && !current.contains_key(&parent))
            {
                overrides.remove(path);
            } else {
                overrides.insert(
                    path.into(),
                    EntityPatch {
                        remove: true,
                        ..Default::default()
                    },
                );
            }
            continue;
        };
        if *node == old {
            continue;
        }
        let patch = overrides.entry(path.into()).or_default();
        if node.name != old.name {
            patch.name = Some(node.name.clone());
        }
        if node.transform != old.transform || node.axis_scale != old.axis_scale {
            patch.transform = Some(authored_transform(node));
        }
        if node.parent != old.parent {
            patch.parent = node.parent.map(|parent| ids[&parent].clone());
            patch.detach = patch.parent.is_none();
        }
        if node.visible != old.visible || node.color != old.color {
            patch.remove_components.retain(|kind| kind != DISPLAY);
            let mut display = patch
                .components
                .get(DISPLAY)
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            display.insert("visible".into(), node.visible.into());
            display.insert("color".into(), serde_json::to_value(node.color)?);
            patch.components.insert(DISPLAY.into(), display.into());
        }
        if node.character != old.character {
            patch.remove_components.retain(|kind| kind != CHARACTER);
            patch
                .components
                .insert(CHARACTER.into(), serde_json::to_value(&node.character)?);
        }
        if node.material != old.material {
            patch.remove_components.retain(|kind| kind != MATERIAL);
            patch
                .components
                .insert(MATERIAL.into(), serde_json::to_value(&node.material)?);
        }
        if node.light != old.light {
            patch.components.insert(
                SCENE_LIGHT.into(),
                serde_json::to_value::<Option<SceneLight>>(node.light)?,
            );
            patch.remove_components.retain(|kind| kind != SCENE_LIGHT);
        }
        if node.camera != old.camera {
            patch
                .components
                .insert(CAMERA_LENS.into(), serde_json::to_value(node.camera)?);
            patch.remove_components.retain(|kind| kind != CAMERA_LENS);
        }
    }
    Ok(())
}

fn sync_instance_order(document: &Document, scene: &mut Scene, ids: &HashMap<u64, String>) {
    let Some(source) = &document.native else {
        return;
    };
    if source.inherited.is_empty() {
        return;
    }
    let mut siblings = HashMap::<_, Vec<_>>::new();
    for node in &document.nodes {
        siblings.entry(node.parent).or_default().push(node.id);
    }
    let indices: HashMap<_, _> = scene
        .entities
        .iter()
        .enumerate()
        .map(|(index, entity)| (entity.id.clone(), index))
        .collect();
    for (parent, nodes) in siblings {
        if !nodes.iter().any(|id| source.is_inherited(*id)) {
            continue;
        }
        let present: HashSet<_> = nodes.iter().copied().collect();
        let baseline = source
            .sibling_order
            .get(&parent)
            .into_iter()
            .flatten()
            .copied()
            .filter(|id| present.contains(id));
        if baseline.eq(nodes.iter().copied()) {
            continue;
        }
        for (rank, id) in nodes.into_iter().enumerate() {
            let key = &ids[&id];
            if let Some((mount, path)) = key.split_once('/') {
                if let Some(instance) = indices
                    .get(mount)
                    .and_then(|&index| scene.entities[index].instance.as_mut())
                {
                    instance.overrides.entry(path.into()).or_default().order = Some(rank as i32);
                }
            } else if let Some(&index) = indices.get(key) {
                scene.entities[index].order = rank as i32;
            }
        }
    }
}

pub fn save(document: &Document, new_file: bool) -> Result<(Vec<u8>, Source)> {
    document.validate()?;
    let mut scene = document.native.as_ref().map_or_else(
        || Scene::new(&document.name),
        |source| (*source.scene).clone(),
    );
    if new_file && document.native.is_some() {
        scene.id = Scene::new(&document.name).id;
    }
    scene.name.clone_from(&document.name);
    sync_settings(document, &mut scene)?;
    let mut previous: HashMap<_, _> = std::mem::take(&mut scene.entities)
        .into_iter()
        .map(|entity| (entity.id.clone(), entity))
        .collect();
    let mut ids = HashMap::new();
    let mut reserved: HashSet<_> = previous.keys().cloned().collect();
    let mut next_order = previous
        .values()
        .map(|entity| entity.order)
        .max()
        .unwrap_or(-1)
        .saturating_add(1);
    for node in &document.nodes {
        let original = document
            .native
            .as_ref()
            .and_then(|source| source.ids.get(&node.id));
        let id = match original {
            Some(id) => id.clone(),
            None => {
                let mut id = format!("astrae_{}", node.id);
                while !reserved.insert(id.clone()) {
                    id.push('_');
                }
                id
            }
        };
        ids.insert(node.id, id);
    }
    if document.nodes.iter().any(|node| node.camera.is_some())
        || scene.settings.contains_key(PLAY_CAMERA)
    {
        scene.settings.insert(
            PLAY_CAMERA.into(),
            serde_json::to_value(document.play_camera.map(|id| &ids[&id]))?,
        );
    }
    for node in &document.nodes {
        let id = &ids[&node.id];
        if id.contains('/') {
            continue;
        }
        let entity = previous.remove(id).unwrap_or_else(|| {
            let mut entity = Entity::new(id);
            entity.order = next_order;
            next_order = next_order.saturating_add(1);
            entity
        });
        let entity = merge_node(&mut scene, entity, node, &ids)?;
        scene.entities.push(entity);
    }
    sync_inherited(document, &mut scene, &ids)?;
    preserve_sibling_order(&mut scene.entities);
    sync_instance_order(document, &mut scene, &ids);
    let bytes = scene.to_source()?;
    Ok((bytes, source_snapshot(scene, ids, document)))
}
