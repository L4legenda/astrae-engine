//! The embedded PhotoCraft document, commands and native persistence.
use image::{ImageDecoder, ImageFormat};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, LayerId};
use photocraft_geom::{Rect, Size};
#[cfg(test)]
use photocraft_paint::BrushSettings;
use photocraft_paint::StrokePoint;
use photocraft_raster::{Rgba8Image, Surface};
use std::{io::Cursor, path::Path};

pub use astrae_assets::images::archive::{MAX_PIXELS, MAX_SIDE};
pub const MAX_LAYERS: usize = 4096;
const HISTORY: usize = 32;

#[path = "photo_layers.rs"]
mod layers;
#[path = "photo_libraries.rs"]
mod libraries;
#[path = "photo_selection.rs"]
mod selection;

pub use libraries::LayerLibraries;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionTool {
    #[default]
    Rectangle,
    Ellipse,
    Lasso,
    Polygon,
    Wand,
    Quick,
    Object,
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhotoTool {
    Hand,
    Move,
    #[default]
    Brush,
    Pencil,
    Eraser,
    Fill,
    Gradient,
    Eyedropper,
    Select(SelectionTool),
    Transform,
}

#[derive(Clone)]
pub struct Snapshot {
    document: Document,
    active: usize,
    selected: Vec<LayerId>,
    mask_target: bool,
    filter_target: bool,
    revision: u64,
}

/// One animation frame parked outside the live document: its pixels, layer
/// selection and its own undo timeline.
pub struct FrameState {
    snapshot: Snapshot,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The revision last written to disk; 0 for a frame never saved.
    saved: u64,
}

impl FrameState {
    pub fn revision(&self) -> u64 {
        self.snapshot.revision
    }
    pub fn dirty(&self) -> bool {
        self.snapshot.revision != self.saved
    }
    pub fn mark_saved(&mut self, revision: u64) {
        self.saved = revision;
    }
    pub fn document(&self) -> &Document {
        &self.snapshot.document
    }
}

pub struct LayerMove {
    before: Snapshot,
    evicted: Option<Snapshot>,
    redo: Vec<Snapshot>,
    applied: bool,
}

pub struct PhotoDocument {
    pub document: Document,
    pub active: usize,
    pub selected: Vec<LayerId>,
    pub mask_target: bool,
    pub filter_target: bool,
    pub mask_view: Option<photocraft_engine::commands::mask_view_cmds::LayerMaskView>,
    pub view_revision: u64,
    tool_colors: ([f32; 4], [f32; 4]),
    engine: Option<std::sync::Mutex<Box<photocraft_engine::Session>>>,
    parents: Vec<layers::Parent>,
    pub revision: u64,
    pub saved_revision: u64,
    next_revision: u64,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    // None invalidates the whole preview; a rectangle limits interactive redraws.
    damage: Option<Rect>,
}

impl PhotoDocument {
    pub(crate) fn decode(source: &Path, data: &[u8]) -> Result<Document, String> {
        let mut reader = image::ImageReader::with_format(Cursor::new(data), source_format(source)?);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(256 << 20);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        let (width, height) = decoder.dimensions();
        if width.max(height) > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
            return Err(
                "Редактирование доступно для изображений до 16 Мп со стороной до 8192 пикселей."
                    .into(),
            );
        }
        if decoder.color_type().bits_per_pixel() / decoder.color_type().channel_count() as u16 > 8 {
            return Err(
                "Базовый редактор пока поддерживает изображения с 8 битами на канал.".into(),
            );
        }
        let orientation = decoder.orientation().map_err(|e| e.to_string())?;
        let mut image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
        image.apply_orientation(orientation);
        let image = image.into_rgba8();
        let size = Size::new(image.width(), image.height());
        let mut surface = Surface::new(PixelFormat::RGBA8);
        surface.write_interleaved(Rect::from_size(size), image.as_raw());
        let mut doc = Document::new(
            source.file_name().unwrap_or_default().to_string_lossy(),
            size,
            ColorMode::Rgb,
            SampleType::U8,
        );
        doc.layers.push(Layer::new(
            "Исходное изображение",
            LayerContent::Raster(surface),
        ));
        validate(&doc)?;
        Ok(doc)
    }

    pub(crate) fn from_layers(document: Document) -> Self {
        let active = document.walk().len().saturating_sub(1);
        let selected = document
            .walk()
            .into_iter()
            .nth(active)
            .map(|(_, _, l)| l.id)
            .into_iter()
            .collect();
        Self {
            document,
            active,
            selected,
            mask_target: false,
            filter_target: false,
            mask_view: None,
            view_revision: 0,
            tool_colors: ([0.0, 0.0, 0.0, 1.0], [1.0; 4]),
            engine: None,
            parents: Vec::new(),
            revision: 1,
            saved_revision: 1,
            next_revision: 2,
            undo: Vec::new(),
            redo: Vec::new(),
            damage: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.revision != self.saved_revision || self.parents.iter().any(|p| p.dirty())
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn size(&self) -> Size {
        self.document.size
    }
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            document: self.document.clone(),
            active: self.active,
            selected: self.selected.clone(),
            mask_target: self.mask_target,
            filter_target: self.filter_target,
            revision: self.revision,
        }
    }
    pub fn checkpoint(&mut self) {
        self.checkpoint_from(self.snapshot());
    }
    pub fn checkpoint_from(&mut self, snapshot: Snapshot) {
        self.undo.push(snapshot);
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    pub fn changed(&mut self) {
        self.damage = None;
        self.revision = self.next_revision;
        self.next_revision += 1;
    }
    pub fn take_damage(&mut self) -> Option<Rect> {
        self.damage.replace(Rect::EMPTY)
    }
    fn changed_region(&mut self, damage: Rect) {
        if self.document.walk().iter().any(|(_, _, l)| {
            !l.effects.items.is_empty()
                || l.mask.as_ref().is_some_and(|m| m.feather > 0.0)
                || l.vector_mask.is_some()
                || matches!(l.content, LayerContent::Adjustment(_))
        }) {
            self.changed();
            return;
        }
        let damage = damage.intersect(&Rect::from_size(self.size()));
        if damage.is_empty() {
            return;
        }
        if let Some(previous) = &mut self.damage {
            *previous = previous.union(&damage);
        }
        self.revision = self.next_revision;
        self.next_revision += 1;
    }
    fn restore(&mut self, snapshot: Snapshot) {
        self.document = snapshot.document;
        self.active = snapshot.active;
        self.selected = snapshot.selected;
        self.mask_target = snapshot.mask_target;
        self.filter_target = snapshot.filter_target;
        self.revision = snapshot.revision;
        self.damage = None;
        if self.mask_view.is_some_and(|view| {
            self.active_id() != Some(view.layer)
                || self.document.layer(view.layer).is_none_or(|layer| {
                    photocraft_engine::commands::mask_view_cmds::viewed_mask(layer, view.filter)
                        .is_none()
                })
        }) {
            self.mask_view = None;
            self.view_revision += 1;
        }
    }
    pub fn undo(&mut self) {
        if let Some(snapshot) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(snapshot);
        }
    }
    pub fn redo(&mut self) {
        if let Some(snapshot) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(snapshot);
        }
    }
    /// A copy of the live frame with an independent history.
    pub fn frame_copy(&mut self) -> FrameState {
        let mut snapshot = self.snapshot();
        snapshot.revision = self.next_revision;
        self.next_revision += 1;
        FrameState {
            snapshot,
            undo: Vec::new(),
            redo: Vec::new(),
            saved: 0,
        }
    }
    /// A frame that shares the document's identity and size but holds one empty layer.
    pub fn blank_frame(&mut self, name: &str) -> FrameState {
        let mut document = self.document.clone();
        let layer = Layer::new(
            name,
            LayerContent::Raster(Surface::new(document.pixel_format())),
        );
        let id = layer.id;
        document.layers = vec![layer];
        document.selection = None;
        let revision = self.next_revision;
        self.next_revision += 1;
        FrameState {
            snapshot: Snapshot {
                document,
                active: 0,
                selected: vec![id],
                mask_target: false,
                filter_target: false,
                revision,
            },
            undo: Vec::new(),
            redo: Vec::new(),
            saved: 0,
        }
    }
    /// A frame loaded from disk, parked with a fresh revision that counts as saved.
    pub fn parked_frame(&mut self, mut document: Document) -> FrameState {
        document.id = self.document.id;
        let walk = document.walk();
        let active = walk.len().saturating_sub(1);
        let selected = walk.get(active).map(|(_, _, l)| l.id).into_iter().collect();
        drop(walk);
        let revision = self.next_revision;
        self.next_revision += 1;
        FrameState {
            snapshot: Snapshot {
                document,
                active,
                selected,
                mask_target: false,
                filter_target: false,
                revision,
            },
            undo: Vec::new(),
            redo: Vec::new(),
            saved: revision,
        }
    }
    /// Shows `frame` in the live document and returns the frame it replaced.
    pub fn swap_frame(&mut self, frame: FrameState) -> FrameState {
        let parked = FrameState {
            snapshot: self.snapshot(),
            undo: std::mem::replace(&mut self.undo, frame.undo),
            redo: std::mem::replace(&mut self.redo, frame.redo),
            saved: std::mem::replace(&mut self.saved_revision, frame.saved),
        };
        self.restore(frame.snapshot);
        if self.mask_view.take().is_some() {
            self.view_revision += 1;
        }
        parked
    }
    pub fn add_layer(&mut self) {
        let _ = self.layer_command("layer.new.layer", serde_json::json!({}));
    }
    pub fn add_reference(
        &mut self,
        name: String,
        surface: Surface,
        model: &crate::ModelReference,
    ) -> Result<(), String> {
        if self.document.layer_count() >= MAX_LAYERS {
            return Err("достигнут предел в 4096 слоёв".into());
        }
        let index = self.document.walk().len();
        let mut reference = Layer::new(name, LayerContent::Raster(surface));
        reference.xmp = Some(model.to_xmp()?);
        reference.locks.pixels = true;
        self.checkpoint();
        // A reference must be visible even if the selected layer is in a hidden group.
        self.document.layers.push(reference);
        self.select(index, false, false);
        self.changed();
        Ok(())
    }
    pub fn author_reference(
        &mut self,
        layer: LayerId,
        model: &mut crate::ModelReference,
    ) -> Result<std::sync::Arc<str>, String> {
        model.pending_frame = Some(self.next_revision);
        let packet = model.to_xmp()?;
        self.checkpoint();
        self.document.layer_mut(layer).unwrap().xmp = Some(packet.clone());
        self.changed();
        Ok(packet)
    }

    pub fn finish_reference(
        &mut self,
        document: photocraft_doc::DocId,
        target: &crate::ReferenceTarget,
        surface: &Surface,
        model: &crate::ModelReference,
    ) -> Result<(), String> {
        let packet = model.to_xmp()?;
        let apply = |doc: &mut Document| {
            if doc.id != document {
                return false;
            }
            // A layer can be duplicated, edited elsewhere, or undone while the
            // GPU is working. Only fill copies of this exact authored version.
            let ids: Vec<_> = doc
                .walk()
                .into_iter()
                .filter(|(_, _, layer)| layer.xmp.as_ref() == Some(&target.packet))
                .map(|(_, _, layer)| layer.id)
                .collect();
            for &id in &ids {
                let layer = doc.layer_mut(id).unwrap();
                layer.content = LayerContent::Raster(surface.clone());
                layer.xmp = Some(packet.clone());
            }
            !ids.is_empty()
        };
        if apply(&mut self.document) {
            self.view_revision += 1;
            self.damage = None;
        }
        for snapshot in self.undo.iter_mut().chain(&mut self.redo).chain(
            self.parents
                .iter_mut()
                .flat_map(layers::Parent::snapshots_mut),
        ) {
            apply(&mut snapshot.document);
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn duplicate_layer(&mut self) {
        let _ = self.layer_command("layer.duplicate", serde_json::json!({}));
    }
    pub fn delete_layer(&mut self) {
        let _ = self.layer_command("layer.delete", serde_json::json!({}));
    }
    #[cfg(test)]
    pub fn reorder(&mut self, up: bool) {
        let _ = self.layer_command(
            if up {
                "layer.arrange.bringForward"
            } else {
                "layer.arrange.sendBackward"
            },
            serde_json::json!({}),
        );
    }
    pub fn visibility(&mut self, index: usize) {
        if let Some(layer) = self.layer(index) {
            let params = serde_json::json!({"layer": layer.id.0, "visible": !layer.visible});
            let _ = self.layer_command("layer.setProps", params);
        }
    }
    #[cfg(test)]
    pub fn opacity(&mut self, value: f32) {
        if value.is_finite() {
            let _ = self.layer_command(
                "layer.setProps",
                serde_json::json!({"opacity": value.clamp(0.0, 1.0)}),
            );
        }
    }
    pub fn paintable(&self) -> bool {
        let Some(id) = self.active_id() else {
            return false;
        };
        let Some(path) = self.document.path_of(id) else {
            return false;
        };
        let locks = self.document.effective_locks(id);
        self.document.shown_at(&path)
            && !locks.all
            && (self.mask_target || !locks.pixels)
            && (self.mask_target
                || self
                    .active_layer()
                    .is_some_and(|l| matches!(l.content, LayerContent::Raster(_))))
            && self.paint_surface().is_some()
    }
    #[cfg(test)]
    pub fn paint(&mut self, original: &Surface, brush: &BrushSettings, points: &[StrokePoint]) {
        let bounds = Rect::from_size(self.size());
        if let Some(surface) = self.paint_surface_mut() {
            *surface = original.clone();
            photocraft_paint::render_stroke_clipped(
                surface,
                brush,
                points,
                None,
                false,
                1.0,
                Some(bounds),
            );
            self.changed();
        }
    }
    #[cfg(test)]
    pub fn move_layer(&mut self, original: &Surface, dx: i32, dy: i32) {
        let bounds = Rect::from_size(self.size());
        if let Some(surface) = self.paint_surface_mut() {
            *surface = original.translated(dx, dy, bounds);
            self.changed();
        }
    }
    pub fn paint_live(
        &mut self,
        original: &Surface,
        renderer: &mut photocraft_paint::StrokeRenderer,
        points: &[StrokePoint],
        tail: &mut Rect,
        finish: bool,
    ) -> Result<(), String> {
        renderer.push(points);
        if finish {
            renderer.finish();
        }
        let lock_transparency = !self.mask_target
            && self
                .active_id()
                .is_some_and(|id| self.document.effective_locks(id).transparency);
        let selection = self.document.selection.clone();
        let filter = self.mask_target && self.filter_target;
        let before = filter.then(|| self.document.clone());
        let mut changed = None;
        if let Some(surface) = self.paint_surface_mut() {
            // PhotoCraft previews the unfinished interpolation tail, then replaces it on
            // the next batch. A click and the newest pointer position are visible immediately.
            let (damage, next_tail) = renderer.composite_live(
                *tail,
                original,
                surface,
                selection.as_ref(),
                lock_transparency,
            );
            *tail = next_tail;
            changed = Some(damage);
        }
        if let Some(damage) = changed.filter(|d| !d.is_empty()) {
            if filter
                && let Some(id) = self.active_id()
                && let Err(error) =
                    photocraft_engine::commands::smart_cmds::refresh_after_filter_mask_edit(
                        &mut self.document,
                        id,
                    )
            {
                if let Some(before) = before {
                    self.document = before;
                }
                return Err(error.to_string());
            }
            if filter {
                // Feathering and filters can affect pixels outside the brush's damage rectangle.
                self.changed();
            } else {
                self.changed_region(damage);
            }
        }
        Ok(())
    }
    pub fn fill(&mut self, x: i32, y: i32, color: [f32; 4]) -> Result<bool, String> {
        if !self.paintable()
            || x < 0
            || y < 0
            || x >= self.size().width as i32
            || y >= self.size().height as i32
        {
            return Ok(false);
        }
        let params = serde_json::json!({
            "x": x, "y": y, "color": color, "tolerance": 0,
            "antiAlias": false, "recolorEdges": true, "target": self.paint_target(),
        });
        self.layer_command("paint.bucket", params)
            .map(|result| result["filled"].as_bool().unwrap_or(false))
    }
    pub fn paint_target(&self) -> &'static str {
        if self.mask_target && self.filter_target {
            "filterMask"
        } else if self.mask_target {
            "mask"
        } else {
            "pixels"
        }
    }
    pub fn gradient_preview(
        &self,
        params: serde_json::Value,
    ) -> impl FnOnce() -> Result<Rgba8Image, String> + Send + 'static {
        // Copy-on-write tiles let the draft use the same engine command without
        // changing the live layer, revision or undo history.
        let mut draft = Self {
            document: self.document.clone(),
            active: self.active,
            selected: self.selected.clone(),
            mask_target: self.mask_target,
            filter_target: self.filter_target,
            mask_view: self.mask_view,
            view_revision: 0,
            tool_colors: self.tool_colors,
            engine: None,
            parents: Vec::new(),
            revision: 1,
            saved_revision: 1,
            next_revision: 2,
            undo: Vec::new(),
            redo: Vec::new(),
            damage: None,
        };
        move || {
            draft.layer_command("paint.gradient", params)?;
            Ok(draft.preview())
        }
    }
    #[cfg(test)]
    pub fn composite(&self) -> Rgba8Image {
        composite(&self.document)
    }
    pub fn composite_region(&self, rect: Rect) -> Rgba8Image {
        composite_region(&self.document, rect)
    }
}

pub fn source_format(source: &Path) -> Result<ImageFormat, String> {
    let format = ImageFormat::from_path(source)
        .map_err(|_| "Редактирование доступно для PNG, JPEG, WebP, BMP, TGA и ICO.".to_owned())?;
    if matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Tga
            | ImageFormat::Ico
    ) {
        Ok(format)
    } else {
        Err("Этот формат пока доступен в режиме просмотра. Для редактирования используйте PNG, JPEG, WebP, BMP, TGA или ICO.".into())
    }
}

pub(crate) fn validate(doc: &Document) -> Result<(), String> {
    if doc.size.is_empty()
        || doc.size.width > MAX_SIDE
        || doc.size.height > MAX_SIDE
        || doc.size.area() > MAX_PIXELS
        || doc.layer_count() > MAX_LAYERS
    {
        return Err("Проект превышает ограничения редактора: 16 Мп, 4096 слоёв.".into());
    }

    Ok(())
}

pub fn composite(doc: &Document) -> Rgba8Image {
    composite_region(doc, Rect::from_size(doc.size))
}

pub fn render_preview(
    document: &Document,
    view: Option<photocraft_engine::commands::mask_view_cmds::LayerMaskView>,
    rect: Rect,
) -> Rgba8Image {
    use photocraft_engine::commands::mask_view_cmds::{MaskViewMode, viewed_mask};
    let rect = rect.intersect(&Rect::from_size(document.size));
    let Some(view) = view else {
        return composite_region(document, rect);
    };
    let Some(mask) = document
        .layer(view.layer)
        .and_then(|l| viewed_mask(l, view.filter))
    else {
        return composite_region(document, rect);
    };
    let mut image = if view.mode == MaskViewMode::Gray {
        Rgba8Image::new(rect.width(), rect.height())
    } else {
        composite_region(document, rect)
    };
    for (index, pixel) in image.pixels.chunks_exact_mut(4).enumerate() {
        let x = rect.x0 + (index % rect.width() as usize) as i32;
        let y = rect.y0 + (index / rect.width() as usize) as i32;
        let value = mask.surface.sample_channel(x, y, 0).clamp(0.0, 1.0);
        if view.mode == MaskViewMode::Gray {
            let gray = (value * 255.0).round() as u8;
            pixel.copy_from_slice(&[gray, gray, gray, 255]);
        } else {
            let alpha = (1.0 - value) * 0.5;
            pixel[0] = (pixel[0] as f32 * (1.0 - alpha) + 255.0 * alpha).round() as u8;
            pixel[1] = (pixel[1] as f32 * (1.0 - alpha)).round() as u8;
            pixel[2] = (pixel[2] as f32 * (1.0 - alpha)).round() as u8;
        }
    }
    image
}

/// Encodes the source image file from the flattened first frame.
pub(crate) fn encode_source(format: ImageFormat, image: &Rgba8Image) -> Result<Vec<u8>, String> {
    let preview = image::RgbaImage::from_raw(image.width, image.height, image.pixels.clone())
        .ok_or("Некорректные пиксели изображения")?;
    let mut encoded = Cursor::new(Vec::new());
    let dynamic = image::DynamicImage::ImageRgba8(preview);
    if matches!(format, ImageFormat::Jpeg) {
        // JPEG has no alpha: flatten transparent pixels onto white.
        let mut rgb = dynamic.to_rgb8();
        for (rgb, rgba) in rgb.pixels_mut().zip(image.pixels.chunks_exact(4)) {
            for (channel, &value) in rgb.0.iter_mut().zip(rgba) {
                *channel = ((u32::from(value) * u32::from(rgba[3])
                    + 255 * (255 - u32::from(rgba[3]))
                    + 127)
                    / 255) as u8;
            }
        }
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, 95)
            .encode_image(&rgb)
            .map_err(|e| e.to_string())?;
    } else {
        dynamic
            .write_to(&mut encoded, format)
            .map_err(|e| e.to_string())?;
    }
    Ok(encoded.into_inner())
}

pub fn composite_region(doc: &Document, rect: Rect) -> Rgba8Image {
    let rect = rect.intersect(&Rect::from_size(doc.size));
    if rect.is_empty() {
        return Rgba8Image::new(0, 0);
    }
    photocraft_compose::render(doc, rect).to_rgba8()
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;
