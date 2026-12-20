use super::*;
use astrae_paint::{
    geom::Rect as Region,
    raster::{Rgba8Image, Surface},
};

#[derive(Default)]
pub(super) struct View {
    /// Physical display pixels per image pixel, independent of GUI scaling.
    zoom: Option<f32>,
    pub density: f32,
    /// Space reserved for the controls only while fitting the document.
    pub fit_margins: egui::epaint::MarginF32,
    pan: Vec2,
    pub backdrop: u32,
    panning: bool,
}

pub(super) fn point(picture: Rect, dims: Vec2, pos: Pos2) -> Pos2 {
    ((pos - picture.min) * dims / picture.size()).to_pos2()
}
pub(super) fn position(picture: Rect, dims: Vec2, point: Pos2) -> Pos2 {
    picture.min + point.to_vec2() * picture.size() / dims
}

impl View {
    pub fn picture(&self, canvas: Rect, dims: Vec2) -> Rect {
        let density = if self.density > 0. { self.density } else { 1. };
        let native = dims / density;
        let available = canvas - self.fit_margins;
        let fit = (available.size().max(Vec2::splat(1.)) / native.max(Vec2::splat(1.)))
            .min_elem()
            .min(1.);
        let size = native * self.zoom.unwrap_or(fit);
        let mut origin = canvas.center() - size * 0.5;
        if self.zoom.is_none() {
            origin = origin.clamp(available.min, (available.max - size).max(available.min));
        }
        origin += self.pan;
        Rect::from_min_size(
            (origin.to_vec2() * density).round().to_pos2() / density,
            size,
        )
    }
    pub fn background(&mut self) {
        self.backdrop = (self.backdrop + 1) % 3;
    }
    pub fn keys(&mut self, ui: &Ui, edit: bool) {
        ui.input(|i| {
            if i.modifiers.command || i.modifiers.ctrl {
                return;
            }
            if i.key_pressed(Key::F) || i.key_pressed(Key::Num0) {
                self.zoom = None;
                self.pan = Vec2::ZERO;
            }
            if i.key_pressed(Key::Num1) {
                self.zoom = Some(1.);
                self.pan = Vec2::ZERO;
            }
            if !edit && i.key_pressed(Key::B) {
                self.background();
            }
        });
    }
    pub fn navigate(
        &mut self,
        ui: &Ui,
        canvas: Rect,
        dims: Vec2,
        editing: bool,
        hand: bool,
        allow: bool,
    ) {
        let pos = ui.input(|i| i.pointer.interact_pos());
        let hover = pos.is_some_and(|p| canvas.contains(p));
        let pan_tool =
            !editing || hand || ui.input(|i| i.key_down(Key::Space) || i.pointer.middle_down());
        let down = ui.input(|i| i.pointer.primary_down() || i.pointer.middle_down());
        if !down || pos.is_none() {
            self.panning = false;
        }
        if !allow {
            return;
        }
        if hover && pan_tool && down && ui.input(|i| i.pointer.any_pressed()) {
            self.panning = true;
        } else if self.panning && down {
            self.pan += ui.input(|i| i.pointer.delta());
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if hover && pan_tool {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if !editing
            && hover
            && ui.input(|i| {
                i.pointer
                    .button_double_clicked(egui::PointerButton::Primary)
            })
        {
            self.zoom = if self.zoom.is_none() { Some(1.) } else { None };
            self.pan = Vec2::ZERO;
        }
        let (factor, pivot, pan) = ui.input(|i| {
            let mut step = 0.;
            if !i.modifiers.command && !i.modifiers.ctrl {
                if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                    step += 1.;
                }
                if i.key_pressed(Key::Minus) {
                    step -= 1.;
                }
            }
            if step != 0. || !hover {
                return (1.25_f32.powf(step), canvas.center(), Vec2::ZERO);
            }
            // winit reports precise touchpad scrolling in physical pixels.
            // egui-winit has already converted both axes into logical points.
            // Pinch and modifier zoom are handled separately by zoom_delta().
            let mut pan = Vec2::ZERO;
            for event in &i.events {
                if let egui::Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    source,
                    ..
                } = event
                    && !modifiers.command
                    && !modifiers.ctrl
                {
                    match unit {
                        egui::MouseWheelUnit::Point if *source == egui::MouseWheelSource::Wheel => {
                            step += delta.y / 100.;
                        }
                        egui::MouseWheelUnit::Point => pan += *delta,
                        egui::MouseWheelUnit::Line => step += delta.y,
                        egui::MouseWheelUnit::Page => step += 4. * delta.y,
                    }
                }
            }
            (
                i.zoom_delta() * 1.25_f32.powf(step.clamp(-4., 4.)),
                pos.unwrap_or(canvas.center()),
                pan,
            )
        });
        if (factor - 1.).abs() > 0.00001 && dims.x > 0. {
            let pic = self.picture(canvas, dims);
            let zoom = pic.width() * ui.pixels_per_point() / dims.x;
            let new = (zoom * factor).clamp(0.001, 32.);
            self.pan = pivot - canvas.center() + (pic.center() - pivot) * (new / zoom);
            self.zoom = Some(new);
        }
        if pan.is_finite() {
            self.pan += pan;
        }
    }
    pub fn overview(
        &mut self,
        ui: &mut Ui,
        canvas: Rect,
        panel: Rect,
        dims: Vec2,
        image: &photo::Canvas,
    ) {
        let frame =
            Rect::from_min_size(panel.min + vec2(13., 13.), vec2(panel.width() - 25., 148.));
        let size = dims * ((frame.size() - vec2(8., 8.)) / dims).min_elem();
        let area = Rect::from_center_size(frame.center(), size);
        let picture = self.picture(canvas, dims);
        image.draw(
            ui.painter(),
            frame,
            area,
            photo::Style {
                overview: true,
                backdrop: self.backdrop,
                ..Default::default()
            },
        );
        let region = canvas.intersect(picture);
        if region.is_positive() && !canvas.contains_rect(picture) {
            let remap = |pt| area.min + (pt - picture.min) * area.size() / picture.size();
            ui.painter().rect_stroke(
                Rect::from_min_max(remap(region.min), remap(region.max)),
                1.,
                Stroke::new(1.0_f32, GOLD),
                StrokeKind::Inside,
            );
        }
        let r = ui.interact(
            frame,
            ui.scope_id().with("navigator"),
            Sense::click_and_drag(),
        );
        keyboard_ring(ui, &r);
        identify(&r, "Навигатор холста", false);
        if (r.clicked() || r.dragged())
            && let Some(pos) = r.interact_pointer_pos()
        {
            self.pan = (area.center() - area.clamp(pos)) * picture.size() / area.size();
        }
    }
}

type Keyframe = (u64, u64);
#[derive(Default)]
pub(super) struct Image {
    pub gpu: Option<photo::Canvas>,
    revision: Option<Keyframe>,
    selection: Option<Surface>,
    selection_bounds: Region,
    pending: Option<(Keyframe, Task<Rgba8Image>)>,
    dimensions: [u32; 2],
}

impl Image {
    pub fn prepare(&mut self, tab: &mut ImageTab) {
        if let Some(image) = tab.preview.take() {
            let (w, h) = (image.pixels.width, image.pixels.height);
            let gpu = photo::Canvas::new(w, h);
            gpu.update([0, 0, w, h], image.pixels.pixels);
            self.gpu = Some(gpu);
            self.dimensions = [w, h];
            self.pending = None;
            self.selection = None;
            self.revision = tab.book.as_mut().map(|book| {
                let _ = book.live.take_damage();
                (book.live.revision, book.live.view_revision)
            });
            if let Some(book) = &tab.book {
                self.sync_selection(&book.live);
            }
        }
    }
    fn sync_selection(&mut self, doc: &PhotoDocument) {
        let selection = &doc.document.selection;
        if match (selection, &self.selection) {
            (Some(a), Some(b)) => a.changed_rect(b).is_some_and(|r| r.is_empty()),
            (None, None) => true,
            _ => false,
        } {
            return;
        }
        self.selection_bounds = selection
            .as_ref()
            .map_or(Region::EMPTY, Surface::content_bounds);
        self.selection = selection.clone();
        if let Some(gpu) = &self.gpu {
            gpu.selection(selection.as_ref().map(|s| {
                s.convert(astrae_paint::color::PixelFormat::GRAY8)
                    .to_interleaved(Region::from_size(doc.size()))
            }));
        }
    }
    /// Anchor actions outside the selected pixels. Fall back to the toolbar
    /// when zoom, panning or a small viewport leaves no clear strip.
    pub fn selection_bar(&self, canvas: Rect, picture: Rect, dims: Vec2) -> Option<Rect> {
        let b = self.selection_bounds;
        if self.selection.is_none() || b.is_empty() {
            return None;
        }
        let selected = Rect::from_min_max(
            position(picture, dims, pos2(b.x0 as f32, b.y0 as f32)),
            position(picture, dims, pos2(b.x1 as f32, b.y1 as f32)),
        )
        .intersect(canvas);
        let size = vec2(378., 40.);
        let safe = canvas.shrink(8.);
        if !selected.is_positive() || safe.width() < size.x {
            return None;
        }
        let x = (selected.center().x - size.x * 0.5).clamp(safe.left(), safe.right() - size.x);
        [selected.bottom() + 12., selected.top() - size.y - 12.]
            .into_iter()
            .map(|y| Rect::from_min_size(pos2(x, y), size))
            .find(|r| {
                safe.contains_rect(*r)
                    && (r.right() < canvas.right() - 32. || r.top() > canvas.top() + 38.)
            })
    }
    /// The transform worker already produced the composite. Avoid a second
    /// full-document render and supersede an older background update.
    pub fn rendered(&mut self, doc: &mut PhotoDocument, image: Rgba8Image) {
        if self.dimensions != [image.width, image.height] {
            return;
        }
        let Some(gpu) = self.gpu.as_ref() else { return };
        self.pending = None;
        self.revision = Some((doc.revision, doc.view_revision));
        let _ = doc.take_damage();
        gpu.update([0, 0, image.width, image.height], image.pixels);
    }
    #[cfg(test)]
    pub fn composing(&self) -> bool {
        self.pending.is_some()
    }

    pub fn sync(&mut self, ui: &Ui, tab: &mut ImageTab) {
        let Some(book) = tab.book.as_mut() else {
            return;
        };
        let doc = &mut book.live;
        let key = (doc.revision, doc.view_revision);
        if tab.editing && doc.document.selection.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(34));
        }
        if tab.editing {
            self.sync_selection(doc);
        } else if self.selection.take().is_some()
            && let Some(gpu) = &self.gpu
        {
            gpu.selection(None);
        }
        let size = doc.size();
        tab.dimensions = vec2(size.width as f32, size.height as f32);
        if self.dimensions != [size.width, size.height] {
            self.dimensions = [size.width, size.height];
            self.gpu = Some(photo::Canvas::new(size.width, size.height));
            self.pending = None;
            self.revision = None;
            self.selection = None;
            if tab.editing {
                self.sync_selection(doc);
            }
        }
        let Some(gpu) = self.gpu.as_ref() else { return };
        let bounds = Region::from_size(size);
        let mut patch = None;
        if let Some((revision, task)) = &self.pending {
            let Some(result) = task.poll() else { return };
            if let Ok(image) = result {
                // Strokes made during a full composite are relative to the
                // snapshot held by that worker. Upload the base and patch its
                // damage in the same frame, without recomposing the whole page.
                let damage = doc.take_damage();
                if *revision == key || (revision.1 == key.1 && damage.is_some()) {
                    gpu.update([0, 0, image.width, image.height], image.pixels);
                    self.revision = Some(*revision);
                    patch = damage;
                }
            }
            self.pending = None;
        }
        if self.revision == Some(key) {
            return;
        }
        let region = patch.unwrap_or_else(|| {
            let damage = doc.take_damage();
            if self.revision.is_none_or(|k| k.1 != key.1) {
                bounds
            } else {
                damage.unwrap_or(bounds)
            }
        });
        if region.width() as u64 * region.height() as u64 > 512 * 512 {
            let document = doc.document.clone();
            let mask = doc.mask_view;
            self.pending = Some((
                key,
                Task::spawn(Some(ui.ctx()), move || {
                    Ok(astrae_paint::render_preview(&document, mask, bounds))
                }),
            ));
            // If this job becomes stale the newer job must render the full image.
            self.revision = None;
        } else {
            if !region.is_empty() {
                let image = doc.preview_region(region);
                gpu.update(
                    [region.x0 as _, region.y0 as _, image.width, image.height],
                    image.pixels,
                );
            }
            self.revision = Some(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canvas_coordinates_fit_and_roundtrip_on_every_zoom() {
        let canvas = Rect::from_min_max(pos2(54., 96.), pos2(1002., 830.));
        for zoom in [None, Some(0.001), Some(1.), Some(32.)] {
            let view = View {
                zoom,
                pan: vec2(12., -44.),
                ..Default::default()
            };
            let dims = vec2(820., 540.);
            let image = view.picture(canvas, dims);
            let pt = pos2(71., 144.);
            assert!(point(image, dims, position(image, dims, pt)).distance(pt) < 0.1);
        }
    }
}
