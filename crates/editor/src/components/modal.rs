use egui::{Align2, Color32, Context, Id, ModalResponse, Ui, Vec2};

use crate::theme::{self, PANEL};

/// Shared dialog shell: centered modal, dark backdrop and consistent frame.
pub struct Modal {
    id: Id,
    content_width: f32,
    margin: i8,
    spacing: f32,
    backdrop_alpha: u8,
    offset: Vec2,
    fade_in: bool,
}

impl Modal {
    pub fn new(id: Id, content_width: f32) -> Self {
        Self {
            id,
            content_width: content_width.max(0.),
            margin: 24,
            spacing: 16.,
            backdrop_alpha: 166,
            offset: Vec2::ZERO,
            fade_in: false,
        }
    }

    pub fn margin(mut self, margin: i8) -> Self {
        self.margin = margin;
        self
    }

    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing;
        self
    }

    pub fn backdrop_alpha(mut self, alpha: u8) -> Self {
        self.backdrop_alpha = alpha;
        self
    }

    pub fn offset(mut self, offset: Vec2) -> Self {
        self.offset = offset;
        self
    }

    pub fn fade_in(mut self, fade_in: bool) -> Self {
        self.fade_in = fade_in;
        self
    }

    pub fn show<R>(self, ctx: &Context, contents: impl FnOnce(&mut Ui) -> R) -> ModalResponse<R> {
        let mut area = egui::Modal::default_area(self.id)
            .default_width(self.content_width + f32::from(self.margin) * 2.)
            .fade_in(self.fade_in);
        if self.offset != Vec2::ZERO {
            area = area.anchor(Align2::CENTER_CENTER, self.offset);
        }
        egui::Modal::new(self.id)
            .area(area)
            .frame(
                theme::chrome(PANEL)
                    .inner_margin(self.margin)
                    .corner_radius(12.),
            )
            .backdrop_color(Color32::from_black_alpha(self.backdrop_alpha))
            .show(ctx, |ui| {
                ui.set_width(self.content_width);
                ui.spacing_mut().item_spacing.y = self.spacing;
                contents(ui)
            })
    }
}

/// Keyboard shortcut that only fires when this modal is on top.
pub fn key<R>(
    ctx: &Context,
    modal: &ModalResponse<R>,
    modifiers: egui::Modifiers,
    key: egui::Key,
) -> bool {
    modal.is_top_modal
        && !modal.any_popup_open
        && ctx.input_mut(|input| input.consume_key(modifiers, key))
}
