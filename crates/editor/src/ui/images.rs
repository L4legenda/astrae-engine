//! Image workspace. Per-document view state survives tab switches, while
//! tools, colours, clipboard and inspector width follow the user.
mod canvas;
mod chrome;
mod controls;
mod gesture;
mod layers;
mod layout;
mod palette;
mod pose;
mod timeline;
mod transform;

use crate::{
    components::{icon, menu},
    editor::{
        Editor,
        images::{ImageTab, Task, editable},
    },
    effects::{paint_button_fx, photo},
    theme::{ACTIVE, CHROME, EDGE, ERROR, FOCUS, GOLD, Icon, MUTED, PANEL, TEXT, WELL},
};
use astrae_paint::{Book, PhotoDocument, PhotoTool as Tool, SelectionTool as Select};
use egui::{
    Align2, Color32, FontId, Key, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use serde_json::json;
use std::{collections::HashMap, path::Path, time::Duration};

const TOOLS: f32 = 54.;
const BAR: f32 = 44.;
const INFO: f32 = 38.;
const PANEL_BG: Color32 = Color32::from_rgb(24, 24, 29);

pub struct Studio {
    pages: HashMap<u64, Page>,
    tools: controls::Tools,
    clipboard: layers::Clipboard,
    width: f32,
    collapsed: bool,
    compact_layers: bool,
    resizing: Option<f32>,
}

impl Default for Studio {
    fn default() -> Self {
        Self {
            pages: HashMap::new(),
            tools: Default::default(),
            clipboard: Default::default(),
            width: 248.,
            collapsed: false,
            compact_layers: false,
            resizing: None,
        }
    }
}

#[derive(Default)]
struct Page {
    view: canvas::View,
    image: canvas::Image,
    input: gesture::Input,
    panels: layers::Inspector,
    animation: timeline::Timeline,
    transform: transform::Transform,
    pose: pose::Pose,
    notice: Option<String>,
}

fn label(p: &Painter, at: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    p.text(at, align, text, FontId::proportional(size), color);
}

// Gold indicates the selected tool. Keep the keyboard cursor independent,
// including on top of bright colour samples and thumbnails.
fn keyboard_ring(ui: &Ui, r: &Response) {
    if crate::theme::keyboard_focused(ui, r) {
        let rect = r.rect.shrink(1.);
        for (width, color) in [(4., WELL), (2., crate::theme::BLUE)] {
            ui.painter()
                .rect_stroke(rect, 4., Stroke::new(width, color), StrokeKind::Middle);
        }
        if r.gained_focus() {
            r.scroll_to_me(None);
        }
    }
}

fn dropdown_menu<'a>(ui: &Ui, anchor: &'a Response) -> egui::Popup<'a> {
    let popup = menu::popup(anchor);
    if crate::theme::focus_from_keyboard(ui)
        && ui.input(|i| i.key_pressed(Key::Escape))
        && popup.is_open()
    {
        anchor.request_focus();
    }
    popup
}

fn lock_arrows(ui: &Ui, r: &Response) {
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            r.id,
            egui::EventFilter {
                vertical_arrows: true,
                horizontal_arrows: true,
                ..Default::default()
            },
        )
    });
}

fn identify(r: &Response, name: &str, active: bool) {
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, r.enabled(), active, name));
}

fn box_at(ui: &mut Ui, rect: Rect, id: impl egui::AsIdSalt, active: bool) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let fill = if active {
        ACTIVE
    } else if response.hovered() {
        Color32::from_rgb(42, 40, 49)
    } else {
        Color32::from_rgb(26, 27, 34)
    };
    ui.painter().rect(
        rect,
        6.,
        fill,
        if active {
            Stroke::new(1.0_f32, FOCUS)
        } else {
            Stroke::NONE
        },
        StrokeKind::Inside,
    );
    if response.hovered() || response.is_pointer_button_down_on() {
        paint_button_fx(ui, &response, 0.75, 6.);
    }
    keyboard_ring(ui, &response);
    response
}

fn glyph(ui: &mut Ui, rect: Rect, id: &str, value: Icon, hint: &str, active: bool) -> Response {
    let response = box_at(ui, rect, id, active);
    icon::paint(
        ui,
        value,
        if active {
            FOCUS
        } else if response.hovered() {
            TEXT
        } else {
            MUTED
        },
        rect.center(),
        18.,
    );
    identify(&response, hint, active);
    response.on_hover_text(hint)
}

fn button(ui: &mut Ui, rect: Rect, id: &str, text: &str, active: bool) -> Response {
    let response = box_at(ui, rect, id, active);
    identify(&response, text, active);
    label(
        &ui.painter_at(rect),
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        13.,
        if active { FOCUS } else { TEXT },
    );
    response
}

fn row(ui: &mut Ui, rect: Rect, id: impl egui::AsIdSalt, contents: impl FnOnce(&mut Ui)) {
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            ui.spacing_mut().item_spacing.x = 5.;
            ui.spacing_mut().interact_size.y = 26.;
            contents(ui);
        },
    );
}

impl Studio {
    /// Poll the whole workspace, including background tabs. A save requested
    /// between pointer release and a worker reply waits for the final pixels.
    pub fn begin_frame(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        self.pages.retain(|id, _| editor.images.get(*id).is_some());
        let mut saves = Vec::new();
        for tab in &mut editor.images.tabs {
            let Some(page) = self.pages.get_mut(&tab.id) else {
                continue;
            };
            if tab.needs_preview() {
                // Release evicted textures but keep the tab's pan, zoom and backdrop.
                page.image = Default::default();
            }
            let saving = tab.saving();
            let Some(book) = tab.book.as_mut() else {
                continue;
            };
            let active = Some(tab.id) == editor.images.active && tab.editing;
            let doc = &mut book.live;
            if !active || saving || editor.dialog.is_some() {
                if active {
                    page.animation.stop();
                } else {
                    page.animation.suspend();
                }
                page.input.settle(doc, &self.tools, &mut page.notice);
                page.pose.finish();
                page.transform.apply(doc, &mut page.notice);
                page.panels.deactivate(doc);
            }
            page.pose.poll(ctx, doc, &mut page.image, &mut page.notice);
            page.transform
                .poll(ctx, doc, &mut page.image, &mut page.notice);
            tab.pending = page.pose.pending() || page.transform.pending() || page.input.pending();
            if tab.deferred_save && !tab.pending {
                tab.deferred_save = false;
                if let Some(error) = page.notice.clone() {
                    tab.after = None;
                    editor.dialog = Some(crate::editor::Dialog::Report(vec![error]));
                } else {
                    saves.push((tab.id, tab.after.take()));
                }
            }
        }
        for (id, after) in saves {
            if let Err(e) = editor.save_image(id, after) {
                editor.dialog = Some(crate::editor::Dialog::Report(vec![format!("{e:#}")]));
            }
        }
    }

    pub fn modal(&self, editor: &Editor) -> bool {
        editor.images.active.is_some_and(|id| {
            self.tools.modal() || self.pages.get(&id).is_some_and(|page| page.panels.modal())
        })
    }
    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor, drawer: Option<Rect>) {
        let Some(id) = editor.images.active else {
            return;
        };
        let header = ui.available_rect_before_wrap();
        let header = header.with_max_y(header.top() + BAR);
        crate::theme::gradient(ui.painter(), header, crate::theme::CHROME_STOPS);
        let root = &editor.root;
        let drag = editor
            .dragged_model
            .as_deref()
            .filter(|p| astrae_assets::files::is_model(p));
        let blocked = drawer.is_some() || editor.dialog.is_some();
        let Some(tab) = editor.images.current_mut() else {
            return;
        };
        let page = self.pages.entry(id).or_default();
        let area = ui.available_rect_before_wrap();
        let editing = tab.editing && tab.book.is_some();
        let layout::Workspace {
            toolbar,
            status,
            body,
            rail,
            inspector,
            mut canvas,
        } = layout::Workspace::new(
            area,
            editing,
            self.width,
            self.collapsed,
            self.compact_layers,
        );
        page.view.density = ui.pixels_per_point();
        page.image.prepare(tab);
        if ui.input(|i| i.pointer.any_pressed()) {
            page.notice = None;
        }
        let response = ui.push_id(("image", id), |ui| {
            let interactive = !blocked
                && !tab.busy()
                && !egui::Popup::is_any_open(ui.ctx())
                && !ui.ctx().text_edit_focused()
                && !self.tools.modal()
                && !page.panels.modal();
            if interactive {
                page.view.keys(ui, editing);
            }
            let p = ui.painter().clone();

            p.hline(
                toolbar.x_range(),
                toolbar.bottom() - 0.5,
                Stroke::new(1.0_f32, EDGE),
            );
            p.rect_filled(body, 0., PANEL_BG);
            crate::theme::gradient(&p, status, crate::theme::CHROME_STOPS);
            p.hline(status.x_range(), status.top(), Stroke::new(1.0_f32, EDGE));
            // A smart object's contents have an independent canvas and history.
            // Switching frames here would implicitly close that nested document.
            let can_animate = editing && tab.book.as_ref().is_some_and(|b| !b.live.editing_smart());
            let (context, mut mode) = chrome::header(ui, toolbar, tab, page, can_animate);
            let film = (can_animate && page.animation.visible).then(|| timeline::panel(canvas));
            if let Some(strip) = film {
                canvas.max.y = strip.top() - 4.;
            }
            let fold = Rect::from_min_size(canvas.right_top() + vec2(-30., 8.), Vec2::splat(28.));
            // Keep the picture stationary while switching tools. Once the
            // artist zooms or pans, they can still use the whole viewport.
            page.view.fit_margins = if editing {
                // The rotation handle extends above a full-canvas selection.
                // Allow for its 9 pt hit radius and pixel rounding on both ends.
                egui::epaint::MarginF32 {
                    left: self.tools.rail_rect(canvas).right() - canvas.left() + 5.,
                    right: canvas.right() - fold.left() + 5.,
                    top: transform::ROTATION_ARM + 10.,
                    bottom: 10.,
                }
            } else {
                egui::epaint::MarginF32::same(20.)
            };
            let mut fold_focus = false;
            if let Some(error) = &tab.error {
                label(
                    &p,
                    canvas.center() - vec2(0., 24.),
                    Align2::CENTER_CENTER,
                    error,
                    14.,
                    ERROR,
                );
                if button(
                    ui,
                    Rect::from_center_size(canvas.center() + vec2(0., 21.), vec2(168., 32.)),
                    "retry",
                    "Повторить загрузку",
                    false,
                )
                .clicked()
                {
                    mode = Some(tab.editing);
                }
            } else if tab.book.is_none() && tab.editing || page.image.gpu.is_none() {
                label(
                    &p,
                    canvas.center(),
                    Align2::CENTER_CENTER,
                    "Загрузка изображения…",
                    14.,
                    MUTED,
                );
            } else {
                let mut hover = photo::Style::default();
                let mut draw_overlay = false;
                let mut selection_bar = None;
                if tab.editing
                    && let Some(book) = tab.book.as_mut()
                {
                    let mut allow = interactive;
                    let pointer = ui.input(|i| page.input.color_drop.cursor(i));
                    if can_animate && page.animation.visible {
                        if blocked
                            || page.panels.modal()
                            || self.tools.modal()
                            || page.input.dragging()
                            || page.pose.pending()
                            || page.transform.pending()
                            || tab.deferred_save
                        {
                            page.animation.stop();
                        } else {
                            page.animation.tick(ui, book, &mut page.notice);
                        }
                    }
                    let toggle = ui.interact(fold, ui.scope_id().with("collapse"), Sense::click());
                    if pointer.is_some_and(|pt| fold.contains(pt)) {
                        allow = false;
                    }
                    if toggle.clicked() && interactive {
                        if layout::compact(body) {
                            self.compact_layers ^= true;
                        } else {
                            self.collapsed ^= true;
                        }
                        ui.ctx().request_repaint();
                    }
                    let hidden = inspector.width() == 0.;
                    let hint = if hidden {
                        "Показать слои"
                    } else {
                        "Свернуть слои"
                    };
                    identify(&toggle, hint, !hidden);
                    fold_focus = crate::theme::keyboard_focused(ui, &toggle);
                    toggle.on_hover_text(hint);
                    if !hidden {
                        let grip = Rect::from_min_size(inspector.min, vec2(6., inspector.height()));
                        let resize = ui.interact(grip, ui.scope_id().with("resize"), Sense::drag());
                        if resize.hovered() || resize.dragged() {
                            allow = false;
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        }
                        if resize.drag_started() {
                            self.resizing = Some(inspector.width());
                        }
                        if resize.dragged()
                            && let Some(width) = self.resizing
                        {
                            self.width = (width - resize.total_drag_delta().unwrap_or_default().x)
                                .clamp(220., 600.);
                        }
                        if resize.drag_stopped() {
                            self.resizing = None;
                        }
                        crate::theme::gradient(&p, inspector, crate::theme::CHROME_STOPS);
                        p.vline(inspector.left(), inspector.y_range(), Stroke::new(1., EDGE));
                        p.rect_filled(
                            Rect::from_center_size(grip.center(), vec2(2., 28.)),
                            1.,
                            if resize.hovered() { FOCUS } else { EDGE },
                        );
                    }
                    let doc = &mut book.live;
                    if allow
                        && !page.animation.playing
                        && !page.pose.busy()
                        && !page.pose.dragging()
                        && !page.input.dragging()
                        && !page.transform.finishing()
                    {
                        let history = ui.input(|i| {
                            (i.modifiers.ctrl || i.modifiers.command)
                                && (i.key_pressed(Key::Z) || i.key_pressed(Key::Y))
                        });
                        if history || !page.pose.selected(doc) {
                            self.tools
                                .keys(ui, doc, &mut page.transform, &mut page.notice);
                        }
                        if !history && !page.pose.posing {
                            page.panels
                                .keys(ui, doc, &mut self.clipboard, &mut page.notice);
                        }
                    }
                    ui.add_enabled_ui(
                        !page.animation.playing
                            && !page.pose.pending()
                            && !page.transform.pending()
                            && !tab.deferred_save,
                        |ui| {
                            page.panels.show(
                                ui,
                                inspector,
                                doc,
                                &mut self.clipboard,
                                &mut page.notice,
                            );
                        },
                    );
                    let model = doc
                        .active_layer()
                        .filter(|_| !doc.mask_target)
                        .and_then(astrae_paint::ModelReference::read);
                    if model.is_none() {
                        page.pose.posing = false;
                    }
                    let can_drop = interactive
                        && model.is_none()
                        && !page.animation.playing
                        && !page.transform.active()
                        && !page.pose.busy()
                        && !page.panels.modal()
                        && self.tools.adjusting.is_none()
                        && (!page.input.dragging() || page.input.color_drop.active())
                        && ui.input(|i| i.focused);
                    if !can_drop {
                        page.input.color_drop = Default::default();
                    }
                    if let Some(model) = model.as_ref() {
                        page.pose
                            .toolbar(ui, rail, context, doc, model, &mut page.notice);
                    } else {
                        if matches!(self.tools.tool, Tool::Select(_))
                            && doc.document.selection.is_some()
                            && !page.input.dragging()
                            && !page.animation.playing
                            && !page.transform.active()
                        {
                            selection_bar = page.image.selection_bar(
                                canvas,
                                page.view.picture(canvas, tab.dimensions),
                                tab.dimensions,
                            );
                            if let Some(bar) = selection_bar
                                && (pointer.is_some_and(|p| bar.contains(p))
                                    || ui.input(|i| {
                                        i.pointer.press_origin().is_some_and(|p| bar.contains(p))
                                    }))
                            {
                                allow = false;
                            }
                        }
                        self.tools
                            .toolbar(ui, rail, doc, &mut page.transform, &mut page.notice);
                        self.tools.tool_options(
                            ui,
                            context,
                            selection_bar.is_some(),
                            doc,
                            &mut page.transform,
                            &mut page.notice,
                        );
                        self.tools.swatches(
                            ui,
                            rail,
                            doc,
                            can_drop.then_some(&mut page.input.color_drop),
                        );
                    }
                    if !self.tools.sizeable() || model.is_some() {
                        self.tools.end_size();
                    }
                    draw_overlay = model.is_none() && self.tools.sizeable();
                    let tip_blocked = draw_overlay
                        && pointer
                            .is_some_and(|pt| self.tools.rail_rect(canvas).expand(3.).contains(pt));
                    allow = allow
                        && !page.animation.playing
                        && !tip_blocked
                        && !self.tools.capture
                        && !page.panels.modal()
                        && !self.tools.modal()
                        && !page.pose.busy()
                        && !page.transform.finishing();
                    // Move the picture first so the cursor, eyedropper and strokes
                    // use the same transform that will be drawn this frame.
                    page.view.navigate(
                        ui,
                        canvas,
                        tab.dimensions,
                        true,
                        model.is_none() && self.tools.tool == Tool::Hand,
                        allow
                            && !page.input.dragging()
                            && !page.pose.dragging()
                            && !page.transform.dragging()
                            && self.tools.adjusting.is_none(),
                    );
                    let picture = page.view.picture(canvas, tab.dimensions);
                    let dropping = drag.is_some()
                        && ui.input(|i| {
                            i.pointer.any_released()
                                && i.pointer.hover_pos().is_some_and(|pt| {
                                    canvas.contains(pt) && !drawer.is_some_and(|r| r.contains(pt))
                                })
                        });
                    if dropping && let Some(path) = drag {
                        let point = ui
                            .input(|i| i.pointer.hover_pos())
                            .unwrap_or(canvas.center());
                        page.pose.insert(
                            ui,
                            doc,
                            root,
                            path,
                            canvas::point(picture, tab.dimensions, point),
                            &mut page.notice,
                        );
                    }
                    if model.is_some() {
                        if allow || page.pose.dragging() {
                            page.pose
                                .handle(ui, canvas, picture, root, doc, &mut page.notice);
                        }
                    } else if allow
                        || page.input.dragging()
                        || page.transform.dragging()
                        || self.tools.adjusting.is_some()
                    {
                        page.input.handle(
                            ui,
                            canvas,
                            picture,
                            doc,
                            &mut self.tools,
                            &mut page.transform,
                            &mut hover,
                            &mut page.notice,
                            allow,
                        );
                    }
                } else {
                    page.view
                        .navigate(ui, canvas, tab.dimensions, false, false, interactive);
                }
                if let Some(book) = tab.book.as_mut() {
                    page.transform.poll(
                        ui.ctx(),
                        &mut book.live,
                        &mut page.image,
                        &mut page.notice,
                    );
                }
                let picture = page.view.picture(canvas, tab.dimensions);
                if !editing || !page.animation.playing {
                    page.animation.stop();
                    page.image.sync(ui, tab);
                }
                if let Some(gpu) = page
                    .pose
                    .live
                    .as_ref()
                    .or(page.animation.current.as_ref())
                    .or_else(|| page.transform.live(tab.dimensions))
                    .or(page.image.gpu.as_ref())
                {
                    hover.backdrop = page.view.backdrop;
                    hover.zoom = picture.width() * ui.pixels_per_point() / tab.dimensions.x.max(1.);
                    gpu.draw(&p, canvas, picture, hover);
                    if editing && layout::navigator(inspector) {
                        page.view
                            .overview(ui, canvas, inspector, tab.dimensions, gpu);
                    }
                }
                if editing && let Some(book) = tab.book.as_mut() {
                    let clipped = ui.painter_at(canvas);
                    page.input
                        .overlay(ui, &clipped, picture, &book.live, &self.tools);
                    if page.pose.selected(&book.live) {
                        page.pose.overlay(
                            ui,
                            canvas,
                            picture,
                            root,
                            &mut book.live,
                            &mut page.notice,
                        );
                    } else if self.tools.tool == Tool::Transform {
                        page.transform.overlay(&clipped, picture, tab.dimensions);
                    }
                    if let Some(bar) = selection_bar
                        && matches!(self.tools.tool, Tool::Select(_))
                        && book.live.document.selection.is_some()
                        && !page.input.dragging()
                    {
                        p.rect(bar, 9., PANEL, Stroke::new(1., EDGE), StrokeKind::Inside);
                        ui.add_enabled_ui(interactive, |ui| {
                            self.tools.fragment_actions(
                                ui,
                                bar.shrink(5.),
                                &mut book.live,
                                &mut page.transform,
                                &mut page.notice,
                            );
                        });
                    }
                    if draw_overlay {
                        self.tools.sliders(ui, canvas);
                    }
                    let hidden = inspector.width() == 0.;
                    p.rect(
                        fold,
                        5.,
                        CHROME,
                        Stroke::new(
                            if fold_focus { 2. } else { 1. },
                            if fold_focus { crate::theme::BLUE } else { EDGE },
                        ),
                        StrokeKind::Inside,
                    );
                    icon::paint(
                        ui,
                        if hidden { Icon::Layer } else { Icon::Forward },
                        if hidden { TEXT } else { MUTED },
                        fold.center(),
                        16.,
                    );
                    if let Some(strip) = film
                        && !book.live.editing_smart()
                        && !page.pose.pending()
                        && !page.transform.pending()
                    {
                        let enabled = !blocked
                            && !page.panels.modal()
                            && !self.tools.modal()
                            && !page.input.dragging()
                            && !tab.deferred_save;
                        ui.add_enabled_ui(enabled, |ui| {
                            page.animation.show(ui, strip, book, &mut page.notice);
                        });
                    }
                    self.tools.dialogs(ui, &mut page.notice);
                }
            }
            tab.pending = page.pose.pending() || page.transform.pending() || page.input.pending();
            chrome::status(ui, status, root, tab, page, &self.tools);
            mode
        });
        if let Some(edit) = response.inner {
            editor.image_mode(edit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../ai-tests/editor/checks/images.rs"
    ));
}
