//! A linked assignment stores only a project file. Editing it creates an
//! embedded draft with the original revision, so another scene cannot be
//! overwritten by accident. Material files cannot recursively link files.
use super::*;
use crate::{authoring::resolve_asset_ref, files};
use anyhow::Context;
use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const MATERIAL_LIMIT: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialFile {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    /// A draft is rendered and saved in just this scene until explicitly applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_from: Option<[u8; 32]>,
}

impl MaterialFile {
    pub fn new(path: &Path) -> Result<Self> {
        let file = Self {
            path: files::portable_asset_path(path).context("Недопустимый путь материала")?,
            uid: None,
            edited_from: None,
        };
        file.validate()?;
        Ok(file)
    }

    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            files::is_portable_asset_path(&self.path) && files::is_material(Path::new(&self.path)),
            "Ожидается файл .material3d внутри проекта"
        );
        Ok(())
    }

    pub fn resolve(&self, root: &Path) -> Result<PathBuf> {
        self.validate()?;
        let path = resolve_asset_ref(root, Path::new(&self.path), self.uid.as_deref())?;
        ensure!(files::is_material(&path), "Выберите файл материала");
        Ok(path)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Package {
    version: u32,
    material: MaterialStack,
}

pub struct ProjectMaterial {
    pub material: MaterialStack,
    pub revision: [u8; 32],
}

impl ProjectMaterial {
    pub fn read(root: &Path, file: &MaterialFile) -> Result<Self> {
        let bytes = bevy_scene_format::read_limited(&file.resolve(root)?, MATERIAL_LIMIT)?;
        let mut resource = Self::decode(&bytes)?;
        let index = crate::registry::index(root)?;
        resource
            .material
            .edit_references(|path, uid| index.read_ref(path, uid));
        Ok(resource)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= MATERIAL_LIMIT, "Материал превышает 1 МБ");
        let Package {
            version,
            mut material,
        } = serde_json::from_slice(bytes).context("Не удалось прочитать материал")?;
        ensure!(version == 1, "Неизвестная версия материала");
        ensure!(
            material.file.is_none(),
            "Вложенные ссылки на материалы недоступны"
        );
        material.validate()?;
        for layer in material.iter_mut() {
            layer.link = None;
        }
        Ok(Self {
            material,
            revision: bevy_scene_format::content_digest(bytes),
        })
    }

    pub fn encode_for_project(root: &Path, mut material: MaterialStack) -> Result<Vec<u8>> {
        let index = crate::registry::index(root)?;
        material.edit_references(|path, uid| index.save_ref(path, uid));
        Self::encode(material)
    }

    pub fn encode(mut material: MaterialStack) -> Result<Vec<u8>> {
        ensure!(
            !material.follows_file(),
            "Сначала загрузите параметры материала"
        );
        material.file = None;
        for layer in material.iter_mut() {
            layer.link = None;
        }
        material.validate()?;
        let bytes = serde_json::to_vec_pretty(&Package {
            version: 1,
            material,
        })?;
        ensure!(bytes.len() <= MATERIAL_LIMIT, "Материал превышает 1 МБ");
        Ok(bytes)
    }
}

/// Reuse the parsed resource across nodes. Editors invalidate the cache when
/// the project watcher reports a change or the active project changes.
#[derive(Default)]
pub struct MaterialLibrary {
    entries: HashMap<MaterialFile, Arc<ProjectMaterial>>,
    root: PathBuf,
}

impl MaterialLibrary {
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn get(&mut self, root: &Path, file: &MaterialFile) -> Result<Arc<ProjectMaterial>> {
        if self.root != root {
            self.clear();
            self.root = root.into();
        }
        if let Some(material) = self.entries.get(file) {
            return Ok(material.clone());
        }
        let resource = Arc::new(
            ProjectMaterial::read(root, file)
                .with_context(|| format!("Материал «{}» недоступен", file.path))?,
        );
        self.entries.insert(file.clone(), resource.clone());
        Ok(resource)
    }

    pub(super) fn resolve<'a>(
        &mut self,
        root: &Path,
        slots: &'a MaterialSlots,
    ) -> Result<Cow<'a, MaterialSlots>> {
        if !slots.stacks().any(MaterialStack::follows_file) {
            return Ok(Cow::Borrowed(slots));
        }
        let mut result = slots.clone();
        for stack in result.stacks_mut() {
            if let Some(file) = &stack.file
                && file.edited_from.is_none()
            {
                stack.clone_from(&self.get(root, file)?.material);
            }
        }
        Ok(Cow::Owned(result))
    }
}

impl MaterialStack {
    pub fn follow(mut file: MaterialFile) -> Self {
        file.edited_from = None;
        Self {
            file: Some(file),
            ..Default::default()
        }
    }

    pub fn follows_file(&self) -> bool {
        self.file
            .as_ref()
            .is_some_and(|file| file.edited_from.is_none())
    }
}
