use egui::{Color32, PointerButton, Rect, Response, Sense, Ui, vec2};

use super::outliner::button_info;
use crate::theme::{FOCUS, MUTED, TREE_GRIP};

pub(super) fn splitter(ui: &Ui, rect: Rect, horizontal: bool) -> Response {
    let id = ui.scope_id().with(if horizontal {
        "inspector_grip"
    } else {
        "sidebar_grip"
    });
    let response = ui.interact(rect, id, Sense::drag());
    let active = response.hovered() || response.dragged();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0., Color32::from_rgba_unmultiplied(48, 48, 56, 89));
    let size = if horizontal {
        vec2(32., 2.)
    } else {
        vec2(2., 32.)
    };
    painter.rect_filled(
        Rect::from_center_size(rect.center(), size),
        1.,
        if active { FOCUS } else { MUTED },
    );
    button_info(
        &response,
        if horizontal {
            "Изменить высоту инспектора"
        } else {
            "Изменить ширину правой панели"
        },
    );
    if active {
        ui.ctx().set_cursor_icon(if horizontal {
            egui::CursorIcon::ResizeVertical
        } else {
            egui::CursorIcon::ResizeHorizontal
        });
    }
    response
}

pub(super) fn drag_size(
    ui: &Ui,
    grip: &Response,
    end: f32,
    horizontal: bool,
    offset: &mut Option<f32>,
) -> Option<f32> {
    let axis = |point: egui::Pos2| if horizontal { point.y } else { point.x };
    let button = PointerButton::Primary;
    if grip.drag_started_by(button) {
        *offset = ui.input(|input| {
            input
                .pointer
                .press_origin()
                .map(|point| axis(point) - axis(grip.rect.min))
        });
    }
    let size = if grip.dragged_by(button) || grip.drag_stopped_by(button) {
        grip.interact_pointer_pos()
            .zip(*offset)
            .map(|(point, offset)| {
                end - axis(point) + offset - if horizontal { TREE_GRIP } else { 0. }
            })
    } else {
        None
    };
    if grip.drag_stopped() {
        *offset = None;
    }
    size
}
