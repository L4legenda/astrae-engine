//! Image workspace. Per-document view state survives tab switches, while
//! tools, colours, clipboard and inspector width follow the user.
mod canvas;
mod controls;
mod gesture;
mod layers;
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
    response.on_hover_text(hint)
}

fn button(ui: &mut Ui, rect: Rect, id: &str, text: &str, active: bool) -> Response {
    let response = box_at(ui, rect, id, active);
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
        let root = &editor.root;
        let drag = editor
            .dragged_model
            .as_deref()
            .filter(|p| astrae_assets::files::is_model(p));
        let blocked = drawer.is_some() || editor.dialog.is_some();
        let Some(tab) = editor.images.current_mut() else {
            return;
        };
        let mut mode = None;
        let page = self.pages.entry(id).or_default();
        let area = ui.available_rect_before_wrap();
        let toolbar = Rect::from_min_size(area.min, vec2(area.width(), BAR));
        let status = Rect::from_min_size(
            area.left_bottom() - vec2(0., INFO),
            vec2(area.width(), INFO),
        );
        let body = Rect::from_min_max(toolbar.left_bottom(), status.right_top());
        let editing = tab.editing && tab.book.is_some();
        let mut canvas = body;
        let mut inspector = Rect::NOTHING;
        if editing {
            let width = if self.collapsed {
                0.
            } else {
                self.width.clamp(220., 600.)
            }
            .min((body.width() - TOOLS - 320.).max(0.));
            inspector = Rect::from_min_max(body.right_top() - vec2(width, 0.), body.max);
            canvas.min.x += TOOLS;
            canvas.max.x = inspector.left();
        }
        page.view.density = ui.pixels_per_point();
        page.image.prepare(tab);
        if ui.input(|i| i.pointer.any_pressed()) {
            page.notice = None;
        }
        ui.push_id(("image", id), |ui| {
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
            crate::theme::gradient(&p, toolbar, crate::theme::CHROME_STOPS);
            p.hline(
                toolbar.x_range(),
                toolbar.bottom() - 0.5,
                Stroke::new(1.0_f32, EDGE),
            );
            p.rect_filled(body, 0., PANEL_BG);
            crate::theme::gradient(&p, status, crate::theme::CHROME_STOPS);
            p.hline(status.x_range(), status.top(), Stroke::new(1.0_f32, EDGE));
            let switch = Rect::from_min_size(
                toolbar.min + vec2(12., 6.),
                vec2(if tab.editing { 136. } else { 96. }, 32.),
            );
            let r = box_at(ui, switch, "mode", false);
            p.rect_filled(switch, 5., WELL);
            label(
                &p,
                switch.left_center() + vec2(10., 0.),
                Align2::LEFT_CENTER,
                if tab.editing {
                    "Редактирование"
                } else {
                    "Просмотр"
                },
                13.,
                TEXT,
            );
            icon::paint(
                ui,
                Icon::Down,
                TEXT,
                switch.right_center() - vec2(16., 0.),
                13.,
            );
            menu::popup(&r).show(|ui| {
                if menu::item(ui, Icon::Visible, "Просмотр", "") {
                    mode = Some(false);
                    ui.close();
                }
                ui.add_enabled_ui(editable(&tab.path), |ui| {
                    if menu::item(ui, Icon::Pencil, "Редактирование", "") {
                        mode = Some(true);
                        ui.close();
                    }
                });
            });
            let anim = Rect::from_min_size(switch.right_top() + vec2(12., 0.), vec2(102., 32.));
            // A smart object's contents have an independent canvas and history.
            // Switching frames here would implicitly close that nested document.
            let can_animate = editing && tab.book.as_ref().is_some_and(|b| !b.live.editing_smart());
            if !can_animate && page.animation.visible {
                page.animation.suspend();
            }
            ui.add_enabled_ui(can_animate, |ui| {
                let r = box_at(ui, anim, "animation", can_animate && page.animation.visible);
                let color = if can_animate {
                    TEXT
                } else {
                    MUTED.gamma_multiply(0.5)
                };
                icon::paint(
                    ui,
                    Icon::Play,
                    color,
                    anim.left_center() + vec2(18., 0.),
                    13.,
                );
                label(
                    &p,
                    anim.left_center() + vec2(30., 0.),
                    Align2::LEFT_CENTER,
                    "Анимация",
                    13.,
                    color,
                );
                if r.clicked() {
                    page.animation.toggle();
                }
            });
            let show_bg = !editing || area.width() >= 1000.;
            if show_bg {
                let bg =
                    Rect::from_min_size(toolbar.right_top() + vec2(-158., 6.), vec2(146., 32.));
                let r = ui.interact(bg, ui.scope_id().with("backdrop"), Sense::click());
                label(
                    &p,
                    bg.right_center() - vec2(9., 0.),
                    Align2::RIGHT_CENTER,
                    ["Фон: шахматный", "Фон: тёмный", "Фон: светлый"][page.view.backdrop as usize],
                    13.,
                    if r.hovered() { FOCUS } else { TEXT },
                );
                if r.clicked() {
                    page.view.background();
                }
            }
            let context = Rect::from_min_max(
                anim.right_top() + vec2(10., 0.),
                toolbar.right_bottom() - vec2(if show_bg { 163. } else { 8. }, 6.),
            );
            let info = format!(
                "{} · {} · {} × {} px · {}{}",
                tab.path.display(),
                tab.path
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_uppercase(),
                tab.dimensions.x as u32,
                tab.dimensions.y as u32,
                crate::browser_ui::file_size(tab.bytes),
                if tab.book.is_none() && tab.dimensions.max_elem() > 4096. {
                    " · Превью до 4096 px"
                } else {
                    ""
                }
            );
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
                        if pointer.is_some_and(|pt| timeline::panel(canvas).contains(pt)) {
                            allow = false;
                        }
                    }
                    let fold =
                        Rect::from_min_size(canvas.right_top() + vec2(-16., 14.), vec2(16., 18.));
                    let toggle = ui.interact(fold, ui.scope_id().with("collapse"), Sense::click());
                    if pointer.is_some_and(|pt| fold.contains(pt)) {
                        allow = false;
                    }
                    if toggle.clicked() && interactive {
                        self.collapsed = !self.collapsed;
                    }
                    toggle.on_hover_text(if self.collapsed {
                        "Показать слои"
                    } else {
                        "Свернуть панель"
                    });
                    let grip = Rect::from_min_size(inspector.min, vec2(6., inspector.height()));
                    let resize = ui.interact(grip, ui.scope_id().with("resize"), Sense::drag());
                    if inspector.width() > 0. && (resize.hovered() || resize.dragged()) {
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
                    if inspector.width() > 0. {
                        crate::theme::gradient(&p, inspector, crate::theme::CHROME_STOPS);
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
                    p.vline(
                        inspector.left(),
                        inspector.y_range(),
                        Stroke::new(1.0_f32, EDGE),
                    );
                    p.rect_filled(
                        Rect::from_center_size(grip.center(), vec2(2., 28.)),
                        1.,
                        if resize.hovered() { FOCUS } else { EDGE },
                    );
                    let rail = Rect::from_min_max(body.min, canvas.left_bottom());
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
                        self.tools.toolbar(
                            ui,
                            rail,
                            context,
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
                    if editing && inspector.width() > 25. {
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
                    if draw_overlay {
                        self.tools.sliders(ui, canvas);
                    }
                    let fold =
                        Rect::from_min_size(canvas.right_top() + vec2(-16., 14.), vec2(16., 18.));
                    p.rect_filled(fold, 2., PANEL_BG);
                    icon::paint(
                        ui,
                        if self.collapsed {
                            Icon::Forward
                        } else {
                            Icon::Back
                        },
                        MUTED,
                        fold.center(),
                        10.,
                    );
                    if can_animate
                        && !book.live.editing_smart()
                        && page.animation.visible
                        && !page.pose.pending()
                        && !page.transform.pending()
                    {
                        let enabled = !blocked
                            && !page.panels.modal()
                            && !self.tools.modal()
                            && !page.input.dragging()
                            && !tab.deferred_save;
                        ui.add_enabled_ui(enabled, |ui| {
                            page.animation.show(
                                ui,
                                timeline::panel(canvas),
                                book,
                                &mut page.notice,
                            );
                        });
                    }
                    self.tools.dialogs(ui, &mut page.notice);
                }
            }
            tab.pending = page.pose.pending() || page.transform.pending() || page.input.pending();
            let left = Rect::from_min_max(status.min, pos2(status.center().x, status.bottom()));
            label(
                &ui.painter_at(left),
                left.left_center() + vec2(14., 0.),
                Align2::LEFT_CENTER,
                &info,
                11.,
                MUTED,
            );
            let advice = if tab.saving() {
                "Сохранение…"
            } else if editing
                && tab
                    .book
                    .as_ref()
                    .is_some_and(|book| page.pose.selected(&book.live))
            {
                page.pose.status_hint()
            } else if editing && status.width() >= 1050. {
                "Пробел или два пальца — панорама · Щипок — масштаб · Ctrl+Z — отменить · Ctrl+S — сохранить"
            } else if editing {
                "Пробел — панорама · Ctrl+Z — отменить · Ctrl+S — сохранить"
            } else if status.width() >= 1050. {
                "← → — листать · Два пальца — панорама · Щипок или колесо — масштаб · Ctrl+W — закрыть вкладку"
            } else {
                "← → — листать · Колесо — масштаб · Ctrl+W — закрыть вкладку"
            };
            let notice = page.notice.as_deref().unwrap_or(advice);
            let right = Rect::from_min_max(pos2(left.right(), left.top()), status.max);
            label(
                &ui.painter_at(right),
                status.right_center() - vec2(14., 0.),
                Align2::RIGHT_CENTER,
                notice,
                11.,
                if page.notice.is_some() { ERROR } else { MUTED },
            );
        });
        if let Some(edit) = mode {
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
