use egui::{Align2, FontId, Rect, Ui, Vec2};

use crate::{
    components::tile,
    effects::paint_orbital,
    theme::{Icon, MUTED, TEXT},
};

pub enum EmptyArt {
    None,
    Orbital { size: Vec2 },
    Badge { icon: Icon, size: f32 },
}

pub struct EmptyState<'a> {
    title: &'a str,
    hint: Option<&'a str>,
    art: EmptyArt,
    title_size: f32,
    hint_size: f32,
    top: Option<f32>,
    art_offset: f32,
}

impl<'a> EmptyState<'a> {
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            hint: None,
            art: EmptyArt::None,
            title_size: 20.,
            hint_size: 13.,
            top: None,
            art_offset: 32.,
        }
    }

    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = Some(hint);
        self
    }

    pub fn art(mut self, art: EmptyArt) -> Self {
        self.art = art;
        self
    }

    pub fn title_size(mut self, size: f32) -> Self {
        self.title_size = size;
        self
    }

    pub fn hint_size(mut self, size: f32) -> Self {
        self.hint_size = size;
        self
    }

    /// Anchor the text near the top of the rect instead of below artwork.
    pub fn top(mut self, offset: f32) -> Self {
        self.top = Some(offset);
        self
    }

    pub fn art_offset(mut self, offset: f32) -> Self {
        self.art_offset = offset;
        self
    }

    pub fn show(self, ui: &Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        let title_color = TEXT;
        let hint_color = MUTED;
        if let Some(top) = self.top {
            let title_y = rect.top() + top;
            painter.text(
                egui::pos2(rect.center().x, title_y),
                Align2::CENTER_TOP,
                self.title,
                FontId::proportional(self.title_size),
                title_color,
            );
            if let Some(hint) = self.hint {
                painter.text(
                    egui::pos2(rect.center().x, title_y + 26.),
                    Align2::CENTER_TOP,
                    hint,
                    FontId::proportional(self.hint_size),
                    hint_color,
                );
            }
            return;
        }
        let art_rect = match self.art {
            EmptyArt::None => {
                Rect::from_center_size(rect.center() - egui::vec2(0., self.art_offset), Vec2::ZERO)
            }
            EmptyArt::Orbital { size } => {
                let art =
                    Rect::from_center_size(rect.center() - egui::vec2(0., self.art_offset), size);
                paint_orbital(ui, art);
                art
            }
            EmptyArt::Badge { icon: icon_, size } => {
                let art = Rect::from_center_size(
                    rect.center() - egui::vec2(0., self.art_offset),
                    Vec2::splat(size),
                );
                tile::badge(ui, art, icon_);
                art
            }
        };
        let bottom = art_rect.center_bottom();
        painter.text(
            bottom + egui::vec2(0., 12.),
            Align2::CENTER_TOP,
            self.title,
            FontId::proportional(self.title_size),
            title_color,
        );
        if let Some(hint) = self.hint {
            painter.text(
                bottom + egui::vec2(0., 48.),
                Align2::CENTER_TOP,
                hint,
                FontId::proportional(self.hint_size),
                hint_color,
            );
        }
    }
}
