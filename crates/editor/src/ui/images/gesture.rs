//! Capture the pointer at the workspace, keep every motion sample including
//! those outside the image, and group a gesture under one undo checkpoint.
mod color_drop;
mod selection;
use super::*;
use astrae_paint::{
    LayerMove, Snapshot,
    doc::LayerId,
    geom::Rect as Region,
    paint::{StrokePoint, StrokeRenderer, grid_center},
    raster::Surface,
};
pub(super) use color_drop::ColorDrop;
use controls::Tools;
use selection::Draft;

struct Paint {
    source: Surface,
    before: Option<Snapshot>,
    renderer: StrokeRenderer,
    tail: Region,
    last: Option<(Pos2, f32)>,
    samples: Vec<StrokePoint>,
}
impl Paint {
    fn new(doc: &PhotoDocument, tools: &Tools, pen: bool) -> Option<Self> {
        let source = doc.paint_surface()?.clone();
        let mut brush = tools.brush(pen);
        if doc.mask_target && brush.erase {
            brush.erase = false;
            brush.color = [0., 0., 0., 1.];
        }
        let renderer = StrokeRenderer::new(&brush, Some(source.format()), 1.)
            .with_clip(Region::from_size(doc.size()));
        Some(Self {
            source,
            before: Some(doc.snapshot()),
            renderer,
            tail: Region::EMPTY,
            last: None,
            samples: Vec::new(),
        })
    }
    fn push(&mut self, pt: Pos2, pressure: f32) {
        if self
            .last
            .is_none_or(|(p, f)| f != pressure || p.distance_sq(pt) > 0.01)
        {
            self.samples
                .push(StrokePoint::new(pt.x as f64, pt.y as f64, pressure));
            self.last = Some((pt, pressure));
        }
    }
    fn flush(&mut self, doc: &mut PhotoDocument, finish: bool) -> Result<(), String> {
        if self.samples.is_empty() && !finish {
            return Ok(());
        }
        let revision = doc.revision;
        let result = doc.paint_live(
            &self.source,
            &mut self.renderer,
            &self.samples,
            &mut self.tail,
            finish,
        );
        self.samples.clear();
        if doc.revision != revision
            && let Some(snapshot) = self.before.take()
        {
            doc.checkpoint_from(snapshot);
        }
        result
    }
}

enum Gesture {
    Paint(Box<Paint>),
    Pick,
    Gradient {
        start: Pos2,
        end: Pos2,
        colors: [[f32; 4]; 2],
        radial: bool,
    },
    Move {
        original: Box<LayerMove>,
        from: Pos2,
        delta: Vec2,
    },
    Select(Draft),
}
type Target = (u64, Option<LayerId>, &'static str);
fn target(doc: &PhotoDocument) -> Target {
    (doc.revision, doc.active_id(), doc.paint_target())
}
fn snap(pt: Pos2, t: &Tools) -> Pos2 {
    if !t.pixel() {
        return pt;
    }
    let (x, y) = grid_center(pt.x as f64, pt.y as f64, t.size());
    pos2(x, y)
}
fn pixel(doc: &PhotoDocument, pt: Pos2) -> Option<[f32; 4]> {
    let (x, y) = (pt.x.floor() as i32, pt.y.floor() as i32);
    if x < 0 || y < 0 || x >= doc.size().width as i32 || y >= doc.size().height as i32 {
        return None;
    }
    let sample = doc.composite_region(Region::new(x, y, x + 1, y + 1));
    let [r, g, b, _] = sample.pixels.as_slice() else {
        return None;
    };
    Some([*r as f32 / 255., *g as f32 / 255., *b as f32 / 255., 1.])
}

#[derive(Default)]
pub struct Input {
    gesture: Option<Gesture>,
    target: Option<Target>,
    pressure: Option<f32>,
    touch: Option<egui::TouchId>,
    sampler: Option<(u64, Pos2, [f32; 4])>,
    pipette: Option<Pos2>,
    suppress: bool,
    pub color_drop: ColorDrop,
}

impl Input {
    pub fn dragging(&self) -> bool {
        self.gesture.is_some() || self.color_drop.active()
    }
    pub fn pending(&self) -> bool {
        matches!(
            self.gesture,
            Some(Gesture::Move { .. } | Gesture::Gradient { .. } | Gesture::Paint(_))
        )
    }
    pub fn settle(&mut self, doc: &mut PhotoDocument, t: &Tools, notice: &mut Option<String>) {
        if self.target == Some(target(doc)) && self.pending() {
            if let Err(error) = self.finish(doc, t, 1.) {
                *notice = Some(error);
            }
        } else {
            self.gesture = None;
            self.target = None;
        }
        self.color_drop = ColorDrop::default();
        self.pressure = None;
        self.touch = None;
        self.pipette = None;
    }
    fn finish(&mut self, doc: &mut PhotoDocument, t: &Tools, scale: f32) -> Result<(), String> {
        match self.gesture.take() {
            Some(Gesture::Paint(mut stroke)) => stroke.flush(doc, true)?,
            Some(Gesture::Select(draft)) => draft.finish(t, doc)?,
            Some(Gesture::Gradient {
                start,
                end,
                colors,
                radial,
            }) if start.distance(end) * scale >= 4. && doc.paintable() => {
                // The engine samples at index - 0.5; the canvas starts at the edge of texel 0.
                doc.layer_command("paint.gradient",json!({
                    "from":[start.x-1.,start.y-1.],"to":[end.x-1.,end.y-1.],"colors":colors,
                    "style":if radial{"radial"}else{"linear"},"dither":true,"target":doc.paint_target(),
                }))?;
            }
            _ => {}
        }
        self.target = None;
        Ok(())
    }
    fn cancel(&mut self, doc: &mut PhotoDocument) {
        match self.gesture.take() {
            Some(Gesture::Move { mut original, .. }) => doc.cancel_move(&mut original),
            Some(Gesture::Paint(mut stroke)) => {
                let _ = stroke.flush(doc, true);
            }
            _ => {}
        }
        self.target = None;
    }

    fn begin(
        &mut self,
        doc: &mut PhotoDocument,
        t: &Tools,
        pt: Pos2,
        mods: egui::Modifiers,
    ) -> Result<(), String> {
        let dims = doc.size();
        let inside =
            pt.x >= 0. && pt.y >= 0. && pt.x < dims.width as f32 && pt.y < dims.height as f32;
        let pick = t.tool == Tool::Eyedropper
            || mods.alt
                && matches!(
                    t.tool,
                    Tool::Brush | Tool::Pencil | Tool::Fill | Tool::Eraser | Tool::Gradient
                );
        self.gesture = if let Tool::Select(tool) = t.tool {
            if !inside && matches!(tool, Select::Wand | Select::Quick) {
                return Ok(());
            }
            Some(Gesture::Select(Draft::begin(tool, pt, mods, t.combine)))
        } else if !inside && (!t.sizeable() || pick) {
            None
        } else if pick {
            Some(Gesture::Pick)
        } else if t.tool == Tool::Move {
            if !doc.movable() {
                return Err("Слой заблокирован для перемещения".into());
            }
            Some(Gesture::Move {
                original: Box::new(doc.begin_move()),
                from: pt,
                delta: Vec2::ZERO,
            })
        } else if !doc.paintable() {
            return Err("Выберите видимый незаблокированный слой".into());
        } else {
            match t.tool {
                Tool::Fill => {
                    doc.fill(pt.x as i32, pt.y as i32, t.colors[0])?;
                    None
                }
                Tool::Gradient => Some(Gesture::Gradient {
                    start: pt,
                    end: pt,
                    colors: t.gradient(),
                    radial: t.radial,
                }),
                _ if t.sizeable() => Paint::new(doc, t, self.pressure.is_some())
                    .map(|stroke| Gesture::Paint(Box::new(stroke))),
                _ => None,
            }
        };
        self.target = Some(target(doc));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &mut self,
        ui: &Ui,
        canvas: Rect,
        picture: Rect,
        doc: &mut PhotoDocument,
        t: &mut Tools,
        transform: &mut transform::Transform,
        style: &mut photo::Style,
        notice: &mut Option<String>,
        allow: bool,
    ) {
        if self.target.is_some_and(|stamp| stamp != target(doc)) {
            self.gesture = None;
            self.target = None;
        }
        self.pipette = None;
        let dims = vec2(doc.size().width as f32, doc.size().height as f32);
        let scale = picture.width() / dims.x;
        let map = |pt| canvas::point(picture, dims, pt);
        let (cursor, mods, down, pan, esc, focused) = ui.input(|i| {
            (
                self.color_drop.cursor(i),
                i.modifiers,
                i.pointer.primary_down(),
                i.key_down(Key::Space) || i.pointer.middle_down(),
                i.key_pressed(Key::Escape),
                i.focused,
            )
        });
        let inside = cursor.filter(|pt| allow && canvas.contains(*pt));
        if self.color_drop.active() {
            self.color_drop
                .update(ui, doc, cursor, inside.map(map), notice);
            return;
        }
        if esc || !focused || pan || t.tool == Tool::Hand {
            self.cancel(doc);
            if let Some((_, size)) = t.adjusting.take()
                && esc
            {
                t.set_size(size);
            }
            return;
        }
        if t.tool == Tool::Transform {
            self.gesture = None;
            transform.handle(ui, canvas, picture, doc, allow, notice);
            return;
        }
        if t.sizeable()
            && self.gesture.is_none()
            && mods.shift
            && !mods.alt
            && !mods.command
            && !mods.ctrl
        {
            if let Some(screen) = cursor.filter(|_| t.adjusting.is_some() || inside.is_some()) {
                let original = t.size();
                let (origin, initial) = *t.adjusting.get_or_insert((screen, original));
                t.set_size(initial + (screen.x - origin.x) * 2. / scale.max(0.001));
                self.suppress |= down;
            }
        } else if let Some((origin, _)) = t.adjusting.take() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CursorPosition(origin));
            self.suppress |= down;
        }
        if let Some(pt) = inside.or_else(|| t.adjusting.map(|s| s.0)) {
            let sampling = matches!(self.gesture, Some(Gesture::Pick))
                || self.gesture.is_none()
                    && (t.tool == Tool::Eyedropper
                        || mods.alt
                            && (t.sizeable() || matches!(t.tool, Tool::Fill | Tool::Gradient)));
            if sampling {
                self.pipette = Some(pt);
                let texel = map(pt).floor();
                if self
                    .sampler
                    .is_none_or(|(rev, p, _)| p != texel || rev != doc.revision)
                {
                    self.sampler = pixel(doc, texel).map(|c| (doc.revision, texel, c));
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::None);
            } else if t.sizeable() {
                let size = t.size();
                let center = snap(map(t.adjusting.map_or(pt, |s| s.0)), t);
                style.cursor = [
                    center.x,
                    center.y,
                    size * 0.5,
                    if !t.pixel() {
                        0.
                    } else if t.square() || size <= 3. {
                        2.
                    } else {
                        1.
                    },
                ];
                style.color = if t.tool == Tool::Eraser {
                    [1., 1., 1., 0.18]
                } else {
                    let mut c = t.colors[0];
                    c[3] *= t.opacity;
                    c
                };
                ui.ctx().set_cursor_icon(egui::CursorIcon::None);
            } else {
                ui.ctx().set_cursor_icon(if t.tool == Tool::Move {
                    egui::CursorIcon::Move
                } else {
                    egui::CursorIcon::Crosshair
                });
            }
        }
        if self.suppress || t.adjusting.is_some() {
            self.suppress &= down;
            return;
        }
        if let Some(Gesture::Select(draft)) = &mut self.gesture {
            if t.tool != Tool::Select(draft.tool) {
                self.gesture = None;
            } else if draft.tool == Select::Polygon {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    *notice = self.finish(doc, t, scale).err();
                    return;
                }
                if ui.input(|i| i.key_pressed(Key::Backspace) || i.pointer.secondary_clicked())
                    && draft.pop()
                {
                    self.gesture = None;
                }
            }
        }
        let events = ui.input(|i| i.events.clone());
        for event in events {
            use egui::{Event, PointerButton};
            let (pos, press, release) = match event {
                Event::Touch {
                    id, force, phase, ..
                } => {
                    // egui-winit emits Touch before the corresponding pointer
                    // events. Keep the final pressure until the pointer is up.
                    if phase == egui::TouchPhase::Start && self.touch.is_none() {
                        self.touch = Some(id);
                        self.pressure = Some(1.);
                    }
                    if self.touch == Some(id) {
                        if matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel) {
                            self.touch = None;
                        } else if let Some(value) = force.filter(|p| p.is_finite()) {
                            self.pressure = Some(value.clamp(0., 1.));
                        }
                    }
                    continue;
                }
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    ..
                } => (pos, pressed, !pressed),
                Event::PointerMoved(pos) => (pos, false, false),
                _ => continue,
            };
            let pt = map(pos);
            if !pt.is_finite() {
                continue;
            }
            if press {
                if !allow
                    || !canvas.contains(pos)
                    || t.sizeable() && t.rail_rect(canvas).expand(3.).contains(pos)
                {
                    continue;
                }
                if let Some(Gesture::Select(draft)) = &mut self.gesture
                    && draft.tool == Select::Polygon
                {
                    if draft.vertex(
                        pt,
                        scale,
                        ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)),
                    ) {
                        *notice = self.finish(doc, t, scale).err();
                    }
                    continue;
                }
                if let Err(e) = self
                    .finish(doc, t, scale)
                    .and_then(|_| self.begin(doc, t, pt, mods))
                {
                    *notice = Some(e);
                    continue;
                }
            }
            let Some(gesture) = self.gesture.as_mut() else {
                continue;
            };
            match gesture {
                Gesture::Paint(stroke) => stroke.push(snap(pt, t), self.pressure.unwrap_or(1.)),
                Gesture::Pick => {
                    if let Some(color) = pixel(doc, pt) {
                        t.colors[0] = color;
                    }
                }
                Gesture::Move {
                    original,
                    from,
                    delta,
                } => {
                    let next = (pt - *from)
                        .round()
                        .clamp(Vec2::splat(-32768.), Vec2::splat(32768.));
                    if next != *delta {
                        *notice = doc
                            .translate_live(original, next.x as i32, next.y as i32)
                            .err();
                        *delta = next;
                    }
                }
                Gesture::Gradient { start, end, .. } => {
                    let diff = pt - *start;
                    let step = std::f32::consts::FRAC_PI_4;
                    *end = if mods.shift {
                        *start + Vec2::angled((diff.angle() / step).round() * step) * diff.length()
                    } else {
                        pt
                    };
                }
                Gesture::Select(draft) => {
                    draft.extend(pt, dims, scale, mods);
                    if draft.tool == Select::Polygon {
                        continue;
                    }
                }
            }
            if release {
                *notice = self.finish(doc, t, scale).err();
            }
        }
        if !down {
            self.pressure = None;
            self.touch = None;
        }
        if self.dragging()
            && !down
            && !matches!(&self.gesture,Some(Gesture::Select(d))if d.tool==Select::Polygon)
        {
            *notice = self.finish(doc, t, scale).err();
        }
        if let Some(Gesture::Paint(stroke)) = &mut self.gesture
            && let Err(e) = stroke.flush(doc, false)
        {
            self.gesture = None;
            *notice = Some(e);
        }
        if let Some(Gesture::Gradient {
            start,
            end,
            colors,
            radial,
        }) = &self.gesture
            && start.distance(*end) * scale >= 4.
        {
            style.gradient = Some(photo::Gradient {
                endpoints: [start.x, start.y, end.x, end.y],
                colors: *colors,
                radial: *radial,
            });
        }
        self.target = self.gesture.as_ref().map(|_| target(doc));
    }
    pub fn overlay(&mut self, ui: &Ui, p: &Painter, picture: Rect, doc: &PhotoDocument, t: &Tools) {
        let dims = vec2(doc.size().width as f32, doc.size().height as f32);
        let map = |pt| canvas::position(picture, dims, pt);
        match self.gesture.as_ref() {
            Some(Gesture::Select(draft)) => draft.overlay(p, picture, dims, t),
            Some(Gesture::Gradient {
                start,
                end,
                colors,
                radial,
            }) => {
                photo::controls::gradient(
                    p,
                    p.clip_rect(),
                    [map(*start), map(*end)],
                    colors.map(palette::color),
                    *radial,
                );
                ui.ctx().request_repaint_after(Duration::from_millis(34));
            }
            _ => {}
        }
        if let Some(hotspot) = self.pipette
            && ui.ctx().output(|o| o.cursor_icon) == egui::CursorIcon::None
        {
            // Align the lower-left tip of the glyph with the sampled texel.
            let tip = hotspot + vec2(9., -9.);
            for offset in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
                icon::paint(ui, Icon::Pipette, Color32::BLACK, tip + offset, 24.);
            }
            icon::paint(ui, Icon::Pipette, Color32::WHITE, tip, 24.);
            if let Some((_, _, rgba)) = self.sampler {
                let mut center = hotspot + Vec2::splat(28.);
                if center.x + 17. > p.clip_rect().right() {
                    center.x = hotspot.x - 28.;
                }
                if center.y + 17. > p.clip_rect().bottom() {
                    center.y = hotspot.y - 28.;
                }
                let sample = Rect::from_center_size(center, Vec2::splat(28.));
                p.rect(
                    sample,
                    5.,
                    palette::color(rgba),
                    Stroke::new(1.5_f32, Color32::WHITE),
                    StrokeKind::Inside,
                );
                p.rect_stroke(
                    sample.expand(1.),
                    6.,
                    Stroke::new(1.0_f32, Color32::BLACK),
                    StrokeKind::Inside,
                );
            }
        }
        if let Some((anchor, _)) = t.adjusting {
            let badge = Rect::from_center_size(
                anchor - vec2(0., 34. + t.size() * picture.width() / dims.x * 0.5),
                vec2(78., 24.),
            );
            p.rect_filled(badge, 5., WELL);
            label(
                p,
                badge.center(),
                Align2::CENTER_CENTER,
                &format!("{:.1} px", t.size()),
                12.,
                TEXT,
            );
        }
        self.color_drop.overlay(ui);
    }
}
