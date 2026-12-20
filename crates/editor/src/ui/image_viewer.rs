//! Read-only image canvas. Keep only one full sized texture and one in-flight decode.
use crate::{
    components::{button::Button, region},
    editor::Editor,
    images,
    theme::{self, Icon},
};
use egui::{Align, Align2, ColorImage, FontId, Layout, Rect, Sense, TextureHandle, Ui, Vec2, vec2};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
};

type Request = (PathBuf, u64);
type Decoded = Result<ColorImage, String>;

pub(super) const TOOLBAR_HEIGHT: f32 = 44.;

#[derive(Default)]
pub(super) struct Viewer {
    request: Option<Request>,
    loading: Option<(Request, Receiver<Decoded>)>,
    image: Option<(TextureHandle, Vec2)>,
    error: Option<String>,
    zoom: Option<f32>,
    pan: Vec2,
}

impl Viewer {
    pub fn release(&mut self) {
        self.request = None;
        self.image = None;
        // Keep the slot while an old decode is still in flight. Repeated tab
        // switches must not start more workers or retain completed bitmaps.
        if self
            .loading
            .as_ref()
            .is_some_and(|(_, rx)| !matches!(rx.try_recv(), Err(TryRecvError::Empty)))
        {
            self.loading = None;
        }
        self.error = None;
    }

    fn update(&mut self, ctx: &egui::Context, editor: &Editor, path: PathBuf) {
        let key = (path, editor.browser.revision);
        if self.request.as_ref() != Some(&key) {
            self.request = Some(key.clone());
            self.image = None;
            self.error = None;
            self.fit();
        }
        if let Some((pending, receiver)) = &self.loading {
            let result = match receiver.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Empty) => {
                    crate::mcp::inspect::pending_asset();
                    return;
                }
                Err(TryRecvError::Disconnected) => Err("Чтение прервано".into()),
            };
            if pending == &key {
                match result {
                    Ok(data) => {
                        let size = data.source_size();
                        let texture =
                            ctx.load_texture("asset_viewer", data, egui::TextureOptions::LINEAR);
                        self.image = Some((texture, size));
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            self.loading = None;
        }
        if self.image.is_none() && self.error.is_none() {
            let (send, recv) = mpsc::channel();
            let root = editor.root.clone();
            let path = key.0.clone();
            let max = ctx.input(|i| i.max_texture_side).min(4096) as u32;
            let wake = ctx.clone();
            std::thread::spawn(move || {
                let result = astrae_assets::authoring::resolve_asset(&root, &path)
                    .and_then(|absolute| images::decode(&absolute, [max, max]))
                    .map_err(|e| format!("{e:#}"));
                let _ = send.send(result);
                wake.request_repaint();
            });
            self.loading = Some((key, recv));
            crate::mcp::inspect::pending_asset();
        }
    }
    fn fit(&mut self) {
        self.pan = Vec2::ZERO;
        self.zoom = None;
    }

    fn zoom_at(&mut self, scale: f32, delta: f32, offset: Vec2) {
        let next = (scale * delta).clamp(0.005, 64.);
        self.pan = offset + (self.pan - offset) * (next / scale);
        self.zoom = Some(next);
    }

    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor, drawer: Option<Rect>) {
        let Some(path) = editor.active_tab().and_then(|tab| tab.path.clone()) else {
            return;
        };
        self.update(ui.ctx(), editor, path.clone());
        let mut area = ui.available_rect_before_wrap();
        if let Some(drawer) = drawer {
            area.max.y = drawer.top().max(area.min.y);
        }
        ui.painter().rect_filled(area, 0., theme::WELL);
        let head = Rect::from_min_size(area.min, vec2(area.width(), TOOLBAR_HEIGHT));
        let canvas = Rect::from_min_max(head.left_bottom(), area.max);
        let size = self.image.as_ref().map_or(Vec2::splat(1.), |(_, s)| *s);
        let fit = ((canvas.width() - 32.) / size.x)
            .min((canvas.height() - 32.) / size.y)
            .clamp(0.001, 1.);
        let scale = self.zoom.unwrap_or(fit);
        let mut step = 0;
        ui.painter().rect_filled(head, 0., theme::PANEL);
        let tools = super::settings::toolbar_button(ui, head.shrink2(vec2(12., 0.)), editor, false);
        let paths = || {
            editor.browser.entries.iter().filter(|entry| {
                !entry.directory
                    && entry.path.parent() == path.parent()
                    && astrae_assets::files::is_image(&entry.path)
            })
        };
        let has_neighbors = paths().take(2).count() > 1;
        let mut bar = region::region(
            ui,
            "image_toolbar",
            tools,
            Layout::left_to_right(Align::Center),
        );
        bar.set_clip_rect(bar.clip_rect().intersect(tools));
        bar.spacing_mut().item_spacing.x = 5.;
        for (icon, name, direction) in [
            (Icon::Back, "Предыдущее изображение · ←", -1),
            (Icon::Forward, "Следующее изображение · →", 1),
        ] {
            let response = bar.add_enabled(
                has_neighbors,
                Button::icon_only(icon, name).size([29., 29.]).tooltip(name),
            );
            let id = if direction < 0 {
                "image.previous"
            } else {
                "image.next"
            };
            crate::mcp::inspect::response(&bar, id, "button", &response);
            if response.clicked() {
                step = direction;
            }
        }
        let fit_button = bar.add(Button::action("Вписать").tooltip("Вписать в окно · F"));
        crate::mcp::inspect::response(&bar, "image.fit", "button", &fit_button);
        if fit_button.clicked() {
            self.fit();
        }
        let original = bar.add(Button::action("1:1").tooltip("Исходный размер"));
        crate::mcp::inspect::response(&bar, "image.original", "button", &original);
        if original.clicked() {
            self.zoom = Some(1. / ui.pixels_per_point());
            self.pan = Vec2::ZERO;
        }
        let edit = crate::editor::images::editable(&path)
            && bar
                .add(Button::action("Редактировать").tooltip("Открыть в редакторе изображений"))
                .clicked();
        let reveal = super::toolbar::reveal_button(&mut bar, "image.reveal");
        if self.image.is_some() {
            bar.label(
                egui::RichText::new(format!(
                    " {:.0}%   ·   {:.0} × {:.0} ",
                    scale * 100. * ui.pixels_per_point(),
                    size.x,
                    size.y
                ))
                .color(theme::MUTED),
            );
        }
        bar.add(
            egui::Label::new(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .as_ref(),
            )
            .truncate(),
        )
        .on_hover_text(path.display().to_string());
        if canvas.is_positive() {
            let response = ui.interact(
                canvas,
                ui.scope_id().with("image_canvas"),
                Sense::click_and_drag(),
            );
            crate::mcp::inspect::response(ui, "image.canvas", "image", &response);
            if editor.dialog.is_none()
                && !ui.ctx().text_edit_focused()
                && !egui::Popup::is_any_open(ui.ctx())
                && !editor.browser.under_pointer(ui.ctx())
            {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                    step = -1;
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                    step = 1;
                }
                if response.double_clicked() || ui.input(|i| i.key_pressed(egui::Key::F)) {
                    self.fit();
                }
                if response.dragged() {
                    self.pan += response.drag_delta();
                }
                if response.hovered()
                    && let Some(pointer) = response.hover_pos()
                {
                    let delta =
                        ui.input(|i| i.zoom_delta() * (i.smooth_scroll_delta.y * 0.003).exp());
                    if delta != 1. {
                        self.zoom_at(scale, delta, pointer - canvas.center());
                    }
                }
            }
            if let Some((texture, _)) = &self.image {
                let mut clipped = ui.new_child(egui::UiBuilder::new().max_rect(canvas));
                clipped.set_clip_rect(canvas.intersect(ui.clip_rect()));
                let scaled = size * self.zoom.unwrap_or(fit);
                let limit = ((canvas.size() + scaled) * 0.5 - Vec2::splat(12.)).max(Vec2::ZERO);
                self.pan = self.pan.clamp(-limit, limit);
                let shown = Rect::from_center_size(canvas.center() + self.pan, scaled);
                images::checker(&clipped, shown, 16.);
                egui::Image::new((texture.id(), scaled)).paint_at(&clipped, shown);
            } else {
                let message = self.error.as_deref().unwrap_or("Загрузка…");
                let color = if self.error.is_some() {
                    theme::ERROR
                } else {
                    theme::MUTED
                };
                let painter = ui.painter_at(canvas);
                let text = painter.layout(
                    message.into(),
                    FontId::proportional(14.),
                    color,
                    canvas.width().min(560.),
                );
                let rect = Align2::CENTER_CENTER.anchor_size(canvas.center(), text.size());
                painter.galley(rect.min, text, color);
            }
        }
        if edit {
            let result = editor.open_image(path, true);
            editor.report(result);
        } else if reveal {
            editor.browser.reveal(path);
        } else if step != 0 && has_neighbors {
            let files: Vec<_> = paths().map(|e| e.path.clone()).collect();
            if let Some(index) = files.iter().position(|p| p == &path) {
                let next =
                    files[(index as i32 + step).rem_euclid(files.len() as i32) as usize].clone();
                let result = editor.browse_image(next);
                editor.report(result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoom_anchors_the_pixel_under_the_pointer() {
        let mut view = Viewer {
            pan: vec2(7., -15.),
            ..Default::default()
        };
        let pointer = vec2(81., 27.);
        let pixel = (pointer - view.pan) / 1.5;
        view.zoom_at(1.5, 1.2, pointer);
        assert!(((pointer - view.pan) / view.zoom.unwrap() - pixel).length() < 0.001);
        view.fit();
        assert_eq!(view.pan, Vec2::ZERO);
        assert_eq!(view.zoom, None);
    }
}
