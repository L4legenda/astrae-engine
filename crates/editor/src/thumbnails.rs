use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    time::Duration,
};

#[cfg(test)]
use crate::model_preview::{HEIGHT, WIDTH};
use crate::model_preview::{load_model_drawables, render};
use astrae_assets::{
    Assets,
    authoring::{Document, resolve_asset, resolve_asset_ref},
    files as project_files,
};
use egui::{ColorImage, Context, TextureHandle};
use glam::Mat4;

const UPLOADS_PER_FRAME: usize = 4;

#[derive(Clone, Copy)]
pub enum Kind {
    Model,
    Scene,
    Image,
}

struct Job {
    root: PathBuf,
    path: PathBuf,
    kind: Kind,
    scene: Option<Box<Document>>,
    revision: u64,
    generation: u64,
}

struct Complete {
    path: PathBuf,
    pixels: Option<ColorImage>,
    generation: u64,
}

struct Worker {
    jobs: SyncSender<Job>,
    completed: Receiver<Complete>,
    generation: Arc<AtomicU64>,
}

struct Cached {
    dimensions: Option<egui::Vec2>,
    image: CachedImage,
    revision: Option<(u64, u64)>,
    last_seen: u64,
}

enum CachedImage {
    Pending(u64),
    Ready(Option<TextureHandle>),
}

struct VisibleCards {
    folder: PathBuf,
    query: String,
    entries: Range<usize>,
}

#[derive(Default)]
pub struct Thumbnails {
    checker: Option<TextureHandle>,
    worker: Option<Worker>,
    entries: HashMap<PathBuf, Cached>,
    revision: u64,
    visible: Option<VisibleCards>,
    generation: u64,
    upload_frame: u64,
    uploads: usize,
}

impl Thumbnails {
    pub fn focus(
        &mut self,
        ctx: &Context,
        revision: u64,
        folder: &Path,
        query: &str,
        entries: Range<usize>,
    ) {
        let refreshed = revision != self.revision;
        if refreshed
            || !self.visible.as_ref().is_some_and(|current| {
                current.folder == folder && current.query == query && current.entries == entries
            })
        {
            self.visible = Some(VisibleCards {
                folder: folder.to_owned(),
                query: query.to_owned(),
                entries,
            });
            self.invalidate_jobs();
        }
        self.update(ctx, revision);
    }

    pub fn suspend(&mut self) {
        if self.visible.take().is_some() {
            self.invalidate_jobs();
        }
    }

    fn invalidate_jobs(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(worker) = &self.worker {
            worker.generation.store(self.generation, Ordering::Relaxed);
        }
    }

    fn update(&mut self, ctx: &Context, revision: u64) {
        if revision != self.revision {
            self.revision = revision;
            self.entries.clear();
        }
        let frame = ctx.cumulative_frame_nr();
        if self.upload_frame != frame {
            self.upload_frame = frame;
            self.uploads = 0;
        }
        if let Some(worker) = &self.worker {
            while self.uploads < UPLOADS_PER_FRAME {
                let Ok(complete) = worker.completed.try_recv() else {
                    break;
                };
                if complete.generation == self.generation
                    && let Some(entry) = self.entries.get_mut(&complete.path)
                {
                    entry.dimensions = complete.pixels.as_ref().map(ColorImage::source_size);
                    entry.image = CachedImage::Ready(complete.pixels.map(|pixels| {
                        self.uploads += 1;
                        ctx.load_texture(
                            complete.path.display().to_string(),
                            pixels,
                            egui::TextureOptions::LINEAR,
                        )
                    }));
                }
            }
            if self.uploads == UPLOADS_PER_FRAME {
                ctx.request_repaint();
            }
        }
        if self.entries.len() > 128 {
            self.entries
                .retain(|_, item| frame.saturating_sub(item.last_seen) < 120);
        }
    }

    /// Tile one shared texture, keeping rounded corners without per-square meshes.
    pub fn checker(&mut self, ctx: &Context) -> egui::TextureId {
        self.checker
            .get_or_insert_with(|| {
                let a = egui::Color32::from_rgb(27, 27, 29);
                let b = egui::Color32::from_rgb(35, 35, 37);
                ctx.load_texture(
                    "image-transparency",
                    ColorImage::new([2, 2], vec![a, b, b, a]),
                    egui::TextureOptions::NEAREST_REPEAT,
                )
            })
            .id()
    }
    pub fn failed(&self, path: &Path) -> bool {
        self.entries
            .get(path)
            .is_some_and(|entry| matches!(entry.image, CachedImage::Ready(None)))
    }

    pub fn dimensions(&self, path: &Path) -> Option<egui::Vec2> {
        self.entries.get(path)?.dimensions
    }

    pub fn image(
        &mut self,
        ctx: &Context,
        root: &Path,
        path: &Path,
        kind: Kind,
        scene: Option<&crate::editor::Tab>,
    ) -> Option<&TextureHandle> {
        let revision = scene.map(|tab| (tab.id, tab.scene_revision));
        if self
            .entries
            .get(path)
            .is_some_and(|entry| entry.revision != revision)
        {
            self.entries.remove(path);
            self.invalidate_jobs();
        }
        let frame = ctx.cumulative_frame_nr();
        let worker = self.worker.get_or_insert_with(|| {
            let (jobs, waiting) = mpsc::sync_channel::<Job>(24);
            let (finished, completed) = mpsc::channel();
            let ctx = ctx.clone();
            let generation = Arc::new(AtomicU64::new(self.generation));
            let current = generation.clone();
            std::thread::spawn(move || {
                // Reuse decoded models and textures between cards of the same
                // folder/revision when multiple scenes share assets.
                let mut cached_root = PathBuf::new();
                let mut cached_revision = u64::MAX;
                let mut cached_folder = PathBuf::new();
                let mut cached_assets = Assets::default();
                for job in waiting {
                    if job.generation != current.load(Ordering::Relaxed) {
                        continue;
                    }
                    let folder = job.path.parent().map(Path::to_path_buf).unwrap_or_default();
                    if cached_root != job.root
                        || cached_revision != job.revision
                        || cached_folder != folder
                    {
                        cached_root.clone_from(&job.root);
                        cached_revision = job.revision;
                        cached_folder = folder;
                        cached_assets = Assets::default();
                    }
                    let pixels = if let Some(doc) = job.scene {
                        scene_thumbnail(&job.root, &doc, &mut cached_assets)
                    } else {
                        thumbnail_with_assets(&job.root, &job.path, job.kind, &mut cached_assets)
                    };
                    if job.generation != current.load(Ordering::Relaxed) {
                        continue;
                    }
                    if finished
                        .send(Complete {
                            path: job.path,
                            pixels,
                            generation: job.generation,
                        })
                        .is_err()
                    {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
            Worker {
                jobs,
                completed,
                generation,
            }
        });
        if self.entries.get(path).is_none_or(|entry| {
            matches!(entry.image, CachedImage::Pending(generation) if generation != self.generation)
        }) {
            match worker.jobs.try_send(Job {
                root: root.to_owned(),
                path: path.to_owned(),
                kind,
                scene:scene.map(|tab|Box::new(tab.document.clone())),
                revision: self.revision,
                generation: self.generation,
            }) {
                Ok(()) => {
                    self.entries.insert(path.to_owned(), Cached {
                        dimensions:None,
                        image: CachedImage::Pending(self.generation),
                        revision,
                        last_seen: frame,
                    });
                }
                Err(TrySendError::Full(_)) => ctx.request_repaint_after(Duration::from_millis(20)),
                Err(TrySendError::Disconnected(_)) => {}
            }
        }
        let entry = self.entries.get_mut(path)?;
        entry.last_seen = frame;
        match &entry.image {
            CachedImage::Ready(texture) => texture.as_ref(),
            CachedImage::Pending(_) => {
                crate::mcp::inspect::pending_asset();
                None
            }
        }
    }
}

#[cfg(test)]
fn thumbnail(root: &Path, relative: &Path, kind: Kind) -> Option<ColorImage> {
    let mut assets = Assets::default();
    thumbnail_with_assets(root, relative, kind, &mut assets)
}

fn thumbnail_with_assets(
    root: &Path,
    relative: &Path,
    kind: Kind,
    assets: &mut Assets,
) -> Option<ColorImage> {
    let path = resolve_asset(root, relative).ok()?;
    if matches!(kind, Kind::Image) {
        return crate::editor::images::decode(&path, [356, 222]).ok();
    }
    if path.metadata().ok()?.len() > 64 << 20 {
        return None;
    }
    let drawables = if matches!(kind, Kind::Model) {
        load_model_drawables(assets, &path, Mat4::IDENTITY)?
    } else {
        let doc = if project_files::is_native_scene(&path) {
            Document::open(&path, root).ok()?
        } else {
            Document::from_legacy(&path, root).ok()?
        };
        return scene_thumbnail(root, &doc, assets);
    };
    render(assets, &drawables, false)
}

fn scene_thumbnail(root: &Path, doc: &Document, assets: &mut Assets) -> Option<ColorImage> {
    let poses = doc.world_poses().ok()?;
    let mut drawables = Vec::new();
    for node in doc.nodes.iter().take(256) {
        let (matrix, visible) = poses[&node.id];
        if !visible || is_ceiling(&node.name) {
            continue;
        }
        let Some(relative) = &node.mesh else {
            continue;
        };
        let Ok(resolved) = resolve_asset_ref(root, relative, node.mesh_uid.as_deref()) else {
            continue;
        };
        if let Some(mut added) = load_model_drawables(assets, &resolved, matrix) {
            drawables.append(&mut added);
        }
    }
    render(assets, &drawables, true)
}

/// Scene thumbnails show the interior like a cutaway; ceilings would hide it.
fn is_ceiling(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("ceiling") || name.contains("потолок") || name.contains("roof")
}

#[cfg(test)]
mod tests {
    use super::*;

    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../ai-tests/editor/project_thumbnails.rs"
    ));

    #[test]
    fn switching_folders_discards_old_jobs_and_limits_uploads_per_frame() {
        let ctx = Context::default();
        let (jobs, _) = mpsc::sync_channel(1);
        let (send, completed) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let mut thumbnails = Thumbnails {
            worker: Some(Worker {
                jobs,
                completed,
                generation: generation.clone(),
            }),
            ..Default::default()
        };
        thumbnails.focus(&ctx, 0, Path::new("old"), "", 0..5);
        let stale_generation = generation.load(Ordering::Relaxed);
        thumbnails.focus(&ctx, 0, Path::new("new"), "", 0..5);
        let active_generation = generation.load(Ordering::Relaxed);
        assert_ne!(stale_generation, active_generation);
        let mut queue = |path: PathBuf, generation| {
            thumbnails.entries.insert(
                path.clone(),
                Cached {
                    dimensions: None,
                    image: CachedImage::Pending(generation),
                    revision: None,
                    last_seen: 0,
                },
            );
            send.send(Complete {
                path,
                pixels: Some(ColorImage::filled([1, 1], egui::Color32::WHITE)),
                generation,
            })
            .unwrap();
        };
        let old = Path::new("old/icon.png");
        queue(old.to_owned(), stale_generation);
        for i in 0..5 {
            queue(PathBuf::from(format!("new/{i}.png")), active_generation);
        }
        let ready = |thumbs: &Thumbnails| {
            thumbs
                .entries
                .values()
                .filter(|entry| matches!(entry.image, CachedImage::Ready(Some(_))))
                .count()
        };
        thumbnails.update(&ctx, 0);
        thumbnails.update(&ctx, 0);
        assert_eq!(ready(&thumbnails), 4);
        crate::checks::ui_frame(&ctx, egui::RawInput::default(), |_| {});
        thumbnails.update(&ctx, 0);
        assert_eq!(ready(&thumbnails), 5);
        assert!(matches!(
            thumbnails.entries[old].image,
            CachedImage::Pending(_)
        ));
    }

    #[test]
    fn renders_fbx_geometry_in_the_model_thumbnail() {
        let directory = tempfile::tempdir().unwrap();
        let path = Path::new("triangle.fbx");
        std::fs::write(
            directory.path().join(path),
            include_bytes!("../../assets/tests/fixtures/triangle.fbx"),
        )
        .unwrap();
        let image = thumbnail(directory.path(), path, Kind::Model).expect("FBX thumbnail");
        assert_eq!(image.resolution(), [WIDTH, HEIGHT]);
        assert!(image.pixels().windows(2).any(|pair| pair[0] != pair[1]));
    }
}
