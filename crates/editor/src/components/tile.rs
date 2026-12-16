use egui::{Rect, Stroke, Ui};

use crate::{
    components::icon,
    theme::{CHROME, GOLD, Icon},
};

/// Rounded icon tile used by project rows and empty states.
pub fn badge(ui: &Ui, rect: Rect, icon_: Icon) {
    ui.painter().rect(
        rect,
        8.,
        CHROME,
        Stroke::new(1.0_f32, GOLD.gamma_multiply(0.55)),
        egui::StrokeKind::Inside,
    );
    icon::paint_rect(ui, icon_, GOLD, rect.shrink(rect.width() * 0.23));
}
