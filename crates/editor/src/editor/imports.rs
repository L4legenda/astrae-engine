//! One background importer per editor. Conversion never runs on the egui
//! thread. Only publishing and indexing compete for the project's file lock.
use super::{Dialog, Editor};
use crate::files::{self, Entry, model::import, pair, transfer};
use anyhow::{Result, ensure};
use astrae_assets::registry::Changes;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread::JoinHandle,
    time::Duration,
};

#[derive(Default)]
pub(crate) struct Queue {
    waiting: VecDeque<Batch>,
    active: Option<Active>,
    pub progress: Option<String>,
    warnings: Vec<String>,
}

struct Batch {
    folder: PathBuf,
    sources: Vec<PathBuf>,
    convert: bool,
}
struct Active {
    thread: JoinHandle<Report>,
    progress: Receiver<String>,
    revision: u64,
}
#[derive(Default)]
struct Report {
    imported: Vec<PathBuf>,
    warnings: Vec<String>,
    index: Option<Result<(Changes, Vec<Entry>)>>,
}

impl Queue {
    pub fn busy(&self) -> bool {
        self.active.is_some() || !self.waiting.is_empty()
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        if let Some(active) = self.active.take() {
            let _ = active.thread.join();
        }
    }
}

impl Editor {
    pub(crate) fn import_files(
        &mut self,
        folder: PathBuf,
        mut sources: Vec<PathBuf>,
        convert: bool,
    ) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        files::paths::checked(&self.root, &folder.join("import.glb").to_string_lossy())?;
        ensure!(
            self.root.join(&folder).is_dir(),
            "Папка назначения не найдена"
        );
        let edits: std::collections::HashSet<_> = sources
            .iter()
            .filter(|path| astrae_assets::files::is_glb(path))
            .map(|path| path.with_extension("editdata"))
            .collect();
        let mut unique = std::collections::HashSet::new();
        sources.retain(|path| {
            (!pair::sidecar(path) || !edits.contains(path)) && unique.insert(path.clone())
        });
        ensure!(!sources.is_empty(), "Выберите файлы для импорта");
        let (pictures, sources): (Vec<_>, Vec<_>) = sources
            .into_iter()
            .partition(|p| astrae_assets::files::is_image(p) && p.is_file() && !p.is_symlink());
        if !pictures.is_empty() {
            ensure!(
                self.images.importing.is_none(),
                "Дождитесь окончания импорта изображений"
            );
            self.import_pictures(folder.clone(), pictures);
        }
        if sources.is_empty() {
            return Ok(());
        }
        self.imports.waiting.push_back(Batch {
            folder,
            sources,
            convert,
        });
        self.start_import();
        Ok(())
    }

    fn start_import(&mut self) {
        if self.imports.active.is_some() {
            return;
        }
        let Some(batch) = self.imports.waiting.pop_front() else {
            return;
        };
        let root = self.root.clone();
        let scanner = self.scanner.clone();
        let (send, progress) = mpsc::channel();
        let total = batch.sources.len();
        self.imports.progress = Some(format!("Импорт · 0 из {total}"));
        let thread = std::thread::spawn(move || {
            let mut report = Report::default();
            for (i, source) in batch.sources.iter().enumerate() {
                let name = source.file_name().unwrap_or_default().to_string_lossy();
                let _ = send.send(format!("Импорт · {} из {total} · {name}", i + 1));
                match import::run(&root, &batch.folder, source, batch.convert) {
                    Ok((path, notes)) => {
                        report.imported.push(path);
                        report
                            .warnings
                            .extend(notes.into_iter().map(|note| format!("{name} · {note}")));
                    }
                    Err(e) => report
                        .warnings
                        .push(format!("{} · {e:#}", source.display())),
                }
            }
            if !report.imported.is_empty() {
                let _ = send.send("Обновление каталога…".into());
                report.index = Some((|| {
                    let _lock = transfer::Lock::idle(&root)?;
                    let changes = scanner.lock().unwrap().run(None)?;
                    Ok((changes, files::scan(&root)?))
                })());
            }
            report
        });
        self.imports.active = Some(Active {
            thread,
            progress,
            revision: self.browser.revision,
        });
    }

    pub(crate) fn poll_imports(&mut self, ctx: &egui::Context) {
        if let Some(active) = &self.imports.active {
            if let Some(progress) = active.progress.try_iter().last() {
                self.imports.progress = Some(progress);
            }
            if !active.thread.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(60));
                crate::mcp::inspect::pending_asset();
                return;
            }
            self.complete_import();
            if self.imports.busy() {
                ctx.request_repaint();
            }
        }
        if !self.imports.busy() && !self.imports.warnings.is_empty() && self.dialog.is_none() {
            self.dialog = Some(Dialog::Report(std::mem::take(&mut self.imports.warnings)));
        }
    }

    fn complete_import(&mut self) {
        let active = self.imports.active.take().unwrap();
        self.imports.progress = None;
        match active.thread.join() {
            Err(_) => self
                .imports
                .warnings
                .push("Импорт был прерван. Обновите каталог.".into()),
            Ok(mut report) => {
                if let Some(path) = report.imported.last() {
                    let message = format!(
                        "Добавлено файлов: {} · {}",
                        report.imported.len(),
                        crate::browser_ui::asset_location(
                            path.parent().unwrap_or(std::path::Path::new(""))
                        )
                    );
                    if active.revision != self.browser.revision {
                        self.refresh_after_change(&message);
                    } else {
                        match report.index.take().unwrap() {
                            Ok((changes, entries)) => {
                                self.apply_external_moves(&changes);
                                self.browser.replace_entries(entries);
                                self.browser.update_missing(&self.root);
                                self.assets_changed = true;
                                let sync = self.sync_manifest(None, true);
                                self.report_asset_update(&message, Ok(()), sync);
                            }
                            Err(e) => {
                                report.warnings.push(format!("Обновление каталога · {e:#}"));
                                self.refresh_after_change(&message);
                            }
                        }
                    }
                    if path.parent() == Some(&self.browser.folder) {
                        self.browser.query.clear();
                        self.browser.focus_file(path.clone());
                    }
                }
                self.imports.warnings.extend(report.warnings);
            }
        }
        self.start_import();
    }

    #[cfg(test)]
    pub(crate) fn wait_for_imports(&mut self) {
        while self.imports.active.is_some() {
            self.complete_import();
        }
        self.poll_imports(&egui::Context::default());
    }
}
