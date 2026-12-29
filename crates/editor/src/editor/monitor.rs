//! Poll only while the drawer is visible. Directory walks, JSON labels and
//! incremental indexing stay off the UI thread, with one outstanding job.
use super::{Editor, browser::Description, images::Task};
use crate::files::animation::{Removal, Saved};
use crate::files::{self, Entry, transfer};
use anyhow::Result;
use astrae_assets::{files as kinds, registry::Changes};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant, SystemTime},
};

type Stamp = (u64, Option<SystemTime>, bool);
type Inventory = HashMap<PathBuf, (Stamp, Option<Description>)>;

#[derive(Default)]
pub(super) struct Monitor {
    previous: Inventory,
    last: Option<Instant>,
    revision: Option<u64>,
    pending: Option<Receiver<Result<Scan>>>,
}

struct Scan {
    files: Vec<Entry>,
    inventory: Inventory,
    changes: Option<Changes>,
    modified: bool,
}

fn description(root: &Path, path: &Path) -> Option<Description> {
    if !kinds::is_scene_path(path)
        && !kinds::is_data_document(path)
        && !super::environment::is_preset(path)
    {
        return None;
    }
    let limit = if super::environment::is_preset(path) {
        super::environment::MAX_BYTES
    } else {
        bevy_scene_format::MAX_SOURCE_BYTES
    };
    let bytes = bevy_scene_format::read_limited(&root.join(path), limit).ok()?;
    let mut meta: Description = serde_json::from_slice(&bytes).ok()?;
    meta.portraits.truncate(1);
    Some(meta)
}

impl Editor {
    pub(crate) fn remove_animation(
        &self,
        ctx: &egui::Context,
        edit: Removal,
    ) -> Task<(Saved, Result<Changes>)> {
        let root = self.root.clone();
        let scanner = self.scanner.clone();
        Task::spawn(Some(ctx), move || {
            let (saved, _lock) = edit.save(&root)?;
            let changes = (|| {
                let path = saved
                    .removal
                    .path
                    .strip_prefix(root.canonicalize()?)?
                    .to_owned();
                scanner.lock().unwrap().run(Some(&[path].into()))
            })();
            Ok((saved, changes))
        })
    }

    pub(crate) fn animation_saved(&mut self, saved: &Saved, changes: Result<Changes>) {
        if let Ok(path) = saved.removal.path.strip_prefix(&self.root) {
            self.browser.update_file(path.to_owned(), Some(saved.size));
            if let Some((stamp, _)) = self.monitor.previous.get_mut(path) {
                *stamp = (
                    saved.size,
                    saved
                        .removal
                        .path
                        .metadata()
                        .and_then(|m| m.modified())
                        .ok(),
                    false,
                );
            }
        }
        self.status = "Анимация удалена".into();
        match changes {
            Ok(changes) => self.apply_external_moves(&changes),
            Err(err) => self.status = format!("Анимация удалена, обновите каталог · {err:#}"),
        }
    }

    pub fn poll_browser(&mut self, ctx: &egui::Context) {
        if crate::mcp::inspect::live_input() {
            return;
        }
        if let Some(pending) = &self.monitor.pending {
            let scan = match pending.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    Err(anyhow::anyhow!("Не удалось прочитать папки"))
                }
            };
            self.monitor.pending = None;
            if let Ok(scan) = scan {
                let current = self.monitor.revision == Some(self.browser.revision);
                // The scanner has already committed the new registry state. Apply its
                // remaps even if an unrelated UI change invalidated the listing.
                if let Some(changes) = &scan.changes {
                    self.apply_external_moves(changes);
                }
                self.monitor.previous = scan.inventory;
                if current {
                    let labels = self
                        .monitor
                        .previous
                        .iter()
                        .filter_map(|(path, (_, meta))| Some((path.clone(), meta.clone()?)))
                        .collect();
                    if self.browser.descriptions != labels {
                        self.browser.descriptions = labels;
                        self.browser.catalog_revision =
                            self.browser.catalog_revision.wrapping_add(1);
                    }
                    if let Some(changes) = scan.changes
                        && (changes.refresh
                            || !changes.modified.is_empty()
                            || scan.files != self.browser.entries
                            || scan.modified)
                    {
                        self.browser.replace_entries(scan.files);
                        self.assets_changed = true;
                        if let Err(e) = self.sync_manifest(None, true) {
                            self.status = format!("Не удалось обновить каталог · {e:#}");
                        }
                        self.monitor.revision = Some(self.browser.revision);
                    }
                }
            } else if let Err(e) = scan {
                self.status = format!("Обновление файлов · {e:#}");
            }
        }
        if !self.browser.visible
            || !self.trash_ready()
            || self.dialog.is_some()
            || self.imports.busy()
        {
            return;
        }
        let period = Duration::from_secs(2);
        let elapsed = self.monitor.last.map_or(period, |time| time.elapsed());
        if self.monitor.revision == Some(self.browser.revision) && elapsed < period {
            ctx.request_repaint_after(period - elapsed);
            return;
        }
        self.monitor.last = Some(Instant::now());
        self.monitor.revision = Some(self.browser.revision);
        let previous = std::mem::take(&mut self.monitor.previous);
        let root = self.root.clone();
        let scanner = self.scanner.clone();
        let wake = ctx.clone();
        let (send, recv) = mpsc::channel();
        self.monitor.pending = Some(recv);
        std::thread::spawn(move || {
            let result = (|| -> Result<Scan> {
                let files = files::scan(&root)?;
                let mut inventory = HashMap::with_capacity(files.len());
                let mut changed = previous.len() != files.len();
                let mut modified = false;
                for entry in &files {
                    let path = &entry.path;
                    let time = if entry.directory {
                        None
                    } else {
                        root.join(path).symlink_metadata()?.modified().ok()
                    };
                    let stamp = (entry.bytes, time, entry.directory);
                    let meta = if let Some((_, old)) =
                        previous.get(path).filter(|(old, _)| old == &stamp)
                    {
                        old.clone()
                    } else {
                        changed = true;
                        modified |= previous.contains_key(path);
                        (!entry.directory)
                            .then(|| description(&root, path))
                            .flatten()
                    };
                    inventory.insert(path.clone(), (stamp, meta));
                }
                let changes = if changed {
                    let _lock = transfer::Lock::idle(&root)?;
                    Some(scanner.lock().unwrap().run(None)?)
                } else {
                    None
                };
                Ok(Scan {
                    files,
                    inventory,
                    changes,
                    modified,
                })
            })();
            let _ = send.send(result);
            wake.request_repaint();
        });
    }

    pub(super) fn apply_external_moves(&mut self, changes: &Changes) {
        // Update runtime placeholders and real previous paths, including
        // saved/undo snapshots, without acknowledging external document edits.
        let mut applied = std::collections::HashSet::new();
        for (from, to) in changes.moves.iter().chain(&changes.companions) {
            if from == to
                || to.starts_with(".astrae-engine/missing/")
                || !applied.insert((from, to))
            {
                continue;
            }
            let (from, to) = (Path::new(from), Path::new(to));
            for tab in &mut self.tabs {
                tab.remap_assets(from, to);
            }
            self.stories.remap_paths(from, to);
            self.browser.remap(from, to);
        }
    }
}
