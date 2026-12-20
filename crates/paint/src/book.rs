use crate::{FrameState, PhotoDocument, Save, Version, storage};
use anyhow::{Result, ensure};
use astrae_assets::images::archive::MAX_FRAMES;
use std::path::Path;

/// One live frame and its parked siblings. Revisions are unique for the life
/// of the book, so switching frames cannot accidentally reuse a stale preview.
pub struct Book {
    pub live: PhotoDocument,
    frames: Vec<Option<FrameState>>,
    current: usize,
    fps: u32,
    layout: u64,
    saved_layout: u64,
    version: Version,
}

impl Book {
    pub fn open(source: &Path) -> Result<Self> {
        let (first, rest, current, fps, version) = storage::load(source)?;
        let mut live = PhotoDocument::from_layers(first);
        let mut frames = vec![None];
        frames.extend(rest.into_iter().map(|f| Some(live.parked_frame(f))));
        let mut book = Self {
            live,
            frames,
            current: 0,
            fps,
            layout: 0,
            saved_layout: 0,
            version,
        };
        book.select(current)?;
        Ok(book)
    }

    pub fn count(&self) -> usize {
        self.frames.len()
    }
    pub fn current(&self) -> usize {
        self.current
    }
    pub fn fps(&self) -> u32 {
        self.fps
    }
    pub fn dirty(&self) -> bool {
        self.live.dirty()
            || self.layout != self.saved_layout
            || self.frames.iter().flatten().any(FrameState::dirty)
    }

    pub fn set_fps(&mut self, fps: u32) {
        if matches!(fps, 4 | 8 | 12 | 18 | 24) && self.fps != fps {
            self.fps = fps;
            self.layout += 1;
        }
    }
    pub fn frame(&self, index: usize) -> &photocraft_doc::Document {
        self.frames[index]
            .as_ref()
            .map_or(&self.live.document, FrameState::document)
    }
    pub fn revision(&self, index: usize) -> u64 {
        self.frames[index]
            .as_ref()
            .map_or(self.live.revision, FrameState::revision)
    }
    pub fn select(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.count(), "Неизвестный кадр");
        if self.current != index {
            self.finish_nested()?;
            let Some(next) = self.frames[index].take() else {
                anyhow::bail!("Кадр недоступен")
            };
            self.frames[self.current] = Some(self.live.swap_frame(next));
            self.current = index;
        }
        Ok(())
    }
    pub fn insert(&mut self, duplicate: bool) -> Result<()> {
        ensure!(
            self.count() < MAX_FRAMES,
            "Достигнут предел в {MAX_FRAMES} кадров"
        );
        self.finish_nested()?;
        let new = if duplicate {
            self.live.frame_copy()
        } else {
            self.live.blank_frame(&format!("Кадр {}", self.count() + 1))
        };
        self.frames.insert(self.current + 1, Some(new));
        self.layout += 1;
        self.select(self.current + 1)
    }
    pub fn remove(&mut self) -> Result<()> {
        ensure!(self.count() > 1, "Нельзя удалить последний кадр");
        let deleted = self.current;
        self.select(if deleted > 0 { deleted - 1 } else { 1 })?;
        self.frames.remove(deleted);
        if self.current > deleted {
            self.current -= 1;
        }
        self.layout += 1;
        Ok(())
    }
    fn finish_nested(&mut self) -> Result<()> {
        while self.live.editing_smart() {
            self.live.finish_smart().map_err(anyhow::Error::msg)?;
        }
        Ok(())
    }
    /// Take a copy-on-write snapshot for an asynchronous save.
    pub fn snapshot(&mut self) -> Result<Save> {
        self.finish_nested()?;
        Ok(Save {
            frames: (0..self.count()).map(|i| self.frame(i).clone()).collect(),
            revisions: (0..self.count()).map(|i| self.revision(i)).collect(),
            current: self.current,
            fps: self.fps,
            version: self.version,
            layout: self.layout,
        })
    }
    pub fn saved(&mut self, save: &Save, version: Version) {
        self.version = version;
        if self.layout == save.layout {
            self.saved_layout = save.layout;
            for (slot, &rev) in self.frames.iter_mut().zip(&save.revisions) {
                if let Some(parked) = slot {
                    parked.mark_saved(rev)
                } else {
                    self.live.saved_revision = rev;
                }
            }
        }
    }
}
