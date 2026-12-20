//! File-manager deletion state: deferred trash removal, Ctrl+Z restore and the
//! state needed by the black-hole/blocked effects.
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
};

use anyhow::{Context, Result, ensure};
use astrae_assets::registry::{self, Changes};
use egui::{Color32, ColorImage, Context as EguiContext, Rect};

use crate::files::{
    transfer,
    trash::{self, TrashedFile},
};
use crate::project_manifest::{CatalogItem, Manifest};

use super::Editor;

pub(crate) const DELETE_DURATION: f32 = 0.88;
pub(crate) const DELETE_MARGIN: f32 = 56.0;
pub(crate) const BLOCKED_DURATION: f32 = 2.6;

pub(crate) struct DeletedFile {
    pub id: String,
    pub file: TrashedFile,
    pub snapshot: Arc<ColorImage>,
}

pub(crate) enum PendingStage {
    Waiting {
        frames: u8,
    },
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
    index_update: Option<TrashIndexUpdate>,
    restore_queued: bool,
}

struct TrashIndexUpdate {
    path: PathBuf,
    revision: u64,
    message: String,
    result: Receiver<TrashIndexResult>,
}

struct TrashIndexResult {
    scan: Result<Changes>,
    manifest: Result<Option<(String, Vec<CatalogItem>)>>,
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

    pub(crate) fn needs_frame(&self) -> bool {
        self.blocked.is_some()
            || self.restoring.is_some()
            || self
                .pending
                .as_ref()
                .is_some_and(|pending| !matches!(pending.stage, PendingStage::CaptureRequested))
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
        self.restoring
            .as_ref()
            .map(|restoring| restoring.path.as_path())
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
        if let Some(pending) = &mut self.pending
            && matches!(pending.stage, PendingStage::Waiting { .. })
        {
            pending.rect = rects
                .iter()
                .find_map(|(path, rect)| (pending.path == *path).then_some(*rect));
        }
        for (path, rect) in rects {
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
    pub(crate) fn trash_ready(&self) -> bool {
        !self.deletion.is_busy() && self.deletion.index_update.is_none()
    }

    // Both the animated browser and command dispatch use the same session stack.
    // A command never completes an unrelated pending card capture.
    pub(crate) fn remember_deletion(
        &mut self,
        file: TrashedFile,
        snapshot: Option<Arc<ColorImage>>,
    ) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let snapshot = snapshot
            .unwrap_or_else(|| Arc::new(ColorImage::filled([2, 2], Color32::from_rgb(24, 24, 29))));
        self.deletion.history.push(DeletedFile {
            id: id.clone(),
            file,
            snapshot,
        });
        id
    }

    pub(crate) fn restore_trash_entry(&mut self) -> Result<DeletedFile> {
        let last = self.deletion.history.last().context("Корзина пуста")?;
        trash::restore(&self.root, &last.file).with_context(|| {
            format!(
                "Не удалось восстановить файл · {}",
                last.file.original.display()
            )
        })?;
        Ok(self.deletion.history.pop().unwrap())
    }

    pub fn is_file_open(&self, path: &Path) -> bool {
        self.tabs.iter().any(|tab| tab.source_path() == Some(path))
            || self.images.tabs.iter().any(|tab| tab.path == path)
            || self.stories.tabs.iter().any(|tab| tab.path == path)
    }

    pub fn can_restore_deleted_file(&self) -> bool {
        !self.deletion.history.is_empty()
    }

    /// Start deleting a file from the browser. Open files are protected by a
    /// transient seal; other deletions run through the captured-card effect.
    pub fn request_delete_file(&mut self, path: &Path) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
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
                .then(|| {
                    self.deletion
                        .blocked
                        .as_ref()
                        .and_then(|blocked| blocked.rect)
                })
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

    pub(crate) fn advance_browser_deletion(&mut self, now: f64, wake: &EguiContext) {
        let mut finish_delete = None;
        let mut missing_card = None;
        if let Some(pending) = self.deletion.pending.as_mut() {
            match &mut pending.stage {
                PendingStage::Waiting { frames } => {
                    *frames = frames.saturating_sub(1);
                    if *frames == 0 && self.deletion.index_update.is_none() {
                        pending.stage = PendingStage::CaptureRequested;
                        if pending.rect.is_none() {
                            missing_card = Some(pending.id);
                        }
                    }
                }
                PendingStage::Animating { started, .. } => {
                    let start = *started.get_or_insert(now);
                    if now - start >= DELETE_DURATION as f64 {
                        finish_delete = Some(pending.path.clone());
                    }
                }
                PendingStage::CaptureRequested => {}
            }
        }
        if let Some(id) = missing_card {
            self.receive_browser_snapshot(id, None);
        }
        if let Some(path) = finish_delete {
            self.deletion.pending = None;
            if self.browser.selected.as_ref() == Some(&path) {
                self.browser.selected = None;
            }
            let message = format!("Удалён файл · {} · Ctrl+Z — восстановить", path.display());
            let lock = transfer::Lock::idle(&self.root);
            self.refresh_trash_change(path, None, message, lock, wake);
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
            anyhow::ensure!(!self.is_file_open(&path), "Сначала закройте вкладку файла");
            if astrae_assets::files::is_narrative(&path) || astrae_assets::files::is_image(&path) {
                anyhow::ensure!(
                    !self
                        .stories
                        .tabs
                        .iter()
                        .any(|t| t.content.clone().remap(&path, &path)),
                    "Документ используется в открытой вкладке"
                );
                for file in self.browser.entries.iter().filter(|entry| {
                    !entry.directory
                        && entry.path != path
                        && astrae_assets::files::is_narrative(&entry.path)
                }) {
                    let mut content = astrae_dialogue::Content::read(&self.root, &file.path)
                        .map_err(anyhow::Error::msg)?;
                    anyhow::ensure!(
                        !content.remap(&path, &path),
                        "Ресурс используется в {}",
                        file.path.display()
                    );
                }
            }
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
                self.remember_deletion(file, Some(snapshot));
                self.status = format!("Удалён файл · {} · Ctrl+Z — восстановить", path.display());
            }
            Err(error) => {
                self.deletion.pending = None;
                self.status = format!("Не удалось удалить файл · {error:#}");
            }
        }
    }

    pub fn restore_last_deleted_file(&mut self, wake: &EguiContext) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        if self.deletion.index_update.is_some() {
            self.deletion.restore_queued = true;
            return Ok(());
        }
        let Some(last) = self.deletion.history.last() else {
            return Ok(());
        };
        let original = last.file.original.clone();
        let snapshot = last.snapshot.clone();
        // Restoring may interrupt an in-flight deletion animation. The file,
        // when it was already moved to trash, is the latest history entry.
        let lock = transfer::Lock::idle(&self.root)?;
        self.restore_trash_entry()?;
        self.deletion.pending = None;
        self.deletion.restoring = None;
        let message = format!("Восстановлен файл · {}", original.display());
        let bytes = self
            .root
            .join(&original)
            .metadata()
            .map_or(0, |meta| meta.len());
        self.refresh_trash_change(original.clone(), Some(bytes), message, Ok(lock), wake);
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

    fn refresh_trash_change(
        &mut self,
        path: PathBuf,
        bytes: Option<u64>,
        message: String,
        lock: Result<transfer::Lock>,
        wake: &EguiContext,
    ) {
        self.browser.update_file(path.clone(), bytes);
        self.status.clone_from(&message);
        let (finished, result) = mpsc::channel();
        let scanner = self.scanner.clone();
        let root = self.root.clone();
        let manifest_path = self.manifest_path.clone();
        let entries = self.browser.entries.clone();
        let scope = BTreeSet::from([path.clone()]);
        let wake = wake.clone();
        std::thread::spawn(move || {
            let update = match lock {
                Ok(_lock) => {
                    let scan = scanner.lock().unwrap().run(Some(&scope));
                    let manifest = (|| {
                        let index = scan.is_ok().then(|| registry::index(&root)).transpose()?;
                        let manifest = Manifest::sync(
                            &manifest_path,
                            &root,
                            &entries,
                            None,
                            index.as_deref(),
                        )?;
                        let catalog = manifest.available_catalog(index.as_deref(), &entries);
                        Ok(Some((manifest.title, catalog)))
                    })();
                    TrashIndexResult { scan, manifest }
                }
                Err(error) => TrashIndexResult {
                    scan: Err(error),
                    manifest: Ok(None),
                },
            };
            let _ = finished.send(update);
            wake.request_repaint();
        });
        self.deletion.index_update = Some(TrashIndexUpdate {
            path,
            revision: self.browser.revision,
            message,
            result,
        });
    }

    pub(crate) fn poll_trash_update(&mut self, wake: &EguiContext) {
        let Some(update) = &self.deletion.index_update else {
            return;
        };
        let result = match update.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => TrashIndexResult {
                scan: Err(anyhow::anyhow!(
                    "Фоновое обновление завершилось без результата"
                )),
                manifest: Ok(None),
            },
        };
        self.apply_trash_update(result, wake);
    }

    fn apply_trash_update(&mut self, result: TrashIndexResult, wake: &EguiContext) {
        let update = self.deletion.index_update.take().unwrap();
        self.changed_files.insert(self.root.join(&update.path));
        let scan = result.scan.map(|changes| {
            self.changed_files
                .extend(changes.modified.iter().map(|path| self.root.join(path)));
            for (old, new) in changes.moves {
                self.changed_files
                    .extend([self.root.join(old), self.root.join(new)]);
            }
        });
        let manifest = result.manifest.map(|project| {
            if let Some((title, catalog)) = project
                && self.browser.revision == update.revision
            {
                self.project = title;
                self.browser.replace_catalog(catalog);
            }
        });
        if self.status == update.message || scan.is_err() || manifest.is_err() {
            self.report_asset_update(&update.message, scan, manifest);
        }
        if std::mem::take(&mut self.deletion.restore_queued) {
            let restore = self.restore_last_deleted_file(wake);
            self.report(restore);
        }
    }

    #[cfg(test)]
    pub(crate) fn wait_for_trash_update(&mut self, wake: &EguiContext) {
        while let Some(update) = &self.deletion.index_update {
            let result = update
                .result
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            self.apply_trash_update(result, wake);
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        if let Some(update) = self.deletion.index_update.take() {
            let _ = update.result.recv();
        }
        if let Err(error) = trash::empty(&self.root) {
            eprintln!("Не удалось очистить корзину при выходе: {error}");
        }
    }
}
