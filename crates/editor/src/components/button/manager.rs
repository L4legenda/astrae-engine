use egui::{Color32, FontId, Response, Stroke, StrokeKind, Ui, Vec2};

use crate::{
    components::{
        icon,
        surface::{Effect, FocusRing, HoverFill, Surface},
        text,
    },
    effects::ManagerActionFx,
    theme::{self, ACTIVE, DISABLED_TEXT, ERROR, FOCUS, GOLD, HOVER, TEXT},
};

use super::{Button, Look};

pub(super) fn paint(button: &Button<'_>, ui: &Ui, response: &Response) {
    let enabled = response.enabled();
    let rect = response.rect;
    let painter = ui.painter_at(rect);
    match button.look {
        Look::ManagerWindow { close } => {
            let pressed = response.is_pointer_button_down_on();
            let fill = if enabled && (pressed || response.hovered()) {
                if close {
                    ERROR.gamma_multiply(if pressed { 0.48 } else { 0.27 })
                } else if pressed {
                    ACTIVE
                } else {
                    HOVER
                }
            } else {
                Color32::TRANSPARENT
            };
            let stroke = if theme::keyboard_focused(ui, response) {
                Stroke::new(1.0_f32, FOCUS)
            } else {
                Stroke::NONE
            };
            painter.rect(rect, 6., fill, stroke, StrokeKind::Inside);
            let offset = Vec2::new(0., f32::from(pressed));
            let tint = if enabled { TEXT } else { DISABLED_TEXT };
            if let Some(icon_) = button.icon {
                icon::paint(
                    ui,
                    icon_,
                    tint,
                    rect.center() + offset,
                    button.icon_size.unwrap_or(13.),
                );
            }
        }
        Look::Manager | Look::ManagerMenu | Look::ManagerPrimary => {
            let primary = matches!(button.look, Look::ManagerPrimary);
            let menu = matches!(button.look, Look::ManagerMenu);
            let tint = if !enabled {
                DISABLED_TEXT
            } else if primary {
                Color32::from_rgb(30, 22, 12)
            } else {
                TEXT
            };
            let icon_size = button.icon_size.unwrap_or(15.);
            let icon_width = if button.icon.is_some() { icon_size } else { 0. };
            let gap = if button.icon.is_some() && button.text.is_some() {
                6.
            } else {
                0.
            };
            let text_width = button.text.map_or(0., |text| text::size(ui, text, 14.).x);
            if primary && enabled {
                painter.rect_filled(rect, 6., GOLD);
            }
            let offset = Surface::new(6.)
                .hover_fill(HoverFill::None)
                .focus(FocusRing::None)
                .effect(Effect::Manager(ManagerActionFx {
                    primary,
                    selected: false,
                    keyboard_activation: button.keyboard_activation,
                }))
                .paint(ui, response);
            let center = rect.center() + offset;
            let width = icon_width + gap + text_width;
            let left = if menu {
                rect.left() + 10.
            } else {
                center.x - width * 0.5
            };
            if let Some(icon_) = button.icon {
                icon::paint(
                    ui,
                    icon_,
                    tint,
                    egui::pos2(left + icon_width * 0.5, center.y),
                    icon_size,
                );
            }
            if let Some(text) = button.text {
                let galley =
                    ui.painter()
                        .layout_no_wrap(text.to_owned(), FontId::proportional(14.), tint);
                ui.painter().galley(
                    egui::pos2(left + icon_width + gap, center.y - galley.size().y * 0.5),
                    galley,
                    tint,
                );
            }
        }
        _ => unreachable!(),
    }
}
