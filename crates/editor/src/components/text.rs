use egui::{Color32, FontId, Rect, Ui, Vec2, pos2};

#[derive(Clone, Copy)]
pub enum TextWrap {
    SingleLine,
    Lines(usize),
}

/// Paint left-aligned text clipped to `rect`. Single-line text is vertically
/// centered; multiline text starts at the top of the rect.
pub fn paint(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32, wrap: TextWrap) {
    if !rect.is_positive() {
        return;
    }
    let (rows, centered) = match wrap {
        TextWrap::SingleLine => (1, true),
        TextWrap::Lines(rows) => (rows.max(1), false),
    };
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(size),
        color,
        rect.width(),
    );
    job.wrap.max_rows = rows;
    let galley = ui.painter().layout_job(job);
    let offset = if centered {
        rect.center().y - galley.size().y * 0.5
    } else {
        rect.min.y
    };
    ui.painter_at(rect)
        .galley(pos2(rect.min.x, offset), galley, color);
}

/// Convenience for layout code that only needs the galley size.
pub fn size(ui: &Ui, text: &str, size: f32) -> Vec2 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::WHITE)
        .size()
}
