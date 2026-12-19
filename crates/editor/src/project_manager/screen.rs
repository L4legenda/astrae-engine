use std::path::Path;

use egui::{Frame, Rect, Stroke, Ui, Vec2, vec2};

use crate::{
    components::{icon, panel::PanelBackground},
    theme::{self, EDGE, GOLD, MUTED, PANEL, TEXT},
};

use super::{Action, Manager, window::Placement};

mod header;
mod recent;

impl Manager {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        window: &winit::window::Window,
        placement: &mut Placement,
    ) -> Option<Action> {
        self.poll_picker();
        if self.form.as_ref().is_some_and(|form| form.picker.is_some()) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(60));
        }
        theme::track_focus(ui.ctx());
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
            return Some(Action::Quit);
        }
        let logo = self
            .logo
            .get_or_insert_with(|| {
                ui.ctx().load_texture(
                    "Astrae project manager",
                    egui::ColorImage::from_rgba_unmultiplied([48, 48], theme::LOGO),
                    egui::TextureOptions::LINEAR,
                )
            })
            .id();
        let action = egui::Panel::top("project_manager_header")
            .exact_size(62.)
            .show_separator_line(false)
            .frame(Frame::new())
            .show_inside(ui, |ui| self.header(ui, window, logo, placement))
            .inner;
        egui::Panel::bottom("manager_footer")
            .exact_size(42.)
            .frame(Frame::new())
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                let r = ui.max_rect();
                PanelBackground::chrome().paint(ui, r);
                ui.painter()
                    .hline(r.x_range(), r.top(), Stroke::new(1.0_f32, EDGE));
                icon::paint_rect(
                    ui,
                    theme::Icon::Folder,
                    GOLD,
                    Rect::from_center_size(r.left_center() + vec2(23., 0.), Vec2::splat(14.)),
                );
                ui.painter().text(
                    r.left_center() + vec2(38., 0.),
                    egui::Align2::LEFT_CENTER,
                    "Проекты",
                    egui::FontId::proportional(11.),
                    TEXT,
                );
                ui.painter().text(
                    r.right_center() - vec2(28., 0.),
                    egui::Align2::RIGHT_CENTER,
                    concat!("Версия ", env!("CARGO_PKG_VERSION")),
                    egui::FontId::proportional(11.),
                    MUTED,
                );
            });
        let list_action = egui::CentralPanel::default()
            .frame(Frame::new().fill(PANEL).inner_margin(16))
            .show_inside(ui, |ui| self.recent_list(ui))
            .inner;
        match &mut self.form {
            Some(form) => form.show(ui.ctx(), logo),
            None => action.or(list_action),
        }
    }
}

pub(super) fn compact_path(path: &Path) -> String {
    if let Some(home) = std::env::home_dir()
        && let Ok(relative) = path.strip_prefix(home)
    {
        return Path::new("~").join(relative).display().to_string();
    }
    let display = path.to_string_lossy();
    #[cfg(windows)]
    if let Some(rest) = display.strip_prefix(r"\\?\") {
        return rest
            .strip_prefix(r"UNC\")
            .map_or_else(|| rest.into(), |s| format!(r"\\{}", s));
    }
    display.into_owned()
}
