//! A transform edits a retained source just once, even across several drags.
mod math;
mod projection;
use super::*;
use astrae_paint::{
    LayerMove,
    doc::{Document, LayerId},
    raster::Rgba8Image,
};
use glam::Vec2 as Point;
use math::{TransformMode as Mode, frame_quad, handles, hit, transformed_quad};

/// Keep the entire rotation target inside a fitted viewport.
pub(super) const ROTATION_ARM: f32 = 24.;

type Quad = [Point; 4];
type Output = (Document, Rgba8Image, bool);
#[derive(Default)]
pub struct Transform {
    mode: Mode,
    unlinked: bool,
    nearest: bool,
    state: Option<Session>,
    finishing: bool,
}
struct Drag {
    hit: usize,
    from: Point,
    quad: Quad,
}
struct Session {
    original: LayerMove,
    source: Option<astrae_paint::planes::Source>,
    preparing: Option<Task<photo::Canvas>>,
    preview: Option<photo::Canvas>,
    layer: Option<LayerId>,
    revision: u64,
    frame: [f32; 4],
    quad: Quad,
    applied: (Quad, bool),
    drag: Option<Drag>,
    pending: Option<(Quad, bool, Task<Output>)>,
}

const MODES: [(Mode, &str); 6] = [
    (Mode::Free, "Свободная"),
    (Mode::Scale, "Масштаб"),
    (Mode::Rotate, "Поворот"),
    (Mode::Skew, "Наклон"),
    (Mode::Distort, "Искажение"),
    (Mode::Perspective, "Перспектива"),
];

impl Session {
    fn current(&self, doc: &PhotoDocument) -> bool {
        self.revision == doc.revision && self.layer == doc.active_id()
    }
    fn accept(&mut self, doc: &mut PhotoDocument, nearest: bool, notice: &mut Option<String>) {
        if self.applied == (self.quad, nearest) {
            return;
        }
        match doc.preview_transform(
            &mut self.original,
            self.frame,
            self.quad.map(|p| p.to_array()),
            nearest,
        ) {
            Ok(()) => {
                self.applied = (self.quad, nearest);
            }
            Err(error) => {
                *notice = Some(error);
                self.quad = frame_quad(self.frame);
                self.applied = (self.quad, nearest);
            }
        }
        self.revision = doc.revision;
    }
    fn preview(
        &mut self,
        ctx: &egui::Context,
        doc: &mut PhotoDocument,
        nearest: bool,
        image: &mut canvas::Image,
        notice: &mut Option<String>,
    ) {
        if let Some(source) = self.source.take() {
            self.preparing = Some(Task::spawn(Some(ctx), move || {
                source
                    .prepare()
                    .map(photo::Canvas::layers)
                    .map_err(anyhow::Error::msg)
            }));
        }
        if let Some(result) = self.preparing.as_ref().and_then(Task::poll) {
            self.preparing = None;
            self.preview = result.ok();
        }
        if let Some((quad, filter, task)) = &self.pending {
            let Some(result) = task.poll() else { return };
            if *filter == nearest
                && (*quad == self.quad || self.drag.is_some() && self.preview.is_none())
            {
                match result {
                    Ok((result, pixels, changed)) => {
                        doc.accept_transform(&mut self.original, result, changed);
                        image.rendered(doc, pixels);
                        self.revision = doc.revision;
                        self.applied = (*quad, *filter);
                    }
                    Err(error) => {
                        *notice = Some(error.to_string());
                        self.quad = self.applied.0;
                    }
                }
            }
            self.pending = None;
        }
        if self.applied == (self.quad, nearest) {
            return;
        }
        let quad = self.quad.map(|p| p.to_array());
        if let Err(e) = PhotoDocument::check_transform(quad) {
            *notice = Some(e);
            self.quad = self.applied.0;
            return;
        }
        // Raster stacks project on the GPU during pointer motion. The final
        // resampling runs once, at full resolution, from the retained source.
        if self.drag.is_some() && (self.preparing.is_some() || self.preview.is_some()) {
            return;
        }
        let size = doc.size();
        if u64::from(size.width) * u64::from(size.height) > 128 * 128 {
            let job = doc.transform_job(&self.original, self.frame, quad, nearest);
            self.pending = Some((
                self.quad,
                nearest,
                Task::spawn(Some(ctx), move || job().map_err(anyhow::Error::msg)),
            ));
        } else {
            self.accept(doc, nearest, notice);
        }
    }
}

impl Transform {
    pub fn live(&self, dims: Vec2) -> Option<&photo::Canvas> {
        let s = self.state.as_ref()?;
        if s.applied == (s.quad, self.nearest) {
            return None;
        }
        let canvas = s.preview.as_ref()?;
        let [x, y, right, bottom] = s.frame;
        let inverse =
            projection::inverse(s.quad, Point::new(dims.x, dims.y))?.map(|v| v.to_array());
        canvas.place(photo::Mapping {
            inverse,
            frame: [x, y, right - x, bottom - y],
            nearest: self.nearest,
        });
        Some(canvas)
    }
    pub fn active(&self) -> bool {
        self.state.is_some()
    }
    pub fn pending(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|s| s.pending.is_some() || s.applied != (s.quad, self.nearest))
    }
    pub fn finishing(&self) -> bool {
        self.finishing && self.active()
    }
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        doc: &mut PhotoDocument,
        image: &mut canvas::Image,
        notice: &mut Option<String>,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if !state.current(doc) {
            self.state = None;
            return;
        }
        state.preview(ctx, doc, self.nearest, image, notice);
        if self.finishing && !self.pending() {
            self.state = None;
            self.finishing = false;
        }
    }
    pub fn dragging(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.drag.is_some())
    }
    pub fn start(&mut self, doc: &PhotoDocument, notice: &mut Option<String>) {
        if self.state.as_ref().is_some_and(|s| s.current(doc)) {
            return;
        }
        self.state = None;
        let Some(frame) = doc.transform_frame() else {
            *notice = Some("Выберите незаблокированный слой с содержимым для трансформации".into());
            return;
        };
        let quad = frame_quad(frame);
        self.finishing = false;
        self.state = Some(Session {
            source: astrae_paint::planes::Source::new(doc, frame),
            preparing: None,
            preview: None,
            original: doc.begin_move(),
            layer: doc.active_id(),
            revision: doc.revision,
            frame,
            quad,
            applied: (quad, self.nearest),
            drag: None,
            pending: None,
        });
    }
    pub fn cancel(&mut self, doc: &mut PhotoDocument) {
        self.finishing = false;
        if let Some(mut state) = self.state.take()
            && state.current(doc)
        {
            doc.cancel_move(&mut state.original);
        }
    }
    pub fn apply(&mut self, doc: &mut PhotoDocument, notice: &mut Option<String>) {
        if self.pending()
            && let Some(state) = &mut self.state
            && state.current(doc)
        {
            state.drag = None;
            self.finishing = true;
        } else if let Some(mut state) = self.state.take()
            && state.current(doc)
        {
            state.accept(doc, self.nearest, notice);
        }
    }
    pub fn toolbar(&mut self, ui: &mut Ui, doc: &mut PhotoDocument, notice: &mut Option<String>) {
        if self.state.as_ref().is_some_and(|s| !s.current(doc)) {
            self.state = None;
        }
        let area = ui.max_rect();
        let compact = area.width() < 685.;
        let selected = MODES.iter().find(|v| v.0 == self.mode).unwrap().1;
        let dropdown = controls::option(ui, &format!("{selected}     "), false);
        icon::paint(
            ui,
            Icon::Down,
            MUTED,
            dropdown.rect.right_center() - vec2(11., 0.),
            12.,
        );
        dropdown_menu(ui, &dropdown).show(|ui| {
            for (mode, name) in MODES {
                if ui.selectable_value(&mut self.mode, mode, name).clicked() {
                    ui.close();
                }
            }
        });
        if compact {
            let more = controls::option(ui, if area.width() < 405. { "…" } else { "Ещё" }, false)
                .on_hover_text("Отражение, поворот и параметры");
            dropdown_menu(ui, &more)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.vertical(|ui| self.options(ui, true));
                });
        } else {
            self.options(ui, false);
        }
        if self.state.is_some() {
            let cancel =
                Rect::from_center_size(area.right_center() - vec2(38., 0.), vec2(76., 30.));
            let accept =
                Rect::from_center_size(cancel.left_center() - vec2(53., 0.), vec2(96., 30.));
            let apply =
                button(ui, accept, "transform-apply", "Применить", true).on_hover_text("Enter");
            let cancel =
                button(ui, cancel, "transform-cancel", "Отмена", false).on_hover_text("Esc");
            // A keyboard shortcut may start the transform while an unrelated
            // tool still has focus. Enter should confirm the new operation.
            if crate::theme::focus_from_keyboard(ui)
                && ui.input(|i| (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(Key::T))
            {
                apply.request_focus();
            }
            if apply.clicked() {
                self.apply(doc, notice);
            } else if cancel.clicked() {
                self.cancel(doc);
            }
        } else if controls::option(ui, "Выбрать слой", false).clicked() {
            self.start(doc, notice);
        }
    }

    fn options(&mut self, ui: &mut Ui, full_names: bool) {
        use controls::option;
        if option(ui, "Пропорции", !self.unlinked)
            .on_hover_text("Сохранять пропорции")
            .clicked()
        {
            self.unlinked ^= true;
        }
        if option(ui, "Пиксели", self.nearest)
            .on_hover_text("Ближайший пиксель вместо бикубической интерполяции")
            .clicked()
        {
            self.nearest ^= true;
        }
        let Some(state) = self.state.as_mut() else {
            return;
        };
        for (axis, name, help) in [
            (0, "↔", "Отразить по горизонтали"),
            (1, "↕", "Отразить по вертикали"),
            (2, "−90°", "Повернуть влево"),
            (3, "+90°", "Повернуть вправо"),
        ] {
            if option(ui, if full_names { help } else { name }, false)
                .on_hover_text(help)
                .clicked()
            {
                let [a, b, c, d] = state.quad;
                let center = (a + b + c + d) * 0.25;
                state.quad = match axis {
                    0 => [b, a, d, c],
                    1 => [d, c, b, a],
                    _ => state
                        .quad
                        .map(|p| center + (p - center).perp() * if axis == 2 { -1. } else { 1. }),
                };
                if full_names {
                    ui.close();
                }
            }
        }
    }
    pub fn handle(
        &mut self,
        ui: &Ui,
        canvas: Rect,
        picture: Rect,
        doc: &mut PhotoDocument,
        allow: bool,
        notice: &mut Option<String>,
    ) {
        let size = doc.size();
        let dims = vec2(size.width as f32, size.height as f32);
        let scale = picture.width() / dims.x;
        let map = |pt| {
            let point = canvas::point(picture, dims, pt);
            Point::new(point.x, point.y)
        };
        let (cursor, start, press, down, mods) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.press_origin(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.modifiers,
            )
        });
        let clicked = allow && press && cursor.is_some_and(|p| canvas.contains(p));
        if self.state.is_none() && clicked {
            self.start(doc, notice);
        }
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if !state.current(doc) {
            self.state = None;
            return;
        }
        if let Some(pt) = cursor {
            let point = map(pt);
            let from = start.map(map).unwrap_or(point);
            if clicked {
                if let Some(hit) = hit(state.quad, from, scale) {
                    state.drag = Some(Drag {
                        hit,
                        from,
                        quad: state.quad,
                    });
                } else {
                    self.apply(doc, notice);
                    return;
                }
            }
            if let Some(drag) = &state.drag {
                state.quad = transformed_quad(
                    drag.quad,
                    drag.hit,
                    drag.from,
                    point,
                    self.mode,
                    !self.unlinked,
                    mods.shift,
                    mods.alt,
                    mods.ctrl || mods.command,
                );
            }
            if allow
                && canvas.contains(pt)
                && let Some(n) = hit(state.quad, point, scale)
            {
                ui.ctx().set_cursor_icon(match n {
                    0 | 4 => egui::CursorIcon::ResizeNwSe,
                    2 | 6 => egui::CursorIcon::ResizeNeSw,
                    1 | 5 => egui::CursorIcon::ResizeVertical,
                    3 | 7 => egui::CursorIcon::ResizeHorizontal,
                    8 => egui::CursorIcon::Crosshair,
                    _ => egui::CursorIcon::Move,
                });
            }
        }
        if !down {
            state.drag = None;
        }
        if allow && state.drag.is_none() {
            let amount = if mods.shift { 10. } else { 1. };
            let delta = ui.input(|i| {
                Point::new(
                    f32::from(i.key_pressed(Key::ArrowRight))
                        - f32::from(i.key_pressed(Key::ArrowLeft)),
                    f32::from(i.key_pressed(Key::ArrowDown))
                        - f32::from(i.key_pressed(Key::ArrowUp)),
                )
            });
            if delta != Point::ZERO {
                state.quad = state.quad.map(|p| p + delta * amount);
            }
        }
        if self.dragging() {
            ui.ctx().request_repaint();
        }
    }
    pub fn overlay(&self, p: &Painter, picture: Rect, dims: Vec2) {
        let Some(state) = &self.state else { return };
        let points = handles(state.quad, picture.width() / dims.x)
            .map(|v| canvas::position(picture, dims, pos2(v.x, v.y)));
        for stroke in [
            Stroke::new(2.5_f32, Color32::from_black_alpha(180)),
            Stroke::new(1.0_f32, FOCUS),
        ] {
            for i in (0..8).step_by(2) {
                p.line_segment([points[i], points[(i + 2) % 8]], stroke);
            }
            p.line_segment([points[1], points[8]], stroke);
        }
        for (i, point) in points.into_iter().enumerate() {
            let marker = if state.drag.as_ref().is_some_and(|d| d.hit == i) {
                FOCUS
            } else {
                TEXT
            };
            let stroke = Stroke::new(1.0_f32, WELL);
            if i == 8 {
                p.circle(point, 5., marker, stroke);
            } else {
                p.rect(
                    Rect::from_center_size(point, Vec2::splat(8.)),
                    1.,
                    marker,
                    stroke,
                    StrokeKind::Inside,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn perspective_preserves_opposite_edge_and_prevents_folding() {
        let quad = frame_quad([0., 0., 100., 100.]);
        let next = transformed_quad(
            quad,
            0,
            Point::ZERO,
            Point::new(60., 0.),
            Mode::Perspective,
            false,
            false,
            false,
            false,
        );
        assert!(next[1].x > next[0].x && next[0].x > 49.);
        assert_eq!(next[2..], quad[2..]);
        assert_eq!(hit(quad, Point::splat(50.), 1.), Some(9));
    }
}
