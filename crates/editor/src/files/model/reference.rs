//! Scene references are portable snapshots. Cancelling a drag never writes
//! project data. Multiple instances of the same image share a single GLB.
use super::*;
use crate::files::{self, paths};
use astrae_assets::{authoring::resolve_asset, files::IMAGE_REFERENCES};

use std::{
    fs,
    io::{self, Write},
};

pub struct Reference {
    pub name: String,
    bytes: Vec<u8>,
}

impl Reference {
    pub fn prepare(root: &Path, path: &Path) -> Result<Self> {
        ensure!(astrae_assets::files::is_image(path), "Выберите изображение");
        let data = crate::editor::images::decode_rgba(&resolve_asset(root, path)?, [2048, 2048])?;
        let bytes = crate::view::image_reference::plane(data)?;
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let name = format!("Референс · {stem}")
            .chars()
            .filter(|c| !c.is_control())
            .take(128)
            .collect();
        Ok(Self { name, bytes })
    }

    pub fn preview(&self, assets: &mut astrae_assets::Assets) -> Result<astrae_assets::MeshId> {
        let mut file = tempfile::Builder::new().suffix(".glb").tempfile()?;
        file.write_all(&self.bytes)?;
        assets.load_scene_mesh(file.path())
    }

    pub fn publish(&self, root: &Path) -> Result<PathBuf> {
        let root = root.canonicalize()?;
        let mut dir = root.clone();
        for part in Path::new(IMAGE_REFERENCES).iter() {
            let next = dir.join(part);
            match fs::create_dir(&next) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                other => other?,
            }
            let meta = next.symlink_metadata()?;
            ensure!(
                meta.is_dir()
                    && !paths::is_link(&meta)
                    && next.canonicalize()?.parent() == Some(dir.as_path()),
                "Некорректная папка референсов"
            );
            dir = next;
        }
        let name = format!("{}.glb", blake3::hash(&self.bytes).to_hex());
        let target = dir.join(&name);
        if pair::free(&target)? {
            files::atomic_create(&target, &self.bytes)?;
        } else {
            let meta = target.symlink_metadata()?;
            ensure!(
                meta.is_file()
                    && !paths::is_link(&meta)
                    && bevy_scene_format::read_limited(&target, self.bytes.len())? == self.bytes,
                "Файл референса изменён извне"
            );
        }
        Ok(Path::new(IMAGE_REFERENCES).join(name))
    }
}
