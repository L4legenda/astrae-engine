use egui::{FontId, Response, Stroke, StrokeKind, Ui};

use crate::{
    components::surface::{Effect, Surface},
    effects::paint_button_fx,
    theme::{EDGE, FOCUS, GOLD, TEXT, WELL},
};

use super::{Button, Look};

pub(super) fn paint(button: &Button<'_>, ui: &Ui, response: &Response) {
    let rect = response.rect;
    let painter = ui.painter_at(rect);
    match button.look {
        Look::Dialog { primary } => {
            if primary {
                let accent = if response.hovered() { FOCUS } else { GOLD };
                painter.rect_filled(rect, 6., accent);
                paint_button_fx(ui, response, 0.6, 6.);
                if response.has_focus() {
                    painter.rect_stroke(rect, 6., Stroke::new(1.0_f32, FOCUS), StrokeKind::Inside);
                }
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    button.label,
                    FontId::proportional(13.),
                    WELL,
                );
            } else {
                Surface::new(6.)
                    .effect(Effect::Editor { strength: 1. })
                    .paint(ui, response);
                painter.rect_stroke(
                    rect,
                    6.,
                    Stroke::new(1.0_f32, if response.has_focus() { FOCUS } else { EDGE }),
                    StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    button.label,
                    FontId::proportional(13.),
                    button.tint.unwrap_or(TEXT),
                );
            }
        }
        _ => unreachable!(),
    }
}
