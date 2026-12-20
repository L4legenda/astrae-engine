//! Image tab lifetime, file I/O and worker wakeups. A job belongs to its
//! tab: closing it or retrying an open drops the stale result receiver.
use super::{CloseRequest, Dialog, Editor, project_files, transfer};
use anyhow::{Context, Result, ensure};
use astrae_assets::{
    authoring::resolve_asset,
    images::{self, Archive, is_document},
};
use astrae_paint::{Book, Save, Version, source_format};
use egui::{ColorImage, Vec2};
use image::ImageDecoder;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

pub struct Task<T>(mpsc::Receiver<Result<T>>);
impl<T: Send + 'static> Task<T> {
    pub fn spawn(
        ctx: Option<&egui::Context>,
        job: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Self {
        let wake = ctx.cloned();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let value = job();
            if tx.send(value).is_ok()
                && let Some(ctx) = wake
            {
                ctx.request_repaint();
            }
        });
        Self(rx)
    }
    pub fn poll(&self) -> Option<Result<T>> {
        match self.0.try_recv() {
            Ok(value) => Some(value),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(anyhow::anyhow!("Фоновая операция прервана")))
            }
        }
    }
}

pub fn editable(path: &Path) -> bool {
    is_document(path) || source_format(path).is_ok()
}

pub struct Decoded {
    pub pixels: astrae_paint::raster::Rgba8Image,
    pub source_size: Vec2,
}

pub fn decode(path: &Path, limit: [u32; 2]) -> Result<ColorImage> {
    let Decoded {
        pixels,
        source_size,
    } = decode_rgba(path, limit)?;
    Ok(ColorImage::from_rgba_unmultiplied(
        [pixels.width as usize, pixels.height as usize],
        &pixels.pixels,
    )
    .with_source_size(source_size))
}

/// Decoding, orientation and downsampling happen before handing pixels to the UI.
/// Keep straight RGBA for the canvas and plane so transparent edges retain colour.
pub(crate) fn decode_rgba(path: &Path, limit: [u32; 2]) -> Result<Decoded> {
    use astrae_paint::raster::Rgba8Image;
    let preview = limit[0] > 512;
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("svg"))
    {
        let bytes = bevy_scene_format::read_limited(path, 16 << 20)?;
        let tree = resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default())?;
        let source_size = Vec2::new(tree.size().width(), tree.size().height())
            .ceil()
            .max(Vec2::ONE);
        let scale = (Vec2::new(limit[0] as f32, limit[1] as f32) / source_size)
            .min_elem()
            .min(1.);
        let size = (source_size * scale).round().max(Vec2::ONE);
        let (width, height) = (size.x as u32, size.y as u32);
        let mut bitmap =
            resvg::tiny_skia::Pixmap::new(width, height).context("Некорректный размер SVG")?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut bitmap.as_mut(),
        );
        let mut pixels = Vec::with_capacity(bitmap.data().len());
        for pixel in bitmap.pixels() {
            let c = pixel.demultiply();
            pixels.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        return Ok(Decoded {
            source_size,
            pixels: Rgba8Image {
                width,
                height,
                pixels,
            },
        });
    }
    let (pixels, original) = if is_document(path) {
        let archive = Archive::open(path)?;
        let pixels = if preview {
            image::DynamicImage::from(archive.frame(0)?)
        } else {
            image::load_from_memory_with_format(
                &archive.get("thumbnail", 4 << 20)?,
                image::ImageFormat::Png,
            )?
        };
        (pixels, [archive.info().width, archive.info().height])
    } else {
        ensure!(
            fs::metadata(path)?.len() <= 256 << 20,
            "Изображение превышает 256 МБ"
        );
        let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(if preview { 512 << 20 } else { 256 << 20 });
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut img = image::DynamicImage::from_decoder(decoder)?;
        img.apply_orientation(orientation);
        let size = [img.width(), img.height()];
        (img, size)
    };
    let pixels = if pixels.width() > limit[0] || pixels.height() > limit[1] {
        pixels.thumbnail(limit[0], limit[1])
    } else {
        pixels
    }
    .into_rgba8();
    Ok(Decoded {
        source_size: Vec2::new(original[0] as f32, original[1] as f32),
        pixels: Rgba8Image {
            width: pixels.width(),
            height: pixels.height(),
            pixels: pixels.into_raw(),
        },
    })
}

struct Loaded {
    preview: Decoded,
    book: Book,
    bytes: u64,
}

pub struct ImageCopy {
    pub tab: u64,
    pub reason: String,
    pub name: String,
    pub focus: bool,
    pub error: Option<String>,
}

struct Published {
    save: Save,
    version: Version,
    path: PathBuf,
}

pub struct ImageTab {
    pub id: u64,
    pub path: PathBuf,
    pub book: Option<Book>,
    pub editing: bool,
    pub error: Option<String>,
    pub dimensions: Vec2,
    pub bytes: u64,
    pub preview: Option<Decoded>,
    /// A gesture or worker still owns an edit. Delay snapshots until it settles.
    pub pending: bool,
    pub deferred_save: bool,
    // Only disposable gallery previews count towards this budget. An open
    // document owns its own canvas, history and unsaved edits.
    preview_bytes: usize,
    last_seen: Instant,
    opening: Option<Task<Loaded>>,
    saving: Option<Task<Published>>,
    explained_pair: bool,
    pub(crate) after: Option<CloseRequest>,
}
impl ImageTab {
    pub fn dirty(&self) -> bool {
        self.pending || self.book.as_ref().is_some_and(Book::dirty)
    }
    pub fn saving(&self) -> bool {
        self.saving.is_some() || self.deferred_save
    }
    pub fn busy(&self) -> bool {
        self.needs_preview() || self.opening.is_some() || self.saving()
    }
    pub fn needs_preview(&self) -> bool {
        !self.editing && self.book.is_none() && self.error.is_none() && self.preview_bytes == 0
    }
    fn read(&mut self, root: &Path, ctx: Option<&egui::Context>, edit: bool) {
        self.error = None;
        self.editing = edit;
        if self.book.is_some() {
            return;
        }
        self.opening = None;
        if !edit {
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
            return;
        }
        self.preview_bytes = 0;
        self.preview = None;
        let root = root.to_owned();
        let path = self.path.clone();
        self.opening = Some(Task::spawn(ctx, move || {
            let source = resolve_asset(&root, &path)?;
            let bytes = source.metadata()?.len();
            let book = Book::open(&source)?;
            let pixels = book.live.preview();
            let preview = Decoded {
                source_size: Vec2::new(pixels.width as f32, pixels.height as f32),
                pixels,
            };
            Ok(Loaded {
                preview,
                book,
                bytes,
            })
        }));
    }
}

#[derive(Default)]
pub struct Workspace {
    pub tabs: Vec<ImageTab>,
    pub active: Option<u64>,
    pub wake: Option<egui::Context>,
    pub(crate) cooking: Option<(Task<images::CookReport>, Option<u64>)>,
    previous_story: Option<u64>,
    gallery: Option<(u64, Task<(Decoded, u64)>)>,
    pub(super) importing: Option<Task<(Vec<PathBuf>, bool)>>,
}
impl Workspace {
    /// A fast run through a folder never queues all intermediate pictures.
    /// Keep at most one decode in flight and follow it with the latest request.
    fn poll_gallery(&mut self, root: &Path, ctx: &egui::Context) {
        if let Some((id, task)) = &self.gallery {
            let Some(result) = task.poll() else { return };
            let id = *id;
            self.gallery = None;
            if let Some(tab) = self
                .current_mut()
                .filter(|t| t.id == id && t.needs_preview())
            {
                match result {
                    Ok((image, bytes)) => {
                        tab.bytes = bytes;
                        tab.dimensions = image.source_size;
                        // The GPU canvas has RGBA8 and R8 attachments.
                        tab.preview_bytes = image.pixels.pixels.len() / 4 * 5;
                        tab.preview = Some(image);
                        self.trim_gallery(128 << 20);
                    }
                    Err(e) => tab.error = Some(format!("{e:#}")),
                }
            }
        }
        if let Some(tab) = self.current().filter(|t| t.needs_preview()) {
            let root = root.to_owned();
            let path = tab.path.clone();
            self.gallery = Some((
                tab.id,
                Task::spawn(Some(ctx), move || {
                    let source = resolve_asset(&root, &path)?;
                    let bytes = source.metadata()?.len();
                    Ok((decode_rgba(&source, [4096, 4096])?, bytes))
                }),
            ));
        }
    }
    pub(crate) fn trim_gallery(&mut self, budget: usize) {
        let mut total = self.tabs.iter().map(|t| t.preview_bytes).sum::<usize>();
        if total <= budget {
            return;
        }
        let mut inactive: Vec<_> = self
            .tabs
            .iter_mut()
            .filter(|t| t.preview_bytes > 0 && Some(t.id) != self.active)
            .collect();
        inactive.sort_unstable_by_key(|t| t.last_seen);
        for tab in inactive {
            total -= tab.preview_bytes;
            tab.preview_bytes = 0;
            tab.preview = None;
            if total <= budget {
                break;
            }
        }
    }
    pub(super) fn reading_or_saving(&self, path: &Path) -> bool {
        self.tabs.iter().any(|tab| {
            tab.path.starts_with(path)
                && (tab.opening.is_some()
                    || tab.saving()
                    || self.gallery.as_ref().is_some_and(|(id, _)| *id == tab.id))
        })
    }
    pub fn get(&self, id: u64) -> Option<&ImageTab> {
        self.tabs.iter().find(|t| t.id == id)
    }
    pub fn current(&self) -> Option<&ImageTab> {
        self.get(self.active?)
    }
    pub fn current_mut(&mut self) -> Option<&mut ImageTab> {
        let id = self.active?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }
}

impl Editor {
    pub fn open_image(&mut self, path: PathBuf, edit: bool) -> Result<()> {
        let source = resolve_asset(&self.root, &path)?;
        ensure!(
            source.is_file() && project_files::is_image(&source),
            "Выберите изображение проекта"
        );
        let path = images::canonical_card(&source)
            .strip_prefix(&self.root)?
            .to_owned();
        ensure!(
            !edit || editable(&path),
            "Этот формат доступен только для просмотра"
        );
        let id = if let Some(tab) = self.images.tabs.iter_mut().find(|t| t.path == path) {
            if edit && !tab.editing {
                tab.read(&self.root, self.images.wake.as_ref(), true);
            }
            tab.id
        } else {
            let id = self.next_tab;
            self.next_tab += 1;
            let mut tab = ImageTab {
                id,
                path,
                book: None,
                editing: edit,
                error: None,
                dimensions: Vec2::ZERO,
                bytes: 0,
                preview: None,
                pending: false,
                deferred_save: false,
                preview_bytes: 0,
                last_seen: Instant::now(),
                opening: None,
                saving: None,
                explained_pair: false,
                after: None,
            };
            tab.read(&self.root, self.images.wake.as_ref(), edit);
            self.images.tabs.push(tab);
            id
        };
        self.activate_image(id);
        self.browser.visible = false;
        self.status.clear();
        Ok(())
    }
    pub fn activate_image(&mut self, id: u64) {
        if self.images.active.is_none() {
            self.images.previous_story = self.stories.active;
        }
        self.stories.active = None;
        self.images.active = Some(id);
        if let Some(tab) = self.images.current_mut() {
            tab.last_seen = Instant::now();
        }
        if let Some(ctx) = &self.images.wake {
            ctx.request_repaint();
        }
    }
    pub fn image_mode(&mut self, edit: bool) {
        let wake = self.images.wake.clone();
        if let Some(tab) = self.images.current_mut() {
            tab.read(&self.root, wake.as_ref(), edit);
        }
    }
    pub fn close_image(&mut self, id: u64) {
        let Some(tab) = self.images.get(id) else {
            return;
        };
        if tab.saving() {
            self.images
                .tabs
                .iter_mut()
                .find(|t| t.id == id)
                .unwrap()
                .after = Some(CloseRequest::Tab(id));
        } else if tab.dirty() {
            self.activate_image(id);
            self.dialog = Some(Dialog::ConfirmClose {
                request: CloseRequest::Tab(id),
                focus: true,
                error: None,
            });
        } else {
            self.dismiss_image(id);
        }
    }
    pub(super) fn dismiss_image(&mut self, id: u64) {
        self.images.tabs.retain(|t| t.id != id);
        if self.images.active == Some(id) {
            self.images.active = self.images.tabs.last().map(|t| t.id);
            if self.images.active.is_none() {
                self.stories.active = self
                    .images
                    .previous_story
                    .take()
                    .filter(|&id| self.stories.get(id).is_some());
                if self.stories.active.is_none() && self.tabs.is_empty() {
                    self.stories.active = self.stories.tabs.last().map(|t| t.id);
                }
            }
        }
    }

    pub fn save_image(&mut self, id: u64, after: Option<CloseRequest>) -> Result<()> {
        self.write_image(id, after, None)
    }

    pub fn save_image_copy(&mut self, id: u64, name: &str) -> Result<()> {
        let tab = self.images.get(id).context("Изображение закрыто")?;
        ensure!(!tab.busy() && !tab.pending, "Дождитесь завершения операции");
        let folder = tab.path.parent().context("Не удалось определить папку")?;
        let path = self.new_png_path(folder, name)?;
        ensure!(
            self.images
                .tabs
                .iter()
                .all(|t| t.path != path && t.path != images::companion(&path)),
            "Файл с этим именем уже открыт"
        );
        self.write_image(id, None, Some(path))
    }

    fn write_image(
        &mut self,
        id: u64,
        after: Option<CloseRequest>,
        copy: Option<PathBuf>,
    ) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let tab = self
            .images
            .tabs
            .iter_mut()
            .find(|t| t.id == id)
            .context("Изображение закрыто")?;
        if tab.saving() {
            if after.is_some() {
                tab.after = after;
            }
            return Ok(());
        }
        if tab.pending {
            tab.after = after;
            tab.deferred_save = true;
            self.status = "Завершение редактирования…".into();
            if let Some(ctx) = &self.images.wake {
                ctx.request_repaint();
            }
            return Ok(());
        }
        let book = tab
            .book
            .as_mut()
            .context("Переключитесь в режим редактирования")?;
        if !book.dirty() && copy.is_none() {
            if let Some(request) = after {
                self.continue_close(request);
            }
            self.status = "Изображение сохранено".into();
            return Ok(());
        }
        let snapshot = book.snapshot()?;
        let is_copy = copy.is_some();
        let path = copy.unwrap_or_else(|| tab.path.clone());
        let root = self.root.clone();
        let scanner = self.scanner.clone();
        tab.after = after;
        tab.saving = Some(Task::spawn(self.images.wake.as_ref(), move || {
            let version = if is_copy {
                let output = snapshot.prepare_copy(&path)?;
                crate::files::images::publish_copy(&root, &path, output)?
            } else {
                let output = snapshot.prepare(&root.join(&path))?;
                crate::files::images::publish(&root, &path, snapshot.version, output)?
            };
            // Reconcile only this file. A failed scan can be retried independently.
            if let Ok(mut scan) = scanner.lock() {
                let _ = scan.run(Some(&std::collections::BTreeSet::from([path.clone()])));
            }
            Ok(Published {
                save: snapshot,
                version,
                path,
            })
        }));
        self.status = "Сохранение изображения…".into();
        Ok(())
    }
    pub fn poll_images(&mut self, ctx: &egui::Context) {
        self.images.wake = Some(ctx.clone());
        if let Some(result) = self.images.importing.as_ref().and_then(Task::poll) {
            self.images.importing = None;
            match result {
                Ok((paths, open)) => {
                    self.refresh_after_change(&format!("Добавлено изображений · {}", paths.len()));
                    self.browser.selected = paths.last().cloned();
                    if open && let Some(path) = paths.into_iter().next() {
                        let result = self.open_image(path, true);
                        self.report(result);
                    }
                }
                Err(e) => {
                    self.refresh_after_change(&format!("Ошибка импорта · {e:#}"));
                    self.dialog = Some(Dialog::Report(vec![format!("{e:#}")]));
                }
            }
        }
        self.images.poll_gallery(&self.root, ctx);
        let mut closes = Vec::new();
        let mut copied = false;
        let mut interrupted = false;
        for tab in &mut self.images.tabs {
            if let Some(result) = tab.opening.as_ref().and_then(Task::poll) {
                tab.opening = None;
                match result {
                    Ok(data) => {
                        tab.dimensions = data.preview.source_size;
                        tab.bytes = data.bytes;
                        tab.book = Some(data.book);
                        tab.preview = Some(data.preview);
                    }
                    Err(e) => tab.error = Some(format!("{e:#}")),
                }
            }
            if let Some(result) = tab.saving.as_ref().and_then(Task::poll) {
                tab.saving = None;
                let after = tab.after.take();
                match result {
                    Ok(Published {
                        save,
                        version,
                        path,
                    }) => {
                        let is_copy = tab.path != path;
                        copied |= is_copy;
                        tab.path = path;
                        if let Some(book) = tab.book.as_mut() {
                            book.saved(&save, version);
                        }
                        tab.bytes = self
                            .root
                            .join(&tab.path)
                            .metadata()
                            .map(|m| m.len())
                            .unwrap_or(0);
                        self.browser.update_file(tab.path.clone(), Some(tab.bytes));
                        self.changed_files.insert(tab.path.clone());
                        let layered = tab.book.as_ref().is_some_and(|b| {
                            b.count() > 1
                                || b.live.document.layers.len() > 1
                                || b.live
                                    .document
                                    .layers
                                    .iter()
                                    .any(|layer| layer.mask.is_some())
                        });
                        self.status = if is_copy
                            || layered && !tab.explained_pair && !is_document(&tab.path)
                        {
                            tab.explained_pair = true;
                            let name = tab.path.file_name().unwrap_or_default().to_string_lossy();
                            if is_copy {
                                format!("Копия сохранена · Слои и кадры в {name}.pastrae")
                            } else {
                                format!("Слои и кадры сохранены в {name}.pastrae")
                            }
                        } else {
                            "Изображение сохранено".into()
                        };
                        if let Some(req) = after {
                            if !tab.dirty() {
                                closes.push(req);
                            } else {
                                self.dialog = Some(Dialog::ConfirmClose {
                                    request: req,
                                    focus: true,
                                    error: None,
                                });
                            }
                        }
                    }
                    Err(e) => {
                        interrupted |= after.is_some();
                        self.status = format!("Ошибка сохранения · {e:#}");
                        let stem = tab.path.file_stem().unwrap_or_default().to_string_lossy();
                        self.dialog = Some(Dialog::ImageCopy(ImageCopy {
                            tab: tab.id,
                            reason: format!("{e:#}"),
                            name: format!("{stem} — копия"),
                            focus: true,
                            error: None,
                        }));
                    }
                }
            }
            if tab.opening.is_some()
                || tab.saving()
                || Some(tab.id) == self.images.active && tab.needs_preview()
            {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if interrupted {
            self.cancel_close();
        }
        if copied && let Err(e) = self.refresh_browser(None, true) {
            self.status.push_str(&format!(" · {e:#}"));
        }
        for request in closes {
            self.continue_close(request);
        }
        if let Some((result, id)) = self
            .images
            .cooking
            .as_ref()
            .and_then(|(job, id)| job.poll().map(|res| (res, *id)))
        {
            self.images.cooking = None;
            let result = result.and_then(|report| {
                self.status = format!(
                    "Собрано изображений · {}   Без изменений · {}",
                    report.built, report.reused
                );
                if let Some(id) = id {
                    self.start_player(id)?;
                }
                Ok(())
            });
            if let Err(error) = result {
                self.status = format!("{error:#}");
                self.dialog = Some(Dialog::Report(vec![self.status.clone()]));
            }
        }
    }
}

pub struct NewImage {
    pub folder: PathBuf,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub focus: bool,
    pub error: Option<String>,
}

impl Editor {
    pub fn step_image(&mut self, next: bool) {
        let Some(tab) = self.images.current() else {
            return;
        };
        let mut list = crate::browser_ui::images_in_view(&self.browser);
        if !list.contains(&tab.path) {
            list = self
                .browser
                .entries
                .iter()
                .filter(|e| {
                    !e.directory
                        && e.path.parent() == tab.path.parent()
                        && project_files::is_image(&e.path)
                })
                .map(|e| e.path.clone())
                .collect();
            list.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
        }
        let Some(index) = list.iter().position(|p| p == &tab.path) else {
            return;
        };
        if let Some(path) = index
            .checked_add_signed(if next { 1 } else { -1 })
            .and_then(|i| list.get(i))
        {
            let result = self.open_image(path.clone(), false);
            self.report(result);
        }
    }

    pub fn new_picture(&mut self, folder: PathBuf) {
        let name = (1..)
            .map(|n| {
                if n == 1 {
                    "Новое изображение".to_string()
                } else {
                    format!("Новое изображение ({n})")
                }
            })
            .find(|name| {
                !crate::files::images::occupied(
                    &self.root.join(&folder).join(format!("{name}.png")),
                )
            })
            .unwrap();
        self.dialog = Some(Dialog::Image(NewImage {
            folder,
            name,
            width: 1024,
            height: 1024,
            focus: true,
            error: None,
        }));
    }

    pub fn create_picture(&mut self, spec: &NewImage) -> Result<()> {
        ensure!(
            self.images.importing.is_none(),
            "Дождитесь окончания импорта"
        );
        let (w, h) = (spec.width, spec.height);
        ensure!(
            (1..=astrae_paint::MAX_SIDE).contains(&w)
                && (1..=astrae_paint::MAX_SIDE).contains(&h)
                && u64::from(w) * u64::from(h) <= astrae_paint::MAX_PIXELS,
            "Укажите стороны от 1 до 8192 пикселей, общая площадь до 16 Мп"
        );
        let path = self.new_png_path(&spec.folder, &spec.name)?;
        let root = self.root.clone();
        self.images.importing = Some(Task::spawn(self.images.wake.as_ref(), move || {
            let mut data = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(w, h, image::Rgba([255; 4]))
                .write_to(&mut data, image::ImageFormat::Png)?;
            let _lock = transfer::Lock::idle(&root)?;
            let destination = project_files::destination(&root, &path)?;
            ensure!(
                !crate::files::images::occupied(&destination),
                "Имя изображения уже занято"
            );
            crate::files::atomic_create(&destination, data.get_ref())?;
            Ok((vec![path], true))
        }));
        self.status = "Создание изображения…".into();
        Ok(())
    }

    fn new_png_path(&self, folder: &Path, name: &str) -> Result<PathBuf> {
        let name = name.trim();
        let name = match name.rsplit_once('.') {
            Some((base, ext)) if ext.eq_ignore_ascii_case("png") => base.trim(),
            _ => name,
        };
        ensure!(
            !name.is_empty()
                && !name.starts_with('.')
                && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']),
            "Недопустимое имя изображения"
        );
        let path = folder.join(format!("{name}.png"));
        let target = project_files::destination(&self.root, &path)?;
        ensure!(
            !crate::files::images::occupied(&target),
            "Изображение с таким именем уже существует"
        );
        Ok(path)
    }

    pub fn import_pictures(&mut self, folder: PathBuf, paths: Vec<PathBuf>) {
        if self.images.importing.is_some() {
            self.status = "Дождитесь окончания импорта".into();
            return;
        }
        let root = self.root.clone();
        self.images.importing = Some(Task::spawn(self.images.wake.as_ref(), move || {
            let mut added = Vec::new();
            let _lock = transfer::Lock::idle(&root)?;
            for source in paths
                .iter()
                .filter(|p| project_files::is_image(p) && p.is_file())
            {
                if is_document(source)
                    && images::source_of(source).is_some_and(|src| paths.contains(&src))
                {
                    continue;
                }
                let name = source
                    .file_stem()
                    .context("Нет имени изображения")?
                    .to_string_lossy();
                let ext = source.extension().context("Нет формата")?.to_string_lossy();
                let target = (1..)
                    .map(|i| {
                        folder.join(if i == 1 {
                            format!("{name}.{ext}")
                        } else {
                            format!("{name} ({i}).{ext}")
                        })
                    })
                    .find(|p| !crate::files::images::occupied(&root.join(p)))
                    .unwrap();
                let output = project_files::destination(&root, &target)?;
                if !is_document(source) && images::companion(source).is_file() {
                    crate::files::images::copy(&root, source, &target)?;
                } else {
                    decode(source, [256, 256])?;
                    crate::files::atomic_create(&output, &fs::read(source)?)?;
                }
                added.push(target);
            }
            ensure!(!added.is_empty(), "Выберите изображения для импорта");
            Ok((added, false))
        }));
    }
}
