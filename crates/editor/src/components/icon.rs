use egui::{Color32, Pos2, Rect, Ui, Vec2, emath::GuiRounding, pos2};

use crate::theme::{self, Icon};

/// Paint an icon centered at `center`, scaled to `size`.
pub fn paint(ui: &Ui, icon: Icon, color: Color32, center: Pos2, size: f32) {
    paint_rect(
        ui,
        icon,
        color,
        Rect::from_center_size(center, Vec2::splat(size)),
    );
}

/// Paint an icon into `rect`.
pub fn paint_rect(ui: &Ui, icon: Icon, color: Color32, rect: Rect) {
    theme::image(icon, color).paint_at(ui, rect);
}

/// Paint an icon at the texture resolution closest to the physical rect so
/// navigation icons stay crisp on HiDPI screens.
pub fn paint_loaded(ui: &Ui, icon: Icon, color: Color32, rect: Rect) {
    let pixels_per_point = ui.pixels_per_point();
    let size =
        ((rect.width() * pixels_per_point).ceil().clamp(16., 64.) as u32).next_power_of_two();
    let texture = theme::image(icon, color).source(ui.ctx()).load(
        ui.ctx(),
        egui::TextureOptions::LINEAR,
        egui::load::SizeHint::Size {
            width: size,
            height: size,
            maintain_aspect_ratio: true,
        },
    );
    if let Ok(egui::load::TexturePoll::Ready { texture }) = texture {
        ui.painter().image(
            texture.id,
            rect.round_to_pixels(pixels_per_point),
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            color,
        );
    }
}
