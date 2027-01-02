//! PAStrae v1. Payloads are addressed by a checksummed index at the end
//! of the file. Readers seek directly to a thumbnail, frame or source tile.
use std::{
    collections::BTreeMap,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Mutex,
};

use anyhow::{Context, Result, ensure};
use astrae_io::File;
use serde::{Deserialize, Serialize};

pub const MAX_SIDE: u32 = 8192;
pub const MAX_PIXELS: u64 = 16_777_216;
pub const MAX_FRAMES: usize = 4096;
const MAX_INDEX: usize = 64 << 20;
const FOOTER: u64 = 40;
const VERSION: u32 = 1;
const AUTHORING: &[u8; 8] = b"PASTRAE\0";
const GAME: &[u8; 8] = b"PASTRAEB";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    start: u64,
    size: u64,
    checksum: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Metadata {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub current: usize,
    /// Keys of ready-to-use RGBA frames in playback order.
    pub frames: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_hash: Option<String>,
}

impl Metadata {
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=MAX_SIDE).contains(&self.width)
                && (1..=MAX_SIDE).contains(&self.height)
                && u64::from(self.width) * u64::from(self.height) <= MAX_PIXELS,
            "Недопустимый размер холста Astrae"
        );
        ensure!(
            (1..=MAX_FRAMES).contains(&self.frames.len())
                && self.current < self.frames.len()
                && matches!(self.fps, 4 | 8 | 12 | 18 | 24),
            "Некорректная анимация Astrae"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Index {
    info: Metadata,
    blocks: BTreeMap<String, Entry>,
}

pub struct Archive {
    file: Mutex<File>,
    index: Index,
    cooked: bool,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("Открытие {}", path.display()))?;
        let length = file.metadata()?.len();
        ensure!(length >= 12 + FOOTER, "Обрезанный файл Astrae");
        let mut header = [0; 12];
        file.read_exact(&mut header)?;
        let cooked = &header[..8] == GAME;
        ensure!(
            cooked || &header[..8] == AUTHORING,
            "Неизвестный формат изображения"
        );
        ensure!(
            header[8..] == VERSION.to_le_bytes(),
            "Неизвестная версия изображения Astrae"
        );
        file.seek(SeekFrom::End(-(FOOTER as i64)))?;
        let mut size = [0; 8];
        let mut checksum = [0; 32];
        file.read_exact(&mut size)?;
        file.read_exact(&mut checksum)?;
        let size = u64::from_le_bytes(size);
        ensure!(
            size <= MAX_INDEX as u64 && size <= length - FOOTER - 12,
            "Некорректный индекс изображения"
        );
        let start = length - FOOTER - size;
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![0; size as usize];
        file.read_exact(&mut bytes)?;
        ensure!(
            blake3::hash(&bytes).as_bytes() == &checksum,
            "Повреждён индекс изображения"
        );
        let index: Index = serde_json::from_slice(&bytes)?;
        index.info.validate()?;
        for entry in index.blocks.values() {
            ensure!(
                entry.start >= 12 && entry.start <= start && entry.size <= start - entry.start,
                "Повреждён блок изображения"
            );
        }
        for (i, key) in index.info.frames.iter().enumerate() {
            ensure!(
                key.starts_with("rgba/") && index.blocks.contains_key(key),
                "Отсутствует кадр {}",
                i + 1
            );
            ensure!(
                cooked || index.blocks.contains_key(&manifest(i)),
                "Нет слоёв кадра {}",
                i + 1
            );
        }
        Ok(Self {
            file: Mutex::new(file),
            index,
            cooked,
        })
    }

    pub fn info(&self) -> &Metadata {
        &self.index.info
    }
    pub fn cooked(&self) -> bool {
        self.cooked
    }
    pub fn get(&self, key: &str, limit: usize) -> Result<Vec<u8>> {
        let entry = self
            .index
            .blocks
            .get(key)
            .with_context(|| format!("Не найден блок {key}"))?;
        ensure!(entry.size <= limit as u64, "Слишком большой блок {key}");
        let mut buf = vec![0; entry.size as usize];
        {
            let mut file = self
                .file
                .lock()
                .map_err(|_| anyhow::anyhow!("Файл изображения недоступен"))?;
            file.seek(SeekFrom::Start(entry.start))?;
            file.read_exact(&mut buf)?;
        }
        ensure!(
            blake3::hash(&buf).to_hex().as_str() == entry.checksum,
            "Повреждён блок {key}"
        );
        Ok(buf)
    }

    pub fn frame(&self, index: usize) -> Result<image::RgbaImage> {
        let info = self.info();
        let key = info.frames.get(index).context("Нет такого кадра")?;
        let bytes = self.get(key, 80 << 20)?;
        let size = info.width as usize * info.height as usize * 4;
        #[cfg(not(target_arch = "wasm32"))]
        let pixels = zstd::bulk::decompress(&bytes, size)?;
        #[cfg(target_arch = "wasm32")]
        let pixels = {
            let mut decoded = Vec::with_capacity(size);
            ruzstd::decoding::StreamingDecoder::new(bytes.as_slice())?
                .take(size as u64 + 1)
                .read_to_end(&mut decoded)?;
            decoded
        };
        ensure!(pixels.len() == size, "Некорректный размер кадра");
        image::RgbaImage::from_raw(info.width, info.height, pixels).context("Повреждён кадр")
    }

    pub fn frame_at(&self, seconds: f64) -> Result<image::RgbaImage> {
        self.frame((seconds * self.info().fps as f64) as usize % self.info().frames.len())
    }

    pub fn cook(&self, dest: impl Write) -> Result<()> {
        ensure!(!self.cooked, "Ожидался документ .pastrae");
        let mut writer = Writer::new(dest, true)?;
        for key in &self.info().frames {
            if !writer.contains(key) {
                writer.add(key, &self.get(key, 80 << 20)?)?;
            }
        }
        writer.finish(Metadata {
            source_hash: None,
            current: 0,
            ..self.info().clone()
        })
    }
}

pub fn manifest(frame: usize) -> String {
    format!("layers/{frame}")
}

pub struct Writer<W> {
    output: W,
    offset: u64,
    blocks: BTreeMap<String, Entry>,
}

impl<W: Write> Writer<W> {
    pub fn new(mut output: W, cooked: bool) -> Result<Self> {
        output.write_all(if cooked { GAME } else { AUTHORING })?;
        output.write_all(&VERSION.to_le_bytes())?;
        Ok(Self {
            output,
            offset: 12,
            blocks: BTreeMap::new(),
        })
    }
    pub fn contains(&self, key: &str) -> bool {
        self.blocks.contains_key(key)
    }
    pub fn add(&mut self, key: &str, bytes: &[u8]) -> Result<()> {
        ensure!(!self.contains(key), "Повторный блок {key}");
        let size = bytes.len() as u64;
        self.blocks.insert(
            key.into(),
            Entry {
                start: self.offset,
                size,
                checksum: blake3::hash(bytes).to_hex().to_string(),
            },
        );
        self.output.write_all(bytes)?;
        self.offset += size;
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn rgba(&mut self, pixels: &[u8]) -> Result<String> {
        let key = format!("rgba/{}", blake3::hash(pixels).to_hex());
        if !self.contains(&key) {
            self.add(&key, &zstd::bulk::compress(pixels, 3)?)?;
        }
        Ok(key)
    }
    pub fn finish(mut self, info: Metadata) -> Result<()> {
        info.validate()?;
        let data = serde_json::to_vec(&Index {
            info,
            blocks: self.blocks,
        })?;
        ensure!(
            data.len() <= MAX_INDEX,
            "Слишком большой индекс изображения"
        );
        self.output.write_all(&data)?;
        self.output.write_all(&(data.len() as u64).to_le_bytes())?;
        self.output.write_all(blake3::hash(&data).as_bytes())?;
        self.output.flush()?;
        Ok(())
    }
}
