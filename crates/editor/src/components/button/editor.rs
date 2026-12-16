use egui::{FontId, Rect, Response, Stroke, StrokeKind, Ui, Vec2};

use crate::{
    components::{
        icon,
        surface::{Effect, FocusRing, Surface},
        text::{self, TextWrap},
    },
    theme::{CHROME, DISABLED_TEXT, EDGE, MUTED, TEXT, WELL},
};

use super::{Button, Look};

pub(super) fn paint(button: &Button<'_>, ui: &Ui, response: &Response) {
    let enabled = response.enabled();
    let rect = response.rect;
    let painter = ui.painter_at(rect);
    match button.look {
        Look::Action => {
            painter.rect_filled(rect, 6., CHROME);
            Surface::new(6.)
                .effect(Effect::Editor { strength: 1. })
                .paint(ui, response);
            let galley = ui.painter().layout_no_wrap(
                button.label.to_owned(),
                FontId::proportional(13.),
                TEXT,
            );
            ui.painter()
                .galley(rect.center() - galley.size() * 0.5, galley, TEXT);
        }
        Look::EditorMenu => {
            Surface::new(6.)
                .effect(Effect::Editor { strength: 1. })
                .paint(ui, response);
            if let Some(icon_) = button.icon {
                icon::paint_rect(
                    ui,
                    icon_,
                    TEXT,
                    Rect::from_center_size(
                        egui::pos2(rect.left() + 17., rect.center().y),
                        Vec2::splat(16.),
                    ),
                );
            }
            let hint_width = if button.shortcut.is_empty() { 0. } else { 80. };
            text::paint(
                ui,
                Rect::from_min_max(
                    rect.min + egui::vec2(31., 0.),
                    rect.max - egui::vec2(9. + hint_width, 0.),
                ),
                button.text.unwrap_or(button.label),
                13.,
                TEXT,
                TextWrap::SingleLine,
            );
            if !button.shortcut.is_empty() {
                ui.painter_at(rect).text(
                    egui::pos2(rect.right() - 9., rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    button.shortcut,
                    FontId::proportional(10.),
                    MUTED,
                );
            }
        }
        Look::MenuChoice => {
            Surface::new(6.)
                .effect(Effect::Outline)
                .focus(FocusRing::PressOrKeyboard)
                .paint(ui, response);
            let color = if enabled { TEXT } else { DISABLED_TEXT };
            if let Some(icon_) = button.icon {
                icon::paint(
                    ui,
                    icon_,
                    color,
                    egui::pos2(rect.left() + 17., rect.center().y),
                    15.,
                );
            }
            text::paint(
                ui,
                Rect::from_min_max(rect.min + egui::vec2(31., 0.), rect.max),
                button.text.unwrap_or(button.label),
                13.,
                color,
                TextWrap::SingleLine,
            );
        }
        Look::FlatIcon => {
            Surface::new(6.)
                .effect(Effect::Editor { strength: 1. })
                .paint(ui, response);
            if let Some(icon_) = button.icon {
                let icon_size = button.icon_size.unwrap_or(14.);
                icon::paint(
                    ui,
                    icon_,
                    if enabled { TEXT } else { MUTED },
                    rect.center(),
                    icon_size,
                );
            }
        }
        Look::IconOnly => {
            Surface::new(6.)
                .effect(Effect::Regular)
                .focus(FocusRing::PressOrKeyboard)
                .paint(ui, response);
            if let Some(icon_) = button.icon {
                icon::paint(
                    ui,
                    icon_,
                    button.tint.unwrap_or(TEXT),
                    rect.center(),
                    button.icon_size.unwrap_or(16.),
                );
            }
        }
        Look::Overlay => {
            painter.rect(
                rect,
                6.,
                WELL,
                Stroke::new(1.0_f32, EDGE),
                StrokeKind::Inside,
            );
            Surface::new(6.)
                .effect(Effect::Editor { strength: 1. })
                .paint(ui, response);
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                button.label,
                FontId::proportional(12.),
                TEXT,
            );
        }
        _ => unreachable!(),
    }
}
