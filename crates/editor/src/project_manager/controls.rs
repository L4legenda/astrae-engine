use egui::{Response, Stroke, Ui, Vec2};

use crate::{
    components::surface::{Effect, FocusRing, HoverFill, Surface},
    effects::ManagerActionFx,
    theme::{ACTIVE, GOLD},
};

pub(super) const ROW_RADIUS: f32 = 6.;

pub(super) fn row_surface(ui: &Ui, response: &Response, selected: bool) -> Vec2 {
    Surface::new(ROW_RADIUS)
        .selected(selected)
        .selected_style(
            ACTIVE.gamma_multiply(0.86),
            Stroke::new(1.0_f32, GOLD.gamma_multiply(0.56)),
        )
        .hover_fill(HoverFill::None)
        .focus(FocusRing::None)
        .effect(Effect::Manager(ManagerActionFx {
            selected,
            ..Default::default()
        }))
        .paint(ui, response)
}
