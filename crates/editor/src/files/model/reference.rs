//! Scene references are portable snapshots. Cancelling a drag never writes
//! project data. Multiple instances of the same image share a single GLB.
use super::*;
use crate::files::{self, paths};
use astrae_assets::{authoring::resolve_asset, files::IMAGE_REFERENCES};
use image::ImageEncoder;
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
        let data = crate::images::decode(&resolve_asset(root, path)?, [2048, 2048])?;
        let mut pixels = Vec::with_capacity(data.pixels.len() * 4);
        let mut alpha = false;
        for pixel in data.pixels {
            alpha |= pixel.a() != 255;
            pixels.extend(pixel.to_srgba_unmultiplied());
        }
        let mut png = vec![];
        image::codecs::png::PngEncoder::new(&mut png).write_image(
            &pixels,
            data.size[0] as u32,
            data.size[1] as u32,
            image::ExtendedColorType::Rgba8,
        )?;
        let s = data.source_size;
        let w = s.x / s.x.max(s.y);
        let h = 2. * s.y / s.x.max(s.y);
        let mut part = Part::new("Изображение");
        part.unlit = true;
        part.transparent = alpha;
        part.color = [1.; 4];
        part.texture = Some(0);
        for (x, y, u, v) in [
            (-w, 0., 0., 1.),
            (w, 0., 1., 1.),
            (w, h, 1., 0.),
            (-w, h, 0., 0.),
        ] {
            part.vertex(Vec3::new(x, y, 0.), Vec3::Z, Vec2::new(u, v));
        }
        part.indices = vec![0, 1, 2, 0, 2, 3];
        let model = Model {
            parts: vec![part],
            images: vec![png],
            warnings: vec![],
        };
        let (bytes, _) = model.encode()?;
        let name = format!(
            "Референс · {}",
            path.file_stem().unwrap_or_default().to_string_lossy()
        );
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
