//! Bevy dialogue controls. Dimensions are logical pixels, multiplied by the
//! graph zoom only when the control is embedded in a node.
use super::*;
use crate::{components::icon, effects};
use egui::{Align2, FontId, Id, Pos2, Response, Sense, StrokeKind, Vec2, vec2};

pub(super) const INK: Color32 = Color32::from_rgb(6, 5, 4);

// Bevy blends accents over the card in linear space. Computing the opaque
// stroke here also keeps it consistent on non-sRGB swapchains.
pub(super) fn accent(color: Color32, alpha: f32) -> Color32 {
    egui::lerp(egui::Rgba::from(PANEL)..=egui::Rgba::from(color), alpha).into()
}

pub(super) fn gradient(ui: &Ui, r: Rect, radius: f32, stops: [Color32; 3]) {
    if !r.is_positive() || !ui.is_rect_visible(r) {
        return;
    }
    theme::rounded_texture(ui.painter(), r, radius, texture(ui, stops).id());
}

fn texture(ui: &Ui, stops: [Color32; 3]) -> egui::TextureHandle {
    let id = Id::unique(("story-gradient", stops));
    ui.data(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let colors = stops.map(egui::Rgba::from);
            let pixels = (0..32 * 32)
                .map(|i| {
                    let t = ((i % 32) + (i / 32)) as f32 / 31.;
                    Color32::from(if t < 1. {
                        egui::lerp(colors[0]..=colors[1], t)
                    } else {
                        egui::lerp(colors[1]..=colors[2], t - 1.)
                    })
                })
                .collect();
            let tex = ui.ctx().load_texture(
                "Dialogue gradient",
                egui::ColorImage::new([32, 32], pixels),
                egui::TextureOptions::LINEAR,
            );
            ui.data_mut(|d| d.insert_temp(id, tex.clone()));
            tex
        })
}

/// The contents of these overlays can grow between frames (e.g. switching
/// from a one-row library to a variable form). Area remembers the last size,
/// so restore the available height before measuring the new scroll contents.
pub(super) fn surface<R>(
    ui: &mut Ui,
    height: f32,
    margin: f32,
    radius: f32,
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.set_max_height(height.max(48.));
    let bg = ui.painter().add(egui::Shape::Noop);
    let result = body(ui);
    let shape =
        egui::epaint::RectShape::filled(ui.min_rect().expand(margin), radius, Color32::WHITE)
            .with_texture(
                texture(ui, theme::PANEL_STOPS).id(),
                Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
            );
    ui.painter().set(bg, shape);
    result
}

pub(super) fn plate(ui: &Ui, response: &Response, radius: f32, primary: bool) -> Color32 {
    control(ui, response, radius.into(), primary)
}

pub(super) fn header_plate(ui: &Ui, r: &Response, left: bool, right: bool, z: f32) {
    let radius = (10. * z).round() as u8;
    let corners = egui::CornerRadius {
        nw: if left { radius } else { 0 },
        ne: if right { radius } else { 0 },
        ..Default::default()
    };
    control(ui, r, corners, false);
}

fn control(ui: &Ui, response: &Response, radius: egui::CornerRadius, primary: bool) -> Color32 {
    let rect = response.rect;
    if response.hovered() && response.sense.senses_click() && !response.sense.senses_drag() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let hot = response.hovered() || response.is_pointer_button_down_on();
    if primary {
        gradient(
            ui,
            rect,
            f32::from(radius.nw),
            [
                if hot {
                    Color32::from_rgb(251, 223, 168)
                } else {
                    FOCUS
                },
                theme::GOLD,
                Color32::from_rgb(179, 136, 84),
            ],
        );
    } else if hot {
        ui.painter().rect_filled(rect, radius, theme::HOVER);
    }
    effects::paint_dialogue_button_fx(ui, response, radius, primary);
    if response.enabled() && theme::keyboard_focused(ui, response) {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, FOCUS),
            StrokeKind::Inside,
        );
    }
    if primary { INK } else { TEXT }
}

pub(super) fn strong(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("NarrativeBold".into()))
}

pub(super) fn heading(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).font(strong(18.)).color(TEXT));
}

pub(super) fn divider(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, EDGE));
}

/// Selection within a group is quieter than committing a change.
pub(super) fn selection(ui: &Ui, r: &Response, selected: bool, z: f32) -> Color32 {
    if selected {
        ui.painter().rect(
            r.rect,
            6. * z,
            theme::ACTIVE,
            Stroke::new(z, accent(FOCUS, 0.28)),
            StrokeKind::Inside,
        );
    }
    plate(ui, r, 6. * z, false);
    if selected {
        FOCUS
    } else if r.hovered() {
        TEXT
    } else {
        MUTED
    }
}

pub(super) fn toggle(ui: &mut Ui, title: &str, selected: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width(ui, title, 13.), 30.), Sense::click());
    let ink = selection(ui, &r, selected, 1.);
    label(ui, rect.center(), Align2::CENTER_CENTER, title, 13., ink);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, r.enabled(), selected, title));
    r
}

pub(super) fn label(
    ui: &Ui,
    at: Pos2,
    align: Align2,
    value: impl ToString,
    size: f32,
    color: Color32,
) {
    ui.painter()
        .text(at, align, value, FontId::proportional(size), color);
}

pub(super) fn clipped(ui: &Ui, rect: Rect, value: &str, size: f32, color: Color32) {
    if !rect.is_positive() {
        return;
    }
    clipped_font(ui, rect, value, FontId::proportional(size), color);
}

pub(super) fn clipped_font(ui: &Ui, rect: Rect, value: &str, font: FontId, color: Color32) {
    if !rect.is_positive() {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap.max_width = rect.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    ui.painter_at(rect).galley(
        rect.left_center() - vec2(0., galley.size().y * 0.5),
        galley,
        color,
    );
}

pub(super) fn width(ui: &Ui, label: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(size), TEXT)
        .size()
        .x
        .ceil()
        + 20.
}

pub(super) fn caption(ui: &Ui, r: &Response, title: &str, primary: bool, z: f32) {
    let color = plate(ui, r, 6. * z, primary);
    ui.painter_at(r.rect).text(
        r.rect.center(),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(13. * z),
        color,
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), title));
}

pub(super) fn action(ui: &mut Ui, title: &str, primary: bool) -> Response {
    let (_, r) = ui.allocate_exact_size(vec2(width(ui, title, 13.), 29.), Sense::click());
    caption(ui, &r, title, primary, 1.);
    r
}

pub(super) fn glyph(ui: &Ui, r: &Response, symbol: Icon, hint: &str, primary: bool, z: f32) {
    let color = plate(ui, r, 6. * z, primary);
    icon::paint(ui, symbol, color, r.rect.center(), 16. * z);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), hint));
}

pub(super) fn command(
    ui: &mut Ui,
    symbol: Icon,
    title: &str,
    hint: &str,
    primary: bool,
) -> Response {
    if title.is_empty() {
        return icon_button(ui, symbol, hint);
    }
    let (rect, r) = ui.allocate_exact_size(vec2(width(ui, title, 13.) + 22., 32.), Sense::click());
    let ink = plate(ui, &r, 7., primary);
    icon::paint(ui, symbol, ink, rect.left_center() + vec2(18., 0.), 15.);
    label(
        ui,
        rect.left_center() + vec2(32., 0.),
        Align2::LEFT_CENTER,
        title,
        13.,
        ink,
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), title));
    r.on_hover_text(hint)
}

pub(super) fn icon_button(ui: &mut Ui, symbol: Icon, hint: &str) -> Response {
    let (_, r) = ui.allocate_exact_size(vec2(30., 29.), Sense::click());
    glyph(ui, &r, symbol, hint, false, 1.);
    r.on_hover_text(hint)
}

pub(super) fn field(
    ui: &mut Ui,
    id: Id,
    r: Rect,
    value: &mut String,
    hint: &str,
    z: f32,
    multi: bool,
) -> Response {
    let inner = r.shrink2(vec2(10., if multi { 9. } else { 4. }) * z);
    gradient(ui, r, 7. * z, theme::WELL_STOPS);
    let padding = ui.interact(r, id.with("padding"), Sense::CLICK);
    let response = edit_region(ui, id, inner, value, hint, 14. * z, multi);
    field_frame(ui, &response, padding, z);
    response
}

pub(super) fn integer(ui: &mut Ui, id: Id, rect: Rect, value: &mut String) -> Response {
    let edit = field(ui, id, rect, value, "0", 1., false);
    crate::components::number::draft(
        ui,
        rect,
        edit,
        value,
        crate::components::number::DraftNumber::Integer,
    )
}

pub(super) fn dialogue_field(
    ui: &mut Ui,
    id: Id,
    r: Rect,
    node: &astrae_dialogue::DialogueNode,
    z: f32,
) -> (Response, Option<crate::editor::narrative::text::Draft>) {
    use crate::editor::narrative::text::Draft;
    let mut draft = Draft::from_node(node);
    let hint = if node.kind == NodeKind::Line {
        "Введите реплику…"
    } else {
        "Чем закончится разговор?"
    };
    let inner = r.shrink2(vec2(10., 9.) * z);
    gradient(ui, r, 7. * z, theme::WELL_STOPS);
    let padding = ui.interact(r, id.with("padding"), Sense::CLICK);
    let response = region(ui, id, inner, true, |ui| {
        let scale = 14. * z / TextFormat::default().font_size;
        let mut layout = |ui: &Ui, buffer: &dyn egui::TextBuffer, width: f32| {
            ui.painter().layout_job(edit_layout(
                buffer.as_str(),
                &draft.format,
                &draft.spans,
                scale,
                width,
            ))
        };
        ui.add(
            egui::TextEdit::multiline(&mut draft.text)
                .id(id)
                .frame(Frame::NONE)
                .desired_width(inner.width())
                .min_size(inner.size())
                .desired_rows(1)
                .font(FontId::proportional(14. * z))
                .align(egui::Align2([text_align(&draft.format), Align::Min]))
                .hint_text(RichText::new(hint).size(14. * z).color(MUTED))
                .layouter(&mut layout),
        )
    });
    field_frame(ui, &response, padding, z);
    if !response.changed() {
        return (response, None);
    }
    let previous = Draft::from_node(node);
    if draft.text == previous.text {
        return (response, None);
    }
    draft.spans = text::remap(&previous.text, &draft.text, &draft.format, &previous.spans);
    if draft.text.contains('[')
        && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id)
        && let Some(range) = state.cursor.char_range()
    {
        let caret = draft
            .text
            .char_indices()
            .nth(range.primary.index.0)
            .map_or(draft.text.len(), |(i, _)| i);
        draft.selection = caret..caret;
        if draft.resolve_tags() {
            let at = egui::text::CCursor::new(draft.text[..draft.selection.end].chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(at)));
            state.store(ui.ctx(), id);
        }
    }
    (response, Some(draft))
}

fn edit_region(
    ui: &mut Ui,
    id: Id,
    inner: Rect,
    value: &mut String,
    hint: &str,
    font: f32,
    multi: bool,
) -> Response {
    region(ui, id, inner, multi, |ui| {
        let edit = if multi {
            egui::TextEdit::multiline(value)
        } else {
            egui::TextEdit::singleline(value)
        };
        ui.add(
            edit.id(id)
                .desired_width(inner.width())
                .min_size(inner.size())
                .hint_text(RichText::new(hint).size(font).color(MUTED))
                .align(if multi {
                    egui::Align2::LEFT_TOP
                } else {
                    egui::Align2::LEFT_CENTER
                })
                .font(FontId::proportional(font))
                .frame(Frame::NONE),
        )
    })
}

fn region(
    ui: &mut Ui,
    id: Id,
    inner: Rect,
    multi: bool,
    text: impl FnOnce(&mut Ui) -> Response,
) -> Response {
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(inner)
            .layout(if multi {
                Layout::top_down(Align::Min)
            } else {
                Layout::left_to_right(Align::Center)
            }),
    );
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    child.visuals_mut().selection.bg_fill = Color32::from_rgb(74, 56, 36);
    child.visuals_mut().override_text_color = Some(TEXT);
    child.spacing_mut().interact_size = Vec2::ZERO;
    if multi {
        egui::ScrollArea::vertical()
            .id_salt("body")
            .auto_shrink([false, false])
            .show(&mut child, text)
            .inner
    } else {
        text(&mut child)
    }
}

fn field_frame(ui: &Ui, response: &Response, padding: Response, z: f32) {
    let r = padding.rect;
    let hover = response.hovered() || padding.hovered();
    // The padding is behind the editor and scrollbar. It doesn't add a Tab stop.
    if padding.on_hover_cursor(egui::CursorIcon::Text).clicked() {
        response.request_focus();
    }
    let border = if response.has_focus() {
        FOCUS
    } else if hover {
        widgets::accent(MUTED, 0.38)
    } else {
        EDGE
    };
    ui.painter()
        .rect_stroke(r, 7. * z, Stroke::new(z, border), StrokeKind::Inside);
}

pub(super) fn name(ui: &mut Ui, id: Id, r: Rect, value: &mut String) -> Response {
    gradient(ui, r, 7., theme::WELL_STOPS);
    let padding = ui.interact(r, id.with("padding"), Sense::CLICK);
    let response = edit_region(
        ui,
        id,
        r.shrink2(vec2(10., 6.)),
        value,
        "Имя персонажа",
        24.,
        false,
    );
    field_frame(ui, &response, padding, 1.);
    response
}

pub(super) fn normalized(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}

pub(super) fn search(ui: &mut Ui, id: Id, rect: Rect, value: &mut String, hint: &str) -> Response {
    gradient(ui, rect, 7., theme::WELL_STOPS);
    icon::paint(
        ui,
        Icon::Search,
        MUTED,
        rect.left_center() + vec2(17., 0.),
        15.,
    );
    let inner = rect.shrink2(vec2(33., 4.));
    let padding = ui.interact(rect, id.with("padding"), Sense::CLICK);
    let mut response = edit_region(ui, id, inner, value, hint, 14., false);
    field_frame(ui, &response, padding, 1.);
    if !value.is_empty() {
        let clear = ui.interact(
            Rect::from_center_size(rect.right_center() - vec2(17., 0.), Vec2::splat(26.)),
            id.with("clear"),
            Sense::click(),
        );
        glyph(ui, &clear, Icon::Close, "Очистить поиск", false, 1.);
        if clear.on_hover_text("Очистить поиск").clicked() {
            value.clear();
            response.mark_changed();
            response.request_focus();
        }
    }
    response
}

pub(super) fn modal_bounds(ui: &Ui) -> Rect {
    let area = ui.max_rect();
    area.with_min_y((area.top() - super::TOOLBAR_HEIGHT).max(ui.ctx().content_rect().top()))
}

/// Prefer the space next to the clicked field. If neither side can fit the
/// essential controls, use the whole work area, including the toolbar.
pub(super) fn popup_room(
    ui: &Ui,
    anchor: Option<Rect>,
    wanted: Vec2,
    minimum: f32,
) -> (Rect, Align2) {
    let room = modal_bounds(ui).shrink(8.);
    let size = wanted.min(room.size()).max(Vec2::splat(1.));
    if let Some(r) = anchor.filter(|r| room.intersects(*r)) {
        let below = room.bottom() - r.bottom() - 6.;
        let above = r.top() - room.top() - 6.;
        let down = below >= wanted.y || below >= above;
        let height = if down { below } else { above }.min(size.y);
        if height >= minimum.min(wanted.y) {
            let x = r
                .left()
                .clamp(room.left(), (room.right() - size.x).max(room.left()));
            let y = if down {
                r.bottom() + 6.
            } else {
                r.top() - height - 6.
            };
            return (
                Rect::from_min_size(egui::pos2(x, y), vec2(size.x, height)),
                if down {
                    Align2::LEFT_TOP
                } else {
                    Align2::LEFT_BOTTOM
                },
            );
        }
    }
    (
        Rect::from_center_size(room.center(), size),
        Align2::CENTER_CENTER,
    )
}

/// Consume navigation before the search field sees Enter. Tab can still
/// move focus to any other control, including the clear and close buttons.
pub(super) fn list_keys(ui: &Ui, input: Id) -> [bool; 3] {
    if !ui.memory(|m| m.has_focus(input)) {
        return [false; 3];
    }
    ui.input_mut(|i| {
        [egui::Key::ArrowUp, egui::Key::ArrowDown, egui::Key::Enter]
            .map(|k| i.consume_key(egui::Modifiers::NONE, k))
    })
}

/// Keyboard navigation can point outside the virtualized rows.
pub(super) fn reveal_row(ui: &Ui, first: usize, cursor: usize, height: f32) {
    let offset = (cursor as f32 - first as f32) * (height + ui.spacing().item_spacing.y);
    let row = Rect::from_min_size(ui.max_rect().min + vec2(0., offset), vec2(1., height));
    ui.scroll_to_rect(row, None);
}

pub(super) fn modal<R>(
    ui: &Ui,
    key: impl egui::AsIdSalt,
    title: &str,
    body: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    modal_header(ui, key, |ui| heading(ui, title), body)
}

pub(super) fn modal_header<R>(
    ui: &Ui,
    key: impl egui::AsIdSalt,
    header: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    let room = modal_bounds(ui);
    let size = room.size();
    let id = ui.scope_id().with(key);
    let tight = size.y < 400.;
    let margin = if tight {
        12
    } else if size.x < 700. {
        16
    } else {
        24
    };
    let width = (size.x * 0.90).min(600.);
    let mut closed = false;
    let area = egui::Modal::default_area(id)
        .anchor(
            Align2::CENTER_CENTER,
            room.center() - ui.ctx().content_rect().center(),
        )
        .fade_in(false)
        .default_width(width);
    let response = egui::Modal::new(id)
        .area(area)
        .frame(
            Frame::new()
                .fill(PANEL)
                .corner_radius(18.)
                .inner_margin(margin)
                .stroke(Stroke::new(1.0_f32, accent(FOCUS, 0.45))),
        )
        .backdrop_color(Color32::from_rgba_unmultiplied(4, 5, 8, 219))
        .show(ui.ctx(), |ui| {
            ui.set_width((width - 2. * f32::from(margin) - 2.).max(140.));
            surface(
                ui,
                size.y * 0.9 - 2. * f32::from(margin) - 2.,
                f32::from(margin),
                17.,
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(8., if tight { 6. } else { 12. });
                    ui.horizontal(|ui| {
                        ui.set_height(30.);
                        header(ui);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            closed = icon_button(ui, Icon::Close, "Закрыть · Esc").clicked();
                        });
                    });
                    divider(ui);
                    egui::ScrollArea::vertical()
                        .id_salt("content")
                        .max_height(ui.available_height().max(60.))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            body(ui)
                        })
                        .inner
                },
            )
        });
    let dismiss = closed || response.should_close();
    (response.inner, dismiss)
}
