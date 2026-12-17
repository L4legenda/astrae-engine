//! File-manager deletion state: deferred trash removal, Ctrl+Z restore and the
//! state needed by the black-hole/blocked effects.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use egui::{Color32, ColorImage, Rect};

use crate::files::{
    transfer,
    trash::{self, TrashedFile},
};

use super::Editor;

pub(crate) const DELETE_DURATION: f32 = 0.88;
pub(crate) const DELETE_MARGIN: f32 = 56.0;
pub(crate) const BLOCKED_DURATION: f32 = 2.6;

pub(crate) struct DeletedFile {
    pub file: TrashedFile,
    pub snapshot: Arc<ColorImage>,
}

pub(crate) enum PendingStage {
    Waiting { frames: u8 },
    CaptureRequested,
    Animating {
        started: Option<f64>,
        snapshot: Arc<ColorImage>,
    },
}

pub(crate) struct PendingDelete {
    pub id: u64,
    pub path: PathBuf,
    pub stage: PendingStage,
    pub rect: Option<Rect>,
}

pub(crate) struct BlockedDelete {
    pub path: PathBuf,
    pub started: Option<f64>,
    pub rect: Option<Rect>,
}

pub(crate) struct RestoreAnimation {
    pub path: PathBuf,
    pub snapshot: Arc<ColorImage>,
    pub started: Option<f64>,
    pub rect: Option<Rect>,
    pub id: u64,
}

#[derive(Default)]
pub(crate) struct BrowserDeletion {
    pub pending: Option<PendingDelete>,
    pub blocked: Option<BlockedDelete>,
    pub restoring: Option<RestoreAnimation>,
    pub history: Vec<DeletedFile>,
    next_id: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct CaptureRequest {
    pub id: u64,
    pub rect: Rect,
}

pub(crate) enum CardEffect {
    BlackHole {
        snapshot: Arc<ColorImage>,
        progress: f32,
        seed: f32,
        id: u64,
    },
    Blocked {
        age: f32,
        opacity: f32,
    },
}

pub(crate) struct CardOverlay {
    pub path: PathBuf,
    pub effect: CardEffect,
}

impl BrowserDeletion {
    fn next_id(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1);
        self.next_id
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.pending.is_some() || self.restoring.is_some()
    }

    pub(crate) fn capture_request(&self) -> Option<CaptureRequest> {
        let pending = self.pending.as_ref()?;
        if !matches!(pending.stage, PendingStage::CaptureRequested) {
            return None;
        }
        Some(CaptureRequest {
            id: pending.id,
            rect: pending.rect?,
        })
    }

    pub(crate) fn hidden_path(&self) -> Option<&Path> {
        if let Some(pending) = &self.pending
            && matches!(pending.stage, PendingStage::Animating { .. })
        {
            return Some(&pending.path);
        }
        self.restoring.as_ref().map(|restoring| restoring.path.as_path())
    }

    pub(crate) fn tracked_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if let Some(pending) = &self.pending {
            paths.push(pending.path.clone());
        }
        if let Some(blocked) = &self.blocked {
            paths.push(blocked.path.clone());
        }
        if let Some(restoring) = &self.restoring {
            paths.push(restoring.path.clone());
        }
        paths
    }

    pub(crate) fn note_card_rects(&mut self, rects: &[(PathBuf, Rect)]) {
        for (path, rect) in rects {
            if let Some(pending) = &mut self.pending
                && pending.path == *path
            {
                pending.rect = Some(*rect);
            }
            if let Some(blocked) = &mut self.blocked
                && blocked.path == *path
            {
                blocked.rect = Some(*rect);
            }
            if let Some(restoring) = &mut self.restoring
                && restoring.path == *path
            {
                restoring.rect = Some(*rect);
            }
        }
    }

    pub(crate) fn overlays(&self, now: f64) -> Vec<CardOverlay> {
        let mut overlays = Vec::new();
        if let Some(pending) = &self.pending
            && let PendingStage::Animating { started, snapshot } = &pending.stage
        {
            let age = now - started.unwrap_or(now);
            overlays.push(CardOverlay {
                path: pending.path.clone(),
                effect: CardEffect::BlackHole {
                    snapshot: snapshot.clone(),
                    progress: (age / DELETE_DURATION as f64).clamp(0., 1.) as f32,
                    seed: pending.id as f32,
                    id: pending.id,
                },
            });
        }
        if let Some(restoring) = &self.restoring {
            let age = now - restoring.started.unwrap_or(now);
            overlays.push(CardOverlay {
                path: restoring.path.clone(),
                effect: CardEffect::BlackHole {
                    snapshot: restoring.snapshot.clone(),
                    progress: (1. - age / DELETE_DURATION as f64).clamp(0., 1.) as f32,
                    seed: restoring.id as f32,
                    id: restoring.id,
                },
            });
        }
        if let Some(blocked) = &self.blocked {
            let age = (now - blocked.started.unwrap_or(now)).max(0.) as f32;
            let smooth = |x: f32| {
                let x = x.clamp(0., 1.);
                x * x * (3. - 2. * x)
            };
            let opacity = smooth(age / 0.10) * (1. - smooth((age - 1.9) / 0.7));
            overlays.push(CardOverlay {
                path: blocked.path.clone(),
                effect: CardEffect::Blocked { age, opacity },
            });
        }
        overlays
    }
}

impl Editor {
    pub fn is_file_open(&self, path: &Path) -> bool {
        self.tabs
            .iter()
            .any(|tab| tab.path.as_deref() == Some(path))
    }

    pub fn can_restore_deleted_file(&self) -> bool {
        !self.deletion.history.is_empty()
    }

    /// Start deleting a file from the browser. Open files are protected by a
    /// transient seal; other deletions run through the captured-card effect.
    pub fn request_delete_file(&mut self, path: &Path) -> Result<()> {
        if self.deletion.is_busy() {
            return Ok(());
        }
        if self.is_file_open(path) {
            let same_path = self
                .deletion
                .blocked
                .as_ref()
                .is_some_and(|blocked| blocked.path == path);
            let rect = same_path
                .then(|| self.deletion.blocked.as_ref().and_then(|blocked| blocked.rect))
                .flatten();
            self.deletion.blocked = Some(BlockedDelete {
                path: path.to_owned(),
                started: None,
                rect,
            });
            self.status = format!(
                "Нельзя удалить «{}»: сначала закройте вкладку файла",
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            return Ok(());
        }
        let source = self.root.join(path);
        let metadata = std::fs::symlink_metadata(&source)
            .with_context(|| format!("Файл не найден: {}", path.display()))?;
        ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Удалять можно только обычные файлы внутри ассетов"
        );
        let id = self.deletion.next_id();
        self.deletion.pending = Some(PendingDelete {
            id,
            path: path.to_owned(),
            stage: PendingStage::Waiting { frames: 2 },
            rect: None,
        });
        Ok(())
    }

    pub(crate) fn advance_browser_deletion(&mut self, now: f64) {
        let mut finish_delete = None;
        if let Some(pending) = self.deletion.pending.as_mut() {
            match &mut pending.stage {
                PendingStage::Waiting { frames } if pending.rect.is_some() => {
                    *frames = frames.saturating_sub(1);
                    if *frames == 0 {
                        pending.stage = PendingStage::CaptureRequested;
                    }
                }
                PendingStage::Animating { started, .. } => {
                    let start = *started.get_or_insert(now);
                    if now - start >= DELETE_DURATION as f64 {
                        finish_delete = Some(pending.path.clone());
                    }
                }
                _ => {}
            }
        }
        if let Some(path) = finish_delete {
            self.deletion.pending = None;
            self.browser.selected = None;
            let message = format!(
                "Удалён файл · {} · Ctrl+Z — восстановить",
                path.display()
            );
            let scan = self.scanner.run(None).map(drop);
            self.refresh_status(&message, scan, None);
        }
        let blocked_done = self
            .deletion
            .blocked
            .as_ref()
            .is_some_and(|blocked| !self.is_file_open(&blocked.path))
            || self.deletion.blocked.as_mut().is_some_and(|blocked| {
                let start = *blocked.started.get_or_insert(now);
                now - start >= BLOCKED_DURATION as f64
            });
        if blocked_done {
            self.deletion.blocked = None;
        }
        let restore_done = self.deletion.restoring.as_mut().is_some_and(|restoring| {
            let start = *restoring.started.get_or_insert(now);
            now - start >= DELETE_DURATION as f64
        });
        if restore_done {
            self.deletion.restoring = None;
        }
    }

    pub(crate) fn browser_capture_request(&self) -> Option<CaptureRequest> {
        self.deletion.capture_request()
    }

    pub(crate) fn note_browser_card_rects(&mut self, rects: &[(PathBuf, Rect)]) {
        self.deletion.note_card_rects(rects);
    }

    pub(crate) fn receive_browser_snapshot(&mut self, id: u64, image: Option<ColorImage>) {
        let Some(pending) = self.deletion.pending.as_ref() else {
            return;
        };
        if pending.id != id || !matches!(pending.stage, PendingStage::CaptureRequested) {
            return;
        }
        let path = pending.path.clone();
        let snapshot = Arc::new(
            image.unwrap_or_else(|| ColorImage::filled([2, 2], Color32::from_rgb(24, 24, 29))),
        );
        let removed = (|| -> Result<TrashedFile> {
            let _lock = transfer::Lock::idle(&self.root)?;
            Ok(trash::remove(&self.root, &path)?)
        })();
        match removed {
            Ok(file) => {
                if let Some(pending) = self.deletion.pending.as_mut() {
                    pending.stage = PendingStage::Animating {
                        started: None,
                        snapshot: snapshot.clone(),
                    };
                }
                self.deletion.history.push(DeletedFile { file, snapshot });
                self.status = format!(
                    "Удалён файл · {} · Ctrl+Z — восстановить",
                    path.display()
                );
            }
            Err(error) => {
                self.deletion.pending = None;
                self.status = format!("Не удалось удалить файл · {error:#}");
            }
        }
    }

    pub fn restore_last_deleted_file(&mut self) -> Result<()> {
        let Some(last) = self.deletion.history.last() else {
            return Ok(());
        };
        let original = last.file.original.clone();
        let snapshot = last.snapshot.clone();
        // Restoring may interrupt an in-flight deletion animation. The file,
        // when it was already moved to trash, is the latest history entry.
        self.deletion.pending = None;
        self.deletion.restoring = None;
        {
            let _lock = transfer::Lock::idle(&self.root)?;
            trash::restore(&self.root, &last.file).with_context(|| {
                format!("Не удалось восстановить файл · {}", original.display())
            })?;
        }
        self.deletion.history.pop();
        let message = format!("Восстановлен файл · {}", original.display());
        let scan = self.scanner.run(None).map(drop);
        self.refresh_status(&message, scan, None);
        let parent = original.parent().unwrap_or(Path::new("")).to_owned();
        if self.browser.folder != parent {
            self.browser.enter(parent);
        }
        self.browser.selected = Some(original.clone());
        let id = self.deletion.next_id();
        self.deletion.restoring = Some(RestoreAnimation {
            path: original,
            snapshot,
            started: None,
            rect: None,
            id,
        });
        Ok(())
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        if let Err(error) = trash::empty(&self.root) {
            eprintln!("Не удалось очистить корзину при выходе: {error}");
        }
    }
}
