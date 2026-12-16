use egui::{
    Context, Response, Stroke, StrokeKind, Ui,
    text::{CCursor, CCursorRange},
    widgets::text_edit::TextEditOutput,
};

use crate::theme::GOLD;

/// Focus a text field and select all text without threading the cursor logic
/// through every dialog.
pub fn select_all(ctx: &Context, field: &mut TextEditOutput, chars: usize) {
    field.response.request_focus();
    field.state.cursor.set_char_range(Some(CCursorRange::two(
        CCursor::new(0),
        CCursor::new(chars),
    )));
    field.state.clone().store(ctx, field.response.id);
}

/// Shared gold focus ring for text fields.
pub fn ring(ui: &Ui, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            6.,
            Stroke::new(1.0_f32, GOLD),
            StrokeKind::Inside,
        );
    }
}
