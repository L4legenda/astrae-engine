//! Editor-owned document dispatch. Runtime libraries never depend on this module.
use astrae_assets::{dataset::Dataset, files};
use astrae_dialogue::{Character, Content as Narrative, Dialogue};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Dialogue(Dialogue),
    Character(Character),
    Dataset(Dataset),
}

impl From<Narrative> for Content {
    fn from(content: Narrative) -> Self {
        match content {
            Narrative::Dialogue(doc) => Self::Dialogue(doc),
            Narrative::Character(doc) => Self::Character(doc),
        }
    }
}

impl Content {
    pub fn into_narrative(self) -> Option<Narrative> {
        match self {
            Self::Dialogue(doc) => Some(Narrative::Dialogue(doc)),
            Self::Character(doc) => Some(Narrative::Character(doc)),
            Self::Dataset(_) => None,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Dialogue(doc) => &doc.title,
            Self::Character(doc) => &doc.name,
            Self::Dataset(doc) => &doc.title,
        }
    }

    pub fn read(root: &Path, relative: &Path) -> Result<Self, String> {
        if files::is_dataset(relative) {
            crate::files::paths::checked(root, &relative.to_string_lossy())
                .map_err(|e| e.to_string())?;
            Dataset::read(root, relative)
                .map(Self::Dataset)
                .map_err(|e| e.to_string())
        } else {
            Narrative::read(root, relative).map(Into::into)
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Dialogue(doc) => doc.validate(),
            Self::Character(doc) => doc.validate(),
            Self::Dataset(doc) => doc.validate().map_err(|e| e.to_string()),
        }
    }

    pub fn bytes(&self, root: &Path, relative: &Path) -> Result<Vec<u8>, String> {
        match self {
            Self::Dataset(doc) => {
                if !files::is_dataset(relative) {
                    return Err("Ожидается .dataset".into());
                }
                crate::files::paths::checked(root, &relative.to_string_lossy())
                    .map_err(|e| e.to_string())?;
                doc.bytes(root).map_err(|e| e.to_string())
            }
            _ => self.clone().into_narrative().unwrap().bytes(root, relative),
        }
    }

    #[cfg(test)]
    pub fn save(&self, root: &Path, relative: &Path) -> Result<(), String> {
        let bytes = self.bytes(root, relative)?;
        let path = root.join(relative);
        let rev = bevy_scene_format::Revision::read(&path).map_err(|e| e.to_string())?;
        bevy_scene_format::atomic_write(&path, &bytes, rev)
            .map(drop)
            .map_err(|e| e.to_string())
    }

    pub fn remap(&mut self, from: &Path, to: &Path) -> bool {
        let mut changed = false;
        let mut update = |path: &mut String| {
            if let Ok(rest) = Path::new(path).strip_prefix(from) {
                let mapped = if rest.as_os_str().is_empty() {
                    to.to_owned()
                } else {
                    to.join(rest)
                };
                *path = mapped.to_string_lossy().replace('\\', "/");
                changed = true;
            }
        };
        match self {
            Self::Dialogue(doc) => doc.visit_asset_paths_mut(&mut update),
            Self::Character(doc) => doc.visit_asset_paths_mut(&mut update),
            Self::Dataset(doc) => doc.visit_assets_mut(|path, _| update(path)),
        }
        changed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentKind {
    Dialogue,
    Character,
    Dataset,
}

pub fn create(root: &Path, parent: &Path, kind: DocumentKind) -> Result<PathBuf, String> {
    match kind {
        DocumentKind::Dialogue => return astrae_dialogue::create(root, parent, false),
        DocumentKind::Character => return astrae_dialogue::create(root, parent, true),
        DocumentKind::Dataset => {}
    }
    let redirects = astrae_assets::asset_paths::Redirects::read(root).map_err(|e| e.to_string())?;
    for i in 1..10000 {
        let stem = if i == 1 {
            "Новый набор данных".to_owned()
        } else {
            format!("Новый набор данных {i}")
        };
        let path = parent.join(format!("{stem}.dataset"));
        if redirects.resolve(&path).map_err(|e| e.to_string())? != path {
            continue;
        }
        let absolute = crate::files::paths::checked(root, &path.to_string_lossy())
            .map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec_pretty(&Dataset::new(stem)).map_err(|e| e.to_string())?;
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(absolute))
        {
            Ok(mut file) => {
                file.write_all(&bytes)
                    .and_then(|_| file.sync_all())
                    .map_err(|e| e.to_string())?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Не удалось подобрать свободное имя".into())
}
