use egui::{
    Align, Frame, Id, Layout, Rect, Response, RichText, Stroke, TextEdit, Ui, Vec2, pos2,
    text_edit::TextEditOutput, vec2,
};

use crate::{
    components::{button::Button, focus, icon, region as region_ui},
    effects::button_fx,
    theme::{self, EDGE, Icon, MUTED, WELL},
};

/// Single-line input used by project manager forms and panels.
pub struct TextInput<'a> {
    text: &'a mut String,
    hint: &'a str,
    leading: bool,
    id: Option<Id>,
}

impl<'a> TextInput<'a> {
    pub fn new(text: &'a mut String, hint: &'a str) -> Self {
        Self {
            text,
            hint,
            leading: false,
            id: None,
        }
    }

    /// Reserve horizontal room for a leading search icon and trailing clear
    /// button.
    pub fn leading(mut self) -> Self {
        self.leading = true;
        self
    }

    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    fn edit(self) -> TextEdit<'a> {
        let margin = egui::Margin {
            left: if self.leading { 34 } else { 10 },
            right: if self.leading { 34 } else { 10 },
            top: 8,
            bottom: 8,
        };
        let mut edit = TextEdit::singleline(self.text);
        if let Some(id) = self.id {
            edit = edit.id(id);
        }
        edit.font(egui::FontId::proportional(15.))
            .hint_text(RichText::new(self.hint).size(13.).color(MUTED))
            .desired_width(f32::INFINITY)
            .min_size(vec2(0., 36.))
            .frame(
                Frame::new()
                    .inner_margin(margin)
                    .fill(WELL)
                    .corner_radius(6.)
                    .stroke(Stroke::new(1.0_f32, EDGE)),
            )
    }

    pub fn show(self, ui: &mut Ui) -> TextEditOutput {
        self.edit().show(ui)
    }
}

impl egui::Widget for TextInput<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        self.show(ui).response.response
    }
}

#[derive(Clone, Copy)]
pub enum SearchStyle {
    /// Project-manager toolbar search with a 36 px frame.
    Manager,
    /// Compact search used inside the asset drawer and inspector.
    Compact,
}

pub struct SearchResult {
    pub response: Response,
    pub changed: bool,
    pub cleared: bool,
}

/// Search field with leading icon and optional clear button. `id` identifies
/// the text field so callers can request focus by id.
pub fn search(
    ui: &mut Ui,
    rect: Rect,
    query: &mut String,
    hint: &str,
    id: Id,
    style: SearchStyle,
) -> SearchResult {
    match style {
        SearchStyle::Manager => search_manager(ui, rect, query, hint, id),
        SearchStyle::Compact => search_compact(ui, rect, query, hint, id),
    }
}

fn search_manager(ui: &mut Ui, rect: Rect, query: &mut String, hint: &str, id: Id) -> SearchResult {
    let response = ui.place(rect, TextInput::new(query, hint).leading().id(id));
    focus::ring(ui, &response);
    icon::paint_rect(
        ui,
        Icon::Search,
        MUTED,
        Rect::from_center_size(rect.left_center() + vec2(18., 0.), Vec2::splat(16.)),
    );
    let mut cleared = false;
    if !query.is_empty()
        && ui
            .place(
                Rect::from_center_size(rect.right_center() - vec2(18., 0.), Vec2::splat(30.)),
                Button::new("Очистить поиск").icon(Icon::Close, false),
            )
            .clicked()
    {
        query.clear();
        cleared = true;
        response.request_focus();
    }
    SearchResult {
        changed: response.changed(),
        response,
        cleared,
    }
}

fn search_compact(ui: &mut Ui, rect: Rect, query: &mut String, hint: &str, id: Id) -> SearchResult {
    if !rect.is_positive() {
        return SearchResult {
            response: ui.interact(rect, id, egui::Sense::hover()),
            changed: false,
            cleared: false,
        };
    }
    ui.painter_at(rect).rect(
        rect,
        5.,
        WELL,
        Stroke::new(1.0_f32, EDGE),
        egui::StrokeKind::Inside,
    );
    icon::paint_rect(
        ui,
        Icon::Search,
        MUTED,
        Rect::from_center_size(pos2(rect.left() + 17., rect.center().y), Vec2::splat(16.)),
    );
    let font = egui::FontId::proportional(12.);
    let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font));
    let inset = ((rect.height() - row_height) * 0.5).max(0.).round() as i8;
    let text = Rect::from_min_max(
        rect.min + vec2(31., 0.),
        rect.max - vec2(if query.is_empty() { 6. } else { 28. }, 0.),
    );
    let mut input = region_ui::region(
        ui,
        id.with("region"),
        text,
        Layout::left_to_right(Align::Center),
    );
    let response = input.add_sized(
        text.size(),
        TextEdit::singleline(query)
            .id(id)
            .desired_width(text.width())
            .frame(Frame::NONE.inner_margin(egui::Margin::symmetric(0, inset)))
            .align(egui::Align2::LEFT_CENTER)
            .font(font.clone())
            .hint_text(RichText::new(hint).font(font)),
    );
    let mut cleared = false;
    if !query.is_empty() {
        let clear = ui.put(
            Rect::from_center_size(pos2(rect.right() - 13., rect.center().y), vec2(22., 22.)),
            egui::Button::image(theme::image(Icon::Close, MUTED)).frame_when_inactive(false),
        );
        if button_fx(ui, clear)
            .on_hover_text("Очистить поиск")
            .clicked()
        {
            query.clear();
            cleared = true;
            response.request_focus();
        }
    }
    SearchResult {
        changed: response.changed(),
        response,
        cleared,
    }
}
