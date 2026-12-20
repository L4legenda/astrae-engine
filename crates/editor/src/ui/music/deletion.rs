//! One library row can represent multiple encodings and a studio score.
use super::{Editor, Music, Request, Roots, Song};
use crate::{
    components::{button::Button, modal::Modal},
    files::{
        paths::is_link,
        transfer::Lock,
        trash::{self, TrashedFile},
    },
    mcp::inspect,
    theme::{ERROR, Icon, MUTED},
};
use anyhow::{Result, ensure};
use egui::{Context, Id, RichText};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

impl Roots {
    pub(super) fn local_root(&self, file: &Path) -> Option<&Path> {
        if file.starts_with(&self.assets) {
            self.assets.parent()
        } else if file.starts_with(&self.masters) {
            self.masters.parent()
        } else {
            None
        }
    }
}

pub(super) struct Pending {
    file: PathBuf,
    title: String,
    root: PathBuf,
    files: Vec<(PathBuf, SystemTime, u64)>,
    studio_dir: Option<PathBuf>,
}

impl Pending {
    pub(super) fn new(roots: &Roots, song: &Song) -> Result<Self> {
        let file = &song.file;
        let root = roots
            .local_root(file)
            .ok_or_else(|| anyhow::anyhow!("Общая медиатека доступна только для чтения"))?;
        let folder = file.parent().unwrap();
        let mut files = vec![];
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            let audio = path.file_stem() == file.file_stem()
                && path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| {
                        ["wav", "mp3", "ogg"]
                            .iter()
                            .any(|e| ext.eq_ignore_ascii_case(e))
                    });
            if !audio && !(song.score.is_some() && path == folder.join("score.json")) {
                continue;
            }
            let meta = path.symlink_metadata()?;
            ensure!(
                meta.is_file() && !is_link(&meta),
                "Ожидался обычный файл трека"
            );
            files.push((
                path.strip_prefix(root)?.to_owned(),
                meta.modified()?,
                meta.len(),
            ));
        }
        ensure!(
            files
                .iter()
                .any(|(p, stamp, _)| root.join(p) == *file && *stamp == song.modified),
            "Трек изменился. Обновите медиатеку"
        );
        let studio_dir = (song.score.is_some()
            && folder.parent() == Some(roots.masters.join("RustStudio").as_path()))
        .then(|| folder.to_owned());
        Ok(Self {
            file: file.clone(),
            title: song.title.clone(),
            root: root.to_owned(),
            files,
            studio_dir,
        })
    }

    pub(super) fn remove(self) -> Result<Removed> {
        let _lock = Lock::idle(&self.root)?;
        // Validate the exact files shown in the dialog, never a newly scanned row.
        for (path, stamp, len) in &self.files {
            let meta = self.root.join(path).symlink_metadata()?;
            ensure!(
                meta.is_file()
                    && !is_link(&meta)
                    && meta.modified()? == *stamp
                    && meta.len() == *len,
                "Файлы изменились. Обновите медиатеку"
            );
        }
        let mut removed = Removed {
            root: self.root,
            entries: vec![],
            folder: None,
        };
        for (path, _, _) in self.files {
            match trash::remove(&removed.root, &path) {
                Ok(entry) => removed.entries.push(entry),
                Err(error) => {
                    removed.put_back()?;
                    return Err(error.into());
                }
            }
        }
        // Free the name for a new studio render only if the directory is empty.
        if let Some(dir) = self.studio_dir
            && fs::remove_dir(&dir).is_ok()
        {
            removed.folder = Some(dir);
        }
        Ok(removed)
    }
}

pub(super) struct Removed {
    root: PathBuf,
    entries: Vec<TrashedFile>,
    folder: Option<PathBuf>,
}

impl Removed {
    pub(super) fn restore(&mut self) -> Result<()> {
        let _lock = Lock::idle(&self.root)?;
        if let Some(dir) = &self.folder {
            ensure!(
                dir.parent()
                    .unwrap()
                    .canonicalize()?
                    .starts_with(self.root.canonicalize()?),
                "Папка перемещена"
            );
            fs::create_dir(dir)?;
            self.folder = None;
        }
        for entry in &self.entries {
            ensure!(
                !self.root.join(&entry.original).try_exists()?,
                "Имя занято · {}",
                entry.original.display()
            );
        }
        self.put_back()
    }

    fn put_back(&mut self) -> Result<()> {
        while let Some(file) = self.entries.last() {
            trash::restore(&self.root, file)?;
            self.entries.pop();
        }
        Ok(())
    }
}

// The file is already in the trash. Keep just the visual row across library scans.
pub(super) struct Dissolve {
    pub song: Song,
    pub index: usize,
    pub selected: bool,
    pub start: Option<f64>,
}

#[derive(Default)]
pub(super) struct Deletion {
    pub effect: Option<Dissolve>,
    pub pending: Option<Pending>,
    pub undo: bool,
    history: Vec<Removed>,
}

impl Deletion {
    pub fn progress(&mut self, now: f64) -> Option<f32> {
        let effect = self.effect.as_mut()?;
        let t = ((now - *effect.start.get_or_insert(now)) / 1.05).max(0.);
        if t >= 1. {
            self.effect = None;
            return None;
        }
        Some(t as f32)
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }
}

impl Drop for Deletion {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            for group in &self.history {
                for entry in &group.entries {
                    if let Err(err) = trash::discard(&group.root, entry) {
                        eprintln!("Не удалось очистить корзину треков · {err}");
                    }
                }
            }
        }
    }
}

impl Music {
    pub(super) fn ask_delete(&mut self, index: usize) {
        let (Some(lib), Some(song)) = (&self.library, self.songs.get(index)) else {
            return;
        };
        match Pending::new(&lib.roots, song) {
            Ok(plan) => self.deletion.pending = Some(plan),
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    pub(in crate::ui) fn deletion_ui(&mut self, ctx: &Context, editor: &mut Editor) {
        if !self.open || self.busy() || self.form.is_some() {
            self.deletion.effect = None;
            self.deletion.pending = None;
            self.deletion.undo = false;
            return;
        }
        let outcome = if std::mem::take(&mut self.deletion.undo) {
            let Some(last) = self.deletion.history.last_mut() else {
                return;
            };
            if inspect::allow_write().is_err() {
                return;
            }
            last.restore().map(|()| {
                self.deletion.effect = None;
                self.deletion.history.pop();
                "Трек восстановлен"
            })
        } else if let Some(plan) = &self.deletion.pending {
            let width = (ctx.content_rect().width() - 60.).clamp(220., 390.);
            let modal = Modal::new(Id::unique("music.delete"), width)
                .margin(18)
                .spacing(10.)
                .show(ctx, |ui| {
                    ui.label(RichText::new("Удалить трек?").strong().size(19.));
                    ui.label(RichText::new(&plan.title).strong());
                    egui::ScrollArea::vertical().max_height(84.).show(ui, |ui| {
                        for (file, _, _) in &plan.files {
                            ui.label(RichText::new(file.display().to_string()).color(MUTED));
                        }
                    });
                    ui.label("Вернуть файлы можно через Ctrl+Z в медиатеке до закрытия проекта.");
                    ui.horizontal(|ui| {
                        let cancel = ui.add(Button::dialog("Отмена", false));
                        let delete = ui.add(
                            Button::dialog("Удалить", false)
                                .icon(Icon::Trash, true)
                                .tint(ERROR),
                        );
                        inspect::response(ui, "music.delete.cancel", "button", &cancel);
                        inspect::response(ui, "music.delete.confirm", "button", &delete);
                        (cancel.clicked(), delete.clicked())
                    })
                    .inner
                });
            if modal.inner.0 || modal.should_close() {
                self.deletion.pending = None;
                return;
            }
            if !modal.inner.1 || inspect::allow_write().is_err() {
                return;
            }
            let plan = self.deletion.pending.take().unwrap();
            let index = self.songs.iter().position(|s| s.file == plan.file);
            plan.remove().map(|group| {
                self.deletion.effect = index.map(|index| Dissolve {
                    song: self.songs[index].clone(),
                    index,
                    selected: self.selected == Some(index),
                    start: None,
                });
                self.deletion.history.push(group);
                "Трек удалён · Ctrl+Z для отмены"
            })
        } else {
            return;
        };
        match outcome {
            Ok(message) => {
                self.error = None;
                editor.refresh_after_change(message);
            }
            Err(err) => self.error = Some(format!("Медиатека · {err:#}")),
        }
        if let Some(lib) = &self.library {
            lib.request(Request::Refresh);
        }
        ctx.request_repaint();
    }
}
