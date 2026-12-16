use egui::{Color32, Response, Stroke, StrokeKind, TextureId, Ui, Vec2};

use crate::{
    effects::{ManagerActionFx, paint_button_fx, paint_outline_button_fx, paint_regular_button_fx},
    theme::{self, ACTIVE, FOCUS, HOVER},
};

/// Shader effect layered on top of the flat surface.
#[derive(Clone, Copy, Default)]
pub enum Effect {
    #[default]
    None,
    Editor {
        strength: f32,
    },
    Regular,
    Outline,
    Manager(ManagerActionFx),
}

/// Which interaction state draws the focus outline.
#[derive(Clone, Copy, Default)]
pub enum FocusRing {
    None,
    #[default]
    Keyboard,
    PressOrKeyboard,
}

/// Fill painted while the pointer is over the surface.
#[derive(Clone, Copy, Default)]
pub enum HoverFill {
    /// `ACTIVE` for selected textures, otherwise `HOVER`.
    #[default]
    Auto,
    None,
}

/// Shared surface painting for buttons, rows, tabs and menu items.
#[derive(Clone, Copy)]
pub struct Surface {
    radius: f32,
    active: bool,
    active_texture: Option<TextureId>,
    hover_fill: HoverFill,
    selected: bool,
    selected_fill: Option<Color32>,
    selected_stroke: Option<Stroke>,
    focus: FocusRing,
    effect: Effect,
}

impl Surface {
    pub fn new(radius: f32) -> Self {
        Self {
            radius,
            active: false,
            active_texture: None,
            hover_fill: HoverFill::Auto,
            selected: false,
            selected_fill: None,
            selected_stroke: None,
            focus: FocusRing::Keyboard,
            effect: Effect::None,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn active_texture(mut self, active_texture: Option<TextureId>) -> Self {
        self.active_texture = active_texture;
        self
    }

    pub fn hover_fill(mut self, hover_fill: HoverFill) -> Self {
        self.hover_fill = hover_fill;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Selection fill/stroke for list rows that use the manager styling.
    pub fn selected_style(mut self, fill: Color32, stroke: Stroke) -> Self {
        self.selected_fill = Some(fill);
        self.selected_stroke = Some(stroke);
        self
    }

    pub fn focus(mut self, focus: FocusRing) -> Self {
        self.focus = focus;
        self
    }

    pub fn effect(mut self, effect: Effect) -> Self {
        self.effect = effect;
        self
    }

    pub fn paint(self, ui: &Ui, response: &Response) -> Vec2 {
        if !response.enabled() {
            return Vec2::ZERO;
        }
        let painter = ui.painter_at(response.rect);
        if self.selected {
            if let Some(fill) = self.selected_fill {
                painter.rect_filled(response.rect, self.radius, fill);
            }
            if let Some(stroke) = self.selected_stroke {
                painter.rect_stroke(response.rect, self.radius, stroke, StrokeKind::Inside);
            }
        }
        let pressed = response.is_pointer_button_down_on();
        let over = response.hovered() || pressed;
        let hover_fill = match self.hover_fill {
            HoverFill::Auto if self.active_texture.is_some() => ACTIVE,
            HoverFill::Auto => HOVER,
            HoverFill::None => Color32::TRANSPARENT,
        };
        if over {
            if hover_fill != Color32::TRANSPARENT {
                painter.rect_filled(response.rect, self.radius, hover_fill);
            }
        } else if let Some(texture) = self.active_texture {
            theme::rounded_texture(&painter, response.rect, self.radius, texture);
        } else if self.active {
            painter.rect_filled(response.rect, self.radius, ACTIVE);
        }
        let offset = match self.effect {
            Effect::None => Vec2::ZERO,
            Effect::Editor { strength } => {
                paint_button_fx(ui, response, strength, self.radius);
                Vec2::ZERO
            }
            Effect::Regular => {
                paint_regular_button_fx(ui, response, self.radius);
                Vec2::ZERO
            }
            Effect::Outline => {
                paint_outline_button_fx(ui, response, self.radius);
                Vec2::ZERO
            }
            Effect::Manager(fx) => fx.paint(ui, response, self.radius),
        };
        let focused = match self.focus {
            FocusRing::None => false,
            FocusRing::Keyboard => theme::keyboard_focused(ui, response),
            FocusRing::PressOrKeyboard => pressed || theme::keyboard_focused(ui, response),
        };
        if focused {
            painter.rect_stroke(
                response.rect,
                self.radius,
                Stroke::new(1.0_f32, FOCUS),
                StrokeKind::Inside,
            );
        }
        offset
    }
}
