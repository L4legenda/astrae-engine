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
use crate::preview::PreviewScene;
use anyhow::{Context as _, Result, ensure};
use astrae_assets::{
    Assets,
    authoring::{Document, resolve_asset},
};
use astrae_render::Gpu;
use egui::{ColorImage, Context, TextureHandle};
use glam::Mat4;

const UPLOADS_PER_FRAME: usize = 4;

fn gpu_key() -> egui::Id {
    egui::Id::unique("asset-card-gpu")
}

pub(crate) fn install_gpu(ctx: &Context, gpu: &Gpu) {
    let shared = Arc::new(Gpu {
        adapter: gpu.adapter.clone(),
        device: gpu.device.clone(),
        queue: gpu.queue.clone(),
    });
    ctx.data_mut(|data| data.insert_temp(gpu_key(), shared));
}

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
    pixels: Result<ColorImage>,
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
    Ready(TextureHandle),
    Failed(String),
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
        // A model may have been unavailable during an import or move. Retry
        // failed cards on re-entry, never on every frame or scroll event.
        if self
            .visible
            .as_ref()
            .is_none_or(|view| view.folder != folder)
        {
            self.entries
                .retain(|_, entry| !matches!(entry.image, CachedImage::Failed(_)));
        }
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
                    entry.dimensions = complete.pixels.as_ref().ok().map(ColorImage::source_size);
                    entry.image = match complete.pixels {
                        Ok(pixels) => {
                            self.uploads += 1;
                            CachedImage::Ready(ctx.load_texture(
                                complete.path.display().to_string(),
                                pixels,
                                egui::TextureOptions::LINEAR,
                            ))
                        }
                        Err(error) => CachedImage::Failed(format!("{error:#}")),
                    };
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
        self.failure(path).is_some()
    }

    pub fn failure(&self, path: &Path) -> Option<&str> {
        match &self.entries.get(path)?.image {
            CachedImage::Failed(reason) => Some(reason),
            _ => None,
        }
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
        // A change to the camera or lighting can leave static geometry untouched.
        let revision = scene.map(|tab| (tab.id, tab.draft_revision()));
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
            let gpu = ctx.data(|data| data.get_temp::<Arc<Gpu>>(gpu_key()));
            let generation = Arc::new(AtomicU64::new(self.generation));
            let current = generation.clone();
            std::thread::spawn(move || {
                // Reuse decoded models and textures between cards of the same
                // folder/revision when multiple scenes share assets.
                let mut cached_root = PathBuf::new();
                let mut cached_revision = u64::MAX;
                let mut cached_folder = PathBuf::new();
                let mut cache = PreviewCache::default();
                loop {
                    // Only the uploaded cards need to survive closing the drawer.
                    // Release the GPU scene and decoded models after an idle burst.
                    let job = match waiting.recv_timeout(Duration::from_secs(5)) {
                        Ok(job) => job,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            cache = PreviewCache::default();
                            let Ok(job) = waiting.recv() else { break };
                            job
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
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
                        cache = PreviewCache::default();
                    }
                    let pixels = cache.render(
                        &job.root,
                        &job.path,
                        job.kind,
                        job.scene.as_deref(),
                        gpu.as_deref(),
                    );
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
            CachedImage::Ready(texture) => Some(texture),
            CachedImage::Failed(_) => None,
            CachedImage::Pending(_) => {
                crate::mcp::inspect::pending_asset();
                None
            }
        }
    }
}

#[cfg(test)]
fn thumbnail(root: &Path, relative: &Path, kind: Kind) -> Result<ColorImage> {
    PreviewCache::default().render(root, relative, kind, None, None)
}

#[derive(Default)]
struct PreviewCache {
    assets: Assets,
    scene: Option<Box<PreviewScene>>,
}

impl PreviewCache {
    fn render(
        &mut self,
        root: &Path,
        relative: &Path,
        kind: Kind,
        open: Option<&Document>,
        gpu: Option<&Gpu>,
    ) -> Result<ColorImage> {
        if let Some(doc) = open {
            return self.scene(root, doc, gpu);
        }
        let path = resolve_asset(root, relative)?;
        if matches!(kind, Kind::Image) {
            return crate::editor::images::decode(&path, [356, 222]);
        }
        ensure!(path.metadata()?.len() <= 64 << 20, "Файл больше 64 МиБ");
        if matches!(kind, Kind::Model) {
            let drawables = load_model_drawables(&mut self.assets, &path, Mat4::IDENTITY, None)?;
            render(&self.assets, &drawables, false)
        } else {
            let doc = Document::open(&path, root).context("Не удалось открыть сцену")?;
            self.scene(root, &doc, gpu)
        }
    }

    fn scene(&mut self, root: &Path, doc: &Document, gpu: Option<&Gpu>) -> Result<ColorImage> {
        if let Some(gpu) = gpu
            && doc.nodes.iter().any(|node| node.camera.is_some())
            && let Ok(image) = self.scene.get_or_insert_with(Default::default).thumbnail(
                gpu,
                root,
                doc,
                [356, 222],
            )
        {
            return Ok(image);
        }
        scene_thumbnail(root, doc, &mut self.assets)
    }
}

fn scene_thumbnail(root: &Path, doc: &Document, assets: &mut Assets) -> Result<ColorImage> {
    let poses = doc.world_poses()?;
    let mut drawables = Vec::new();
    let mut first_error = None;
    for node in doc.nodes.iter().take(256) {
        let (matrix, visible) = poses[&node.id];
        if !visible || is_ceiling(&node.name) {
            continue;
        }
        let Some(relative) = &node.mesh else {
            continue;
        };
        let model = crate::preview::resolve_mesh(root, relative, node.mesh_uid.as_deref())
            .map_err(anyhow::Error::msg)
            .and_then(|path| {
                load_model_drawables(assets, &path, matrix, node.character.as_deref()).with_context(
                    || format!("Не удалось загрузить модель «{}»", relative.display()),
                )
            });
        match model {
            Ok(added) => drawables.extend(added),
            Err(error) if first_error.is_none() => first_error = Some(error),
            Err(_) => {}
        }
    }
    if drawables.is_empty()
        && let Some(error) = first_error
    {
        return Err(error);
    }
    render(assets, &drawables, true)
}

/// Scene thumbnails show the interior like a cutaway; ceilings would hide it.
fn is_ceiling(name: &str) -> bool {
    let name = name.to_lowercase();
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
                pixels: Ok(ColorImage::filled([1, 1], egui::Color32::WHITE)),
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
                .filter(|entry| matches!(entry.image, CachedImage::Ready(_)))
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
    fn scene_thumbnail_uses_the_characters_current_outfit_without_changing_the_model() {
        let (_dir, mut editor, _scene) = crate::checks::animated::fixture();
        let root = editor.root.clone();
        let doc = &mut editor.tab().document;
        doc.nodes.truncate(1);
        let mut assets = Assets::default();
        let bare = scene_thumbnail(&root, doc, &mut assets).unwrap();
        doc.nodes[0].character.as_mut().unwrap().wardrobe[0].worn = true;
        let dressed = scene_thumbnail(&root, doc, &mut assets).unwrap();
        assert!(bare.pixels() != dressed.pixels());
        doc.nodes[0].character = None;
        let original = scene_thumbnail(&root, doc, &mut assets).unwrap();
        assert!(original.pixels() == dressed.pixels());
    }

    #[test]
    fn revisiting_a_folder_retries_a_scene_when_its_model_becomes_available() {
        let (dir, mut editor, _scene) = crate::checks::animated::fixture();
        let root = editor.root.clone();
        let path = Path::new("actor.scene");
        let source = astrae_assets::authoring::native::save(&editor.tab().document, true).unwrap();
        std::fs::write(root.join(path), source.0).unwrap();
        let model = root.join("actor.glb");
        let staging = dir.path().join("staged.glb");
        std::fs::rename(&model, &staging).unwrap();
        let ctx = Context::default();
        let mut thumbnails = Thumbnails::default();
        let poll = |thumbnails: &mut Thumbnails| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                thumbnails.focus(&ctx, 0, Path::new(""), "", 0..1);
                if thumbnails
                    .image(&ctx, &root, path, Kind::Scene, None)
                    .is_some()
                {
                    return true;
                }
                if thumbnails.failed(path) {
                    return false;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert!(!poll(&mut thumbnails));
        assert_eq!(thumbnails.failure(path), Some("Файл не найден · actor.glb"));
        std::fs::rename(staging, model).unwrap();
        thumbnails.focus(&ctx, 0, Path::new("models"), "", 0..1);
        assert!(poll(&mut thumbnails));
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
