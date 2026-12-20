//! Adapts PhotoCraft's lossless manifest and tile APIs to the Astrae container.
//! No ZIP or .pcraft document is embedded in a .pastrae.
use std::{fs, io::Cursor, path::Path};

use anyhow::{Context, Result, ensure};
use astrae_assets::images::{
    Archive,
    archive::{Metadata, Writer, manifest},
    companion, is_document,
};
use photocraft_doc::Document;
use photocraft_format::{ByteSource, FormatError, LoadOptions, PcraftWriter, TileShare};

use crate::{ModelReference, PhotoDocument, document};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Version {
    pub source: Option<[u8; 32]>,
    pub layers: [u8; 32],
}

pub struct Save {
    pub(crate) frames: Vec<Document>,
    pub(crate) revisions: Vec<u64>,
    pub(crate) current: usize,
    pub(crate) fps: u32,
    pub(crate) layout: u64,
    pub version: Version,
}

/// Immutable output for the host's recoverable two-file transaction.
pub struct Prepared {
    pub source: Option<Vec<u8>>,
    pub layers: Vec<u8>,
    pub version: Version,
}

struct Frame<'a> {
    archive: &'a Archive,
    manifest: String,
}

impl ByteSource for Frame<'_> {
    fn get(&self, path: &str, max: usize) -> photocraft_format::Result<Vec<u8>> {
        let key = if path == "manifest.json" {
            &self.manifest
        } else {
            path
        };
        self.archive
            .get(key, max)
            .map_err(|e| FormatError::Corrupt(e.to_string()))
    }
}

fn digest(path: &Path) -> Result<[u8; 32]> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Ожидался файл {}",
        path.display()
    );
    let mut hash = blake3::Hasher::new();
    hash.update_reader(fs::File::open(path)?)?;
    Ok(*hash.finalize().as_bytes())
}

fn check(frame: &Document) -> Result<()> {
    document::validate(frame).map_err(anyhow::Error::msg)?;
    ensure!(
        !frame
            .walk()
            .into_iter()
            .any(|(_, _, layer)| ModelReference::read(layer)
                .is_some_and(|model| model.pending_frame.is_some())),
        "Дождитесь отрисовки 3D-слоя"
    );
    Ok(())
}

type Loaded = (Document, Vec<Document>, usize, u32, Version);

pub(crate) fn load(path: &Path) -> Result<Loaded> {
    let standalone = is_document(path);
    let native = companion(path);
    if !standalone && !native.try_exists()? {
        ensure!(
            path.symlink_metadata()?.is_file() && fs::metadata(path)?.len() <= 256 << 20,
            "Файл превышает допустимый размер"
        );
        let original = fs::read(path)?;
        let doc = PhotoDocument::decode(path, &original).map_err(anyhow::Error::msg)?;
        let hash = *blake3::hash(&original).as_bytes();
        let prepared = encode(std::slice::from_ref(&doc), 0, 12, None, None, Some(hash))?;
        ensure!(
            digest(path)? == hash,
            "Изображение изменено во время открытия"
        );
        photocraft_format::write_noreplace(&native, &prepared.layers)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        return Ok((doc, vec![], 0, 12, prepared.version));
    }
    let layers = digest(&native)?;
    let archive = Archive::open(&native)?;
    ensure!(!archive.cooked(), "Игровой ресурс не содержит слоёв");
    let info = archive.info();
    let source = if standalone {
        None
    } else {
        let value = digest(path)?;
        ensure!(
            info.source_hash.as_deref() == Some(blake3::Hash::from_bytes(value).to_hex().as_str()),
            "Картинка изменена вне редактора. Сохраните копию или восстановите связанную версию."
        );
        Some(value)
    };
    let limits = LoadOptions {
        max_canvas_pixels: document::MAX_PIXELS,
        max_canvas_side: document::MAX_SIDE,
        max_total_bytes: 512 << 20,
        max_blob_bytes: 128 << 20,
        ..Default::default()
    };
    let mut shared = TileShare::default();
    let mut frames = Vec::new();
    for index in 0..info.frames.len() {
        let src = Frame {
            archive: &archive,
            manifest: manifest(index),
        };
        let frame = photocraft_format::load_bytes_source_shared(&src, &limits, &mut shared)
            .with_context(|| format!("Загрузка кадра {}", index + 1))?;
        check(&frame)?;
        ensure!(
            frame.size.width == info.width && frame.size.height == info.height,
            "Несовпадающие размеры кадров"
        );
        frames.push(frame);
    }
    Ok((
        frames.remove(0),
        frames,
        info.current,
        info.fps,
        Version { source, layers },
    ))
}

impl Save {
    /// Rebuild a complete pair from the live document. A recovery copy must
    /// not read or reuse anything from a possibly replaced source or archive.
    pub fn prepare_copy(&self, path: &Path) -> Result<Prepared> {
        encode(&self.frames, self.current, self.fps, None, Some(path), None)
    }

    pub fn prepare(&self, path: &Path) -> Result<Prepared> {
        let native = companion(path);
        ensure!(
            self.version.layers == digest(&native)?,
            "Слои изменены другим приложением"
        );
        let file = Archive::open(&native)?;
        if let Some(expected) = self.version.source {
            ensure!(
                digest(path)? == expected,
                "Оригинал изменён другим приложением"
            );
        }
        encode(
            &self.frames,
            self.current,
            self.fps,
            Some(&file),
            self.version.source.map(|_| path),
            self.version.source,
        )
    }
}

fn encode(
    frames: &[Document],
    current: usize,
    fps: u32,
    previous: Option<&Archive>,
    source: Option<&Path>,
    mut source_hash: Option<[u8; 32]>,
) -> Result<Prepared> {
    let first = frames.first().context("Отсутствует первый кадр")?;
    let mut info = Metadata {
        width: first.size.width,
        height: first.size.height,
        fps,
        current,
        ..Default::default()
    };
    let mut layers = Vec::new();
    let mut writer = Writer::new(&mut layers, false)?;
    let mut tiles = PcraftWriter::new();
    let mut original = None;
    let reuse = |key: &str| previous?.get(key, 128 << 20).ok();
    for (i, frame) in frames.iter().enumerate() {
        check(frame)?;
        ensure!(frame.size == first.size, "Размеры кадров должны совпадать");
        let parts = tiles.save_objects(frame, &|key| writer.contains(key), Some(&reuse))?;
        let name = manifest(i);
        let same = previous.is_some_and(|p| {
            p.get(&name, 32 << 20)
                .is_ok_and(|old| old == parts.manifest)
        });
        writer.add(&name, &parts.manifest)?;
        for (key, object) in parts.objects {
            if !writer.contains(&key) {
                writer.add(&key, &object)?;
            }
        }
        // Keep previous composite bytes for a frame that did not change.
        if same
            && let Some(archive) = previous
            && let Some(key) = archive.info().frames.get(i)
            && let Ok(bytes) = archive.get(key, 80 << 20)
            && let Some(thumb) = if i == 0 {
                archive.get("thumbnail", 4 << 20).ok()
            } else {
                Some(vec![])
            }
        {
            if !writer.contains(key) {
                writer.add(key, &bytes)?;
            }
            info.frames.push(key.clone());
            if i == 0 {
                writer.add("thumbnail", &thumb)?;
            }
            continue;
        }
        let image = document::composite(frame);
        info.frames.push(writer.rgba(&image.pixels)?);
        if i == 0 {
            // A renamed or regrouped layer can change the manifest without
            // changing the composite. Avoid a lossy JPEG re-encode in that case.
            let unchanged = previous.is_some_and(|old| {
                let meta = old.info();
                (meta.width, meta.height) == (info.width, info.height)
                    && meta.frames.first() == info.frames.first()
            });
            if let Some(path) = source
                && !unchanged
            {
                let format = document::source_format(path).map_err(anyhow::Error::msg)?;
                let bytes = document::encode_source(format, &image).map_err(anyhow::Error::msg)?;
                source_hash = Some(*blake3::hash(&bytes).as_bytes());
                original = Some(bytes);
            }
            let pixels = image::RgbaImage::from_raw(info.width, info.height, image.pixels)
                .context("Неверный размер изображения")?;
            let thumbnail = image::DynamicImage::ImageRgba8(pixels).thumbnail(256, 256);
            let mut png = Cursor::new(Vec::new());
            thumbnail.write_to(&mut png, image::ImageFormat::Png)?;
            writer.add("thumbnail", png.get_ref())?;
        }
    }
    info.source_hash = source_hash.map(|hash| blake3::Hash::from_bytes(hash).to_hex().to_string());
    writer.finish(info)?;
    let version = Version {
        source: source_hash,
        layers: *blake3::hash(&layers).as_bytes(),
    };
    Ok(Prepared {
        source: original,
        layers,
        version,
    })
}
