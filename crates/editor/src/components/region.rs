use egui::{Align, Layout, Rect, Ui, UiBuilder};

/// Child UI restricted to `rect` with its own id salt and clipping.
pub fn region(ui: &mut Ui, id: impl std::hash::Hash, rect: Rect, layout: Layout) -> Ui {
    let mut region = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect).layout(layout));
    region.set_clip_rect(ui.clip_rect().intersect(rect));
    region
}

/// Top-down region aligned to the start.
pub fn top_down(ui: &mut Ui, id: impl std::hash::Hash, rect: Rect) -> Ui {
    region(ui, id, rect, Layout::top_down(Align::Min))
}
