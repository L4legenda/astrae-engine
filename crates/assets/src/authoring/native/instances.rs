//! Linked scene instances, inherited overrides and asset references.
use super::*;

pub fn remap_source(source: &mut Scene, remap: impl Fn(&Path) -> PathBuf) -> bool {
    let mut changed = false;
    visit_material_refs(&mut source.entities, |path, _| {
        let replacement = path_string(&remap(Path::new(path)));
        changed |= *path != replacement;
        *path = replacement;
    });
    for resource in source.resources.values_mut() {
        if let Some(path) = &mut resource.path {
            let replacement = path_string(&remap(Path::new(path)));
            changed |= replacement != *path;
            *path = replacement;
        }
    }
    if let Some(path) = source
        .settings
        .get_mut(ENVIRONMENT)
        .and_then(|value| value.get_mut("map"))
        && let Some(previous) = path.as_str()
    {
        let replacement = path_string(&remap(Path::new(previous)));
        changed |= replacement != previous;
        *path = replacement.into();
    }
    if let Some(path) = source
        .settings
        .get_mut("environment")
        .and_then(|value| value.get_mut("hdri_asset"))
        .and_then(|value| value.get_mut("asset"))
        && let Some(previous) = path.as_str()
    {
        let replacement = path_string(&remap(Path::new(previous)));
        changed |= replacement != previous;
        *path = replacement.into();
    }
    changed
}

impl Source {
    pub fn same_revision(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.scene, &other.scene) && Arc::ptr_eq(&self.ids, &other.ids)
    }

    pub(in crate::authoring) fn bind_assets(&mut self, index: &registry::Index, saving: bool) {
        let scene = Arc::make_mut(&mut self.scene);
        bind_scene_refs(scene, index);
        if saving {
            visit_material_refs(&mut scene.entities, |path, uid| index.save_ref(path, uid));
            for resource in scene.resources.values_mut() {
                if let Some(path) = &mut resource.path {
                    index.save_ref(path, &mut resource.uid);
                }
            }
        }
        self.links = Arc::new(instance_links(&self.scene, &self.ids));
    }

    pub fn has_instances(&self) -> bool {
        !self.links.is_empty()
    }

    pub fn same_instance_overrides(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.scene, &other.scene) {
            return true;
        }
        if self.links != other.links {
            return false;
        }
        fn instances(scene: &Scene) -> HashMap<&str, &Instance> {
            scene
                .entities
                .iter()
                .filter_map(|entity| {
                    entity
                        .instance
                        .as_ref()
                        .map(|instance| (entity.id.as_str(), instance))
                })
                .collect()
        }
        instances(&self.scene) == instances(&other.scene)
    }

    pub fn instance_path(&self, id: u64) -> Option<&Path> {
        self.links.get(&id).map(PathBuf::as_path)
    }

    pub fn validate_instances(&self, root: &Path) -> Result<()> {
        if self
            .scene
            .entities
            .iter()
            .any(|entity| entity.instance.is_some())
        {
            resolve(&self.scene, root)?;
        }
        Ok(())
    }

    pub fn has_reference(&self, mut matches: impl FnMut(&str, Option<&str>) -> bool) -> bool {
        self.scene.resources.values().any(|resource| {
            resource
                .path
                .as_deref()
                .is_some_and(|path| matches(path, resource.uid.as_deref()))
        })
    }

    pub fn remap(&mut self, remap: impl Fn(&Path) -> PathBuf) -> bool {
        let mut changed = remap_source(Arc::make_mut(&mut self.scene), &remap);
        for node in Arc::make_mut(&mut self.inherited).values_mut() {
            if let Some(slots) = &mut node.material {
                slots.edit_references(|path, _| {
                    let replacement = path_string(&remap(Path::new(path)));
                    changed |= *path != replacement;
                    *path = replacement;
                });
            }
        }
        for path in Arc::make_mut(&mut self.links).values_mut().chain(
            Arc::make_mut(&mut self.inherited)
                .values_mut()
                .filter_map(|node| node.mesh.as_mut()),
        ) {
            let replacement = remap(path);
            changed |= replacement != *path;
            *path = replacement;
        }
        changed
    }

    pub fn is_inherited(&self, id: u64) -> bool {
        self.inherited.contains_key(&id)
    }

    pub fn has_override(&self, id: u64) -> bool {
        let Some((mount, path)) = self.ids.get(&id).and_then(|id| id.split_once('/')) else {
            return false;
        };
        self.scene.entities.iter().any(|entity| {
            entity.id == mount
                && entity
                    .instance
                    .as_ref()
                    .is_some_and(|instance| instance.overrides.contains_key(path))
        })
    }
}

pub fn instantiate(
    document: &Document,
    root: &Path,
    file: &Path,
    position: glam::Vec3,
) -> Result<(Document, u64)> {
    anyhow::ensure!(is_source(file), "Выберите исходный файл .scene");
    let child = read_source(&resolve_asset_ref(root, file, None)?)?;
    let (_, mut source) = save(document, false)?;
    let scene = Arc::make_mut(&mut source.scene);
    let mut path = path_string(file);
    let mut uid = None;
    registry::index(root)?.bind(&mut path, &mut uid);
    let resource = scene
        .resources
        .iter()
        .find(|(_, resource)| resource.kind == "scene" && resource.path.as_deref() == Some(&path))
        .map(|(key, _)| key.clone())
        .unwrap_or_else(|| {
            let mut key = format!("scene_{}", scene.resources.len());
            while scene.resources.contains_key(&key) {
                key.push('_');
            }
            let mut resource = Resource::external("scene", path);
            resource.uid = uid;
            scene.resources.insert(key.clone(), resource);
            key
        });
    let mut key = format!("instance_{}", scene.entities.len());
    while scene.entities.iter().any(|entity| entity.id == key) {
        key.push('_');
    }
    let mut entity = Entity::new(&key);
    entity.name = Some(child.name);
    entity.transform.translation = position.into();
    entity.order = scene
        .entities
        .iter()
        .map(|entity| entity.order)
        .max()
        .unwrap_or(-1)
        .saturating_add(1);
    entity.instance = Some(Instance {
        resource,
        overrides: Default::default(),
    });
    scene.entities.push(entity);
    let scene = scene.clone();
    let next = project_source(scene, root, Some(&source))?;
    let id = next
        .native
        .as_ref()
        .unwrap()
        .ids
        .iter()
        .find_map(|(id, authored)| (authored == &key).then_some(*id))
        .context("Экземпляр сцены не найден")?;
    Ok((next, id))
}

pub fn reset_override(document: &Document, root: &Path, id: u64) -> Result<Document> {
    let (_, mut source) = save(document, false)?;
    let key = source
        .ids
        .get(&id)
        .context("Узел не принадлежит вложенной сцене")?;
    let (mount, path) = key
        .split_once('/')
        .map_or((key.as_str(), None), |(mount, path)| (mount, Some(path)));
    let descendants = path.map(|_| {
        editing::owned_branches(document, &source, &HashSet::from([id]))
            .into_iter()
            .map(str::to_owned)
            .collect::<HashSet<_>>()
    });
    let scene = Arc::make_mut(&mut source.scene);
    let instance = scene
        .entities
        .iter_mut()
        .find(|entity| entity.id == mount)
        .and_then(|entity| entity.instance.as_mut())
        .context("Узел не принадлежит вложенной сцене")?;
    if let Some((path, descendants)) = path.zip(descendants) {
        let prefix = format!("{path}/");
        instance.overrides.retain(|target, _| {
            target != path
                && !target.starts_with(&prefix)
                && !descendants.contains(format!("{mount}/{target}").as_str())
        });
    } else {
        instance.overrides.clear();
    }
    let scene = scene.clone();
    project_source(scene, root, Some(&source))
}

pub fn refresh_instances(document: &Document, root: &Path) -> Result<Option<Document>> {
    if document
        .native
        .as_ref()
        .is_none_or(|source| source.links.is_empty())
    {
        return Ok(None);
    }
    let (_, source) = save(document, false)?;
    let mut scene = (*source.scene).clone();
    let index = registry::index(root)?;
    bind_scene_refs(&mut scene, &index);
    project_source(scene, root, Some(&source)).map(Some)
}
