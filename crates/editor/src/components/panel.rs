use egui::{Color32, Rect, Ui};

use crate::{
    effects::{StarPanel, paint_stars, request_ambient_frame},
    theme,
};

/// Background gradient with optional animated starfield.
#[derive(Clone, Copy)]
pub struct PanelBackground {
    colors: [Color32; 3],
    stars: Option<StarPanel>,
}

impl PanelBackground {
    pub fn new(colors: [Color32; 3]) -> Self {
        Self {
            colors,
            stars: None,
        }
    }

    pub fn chrome() -> Self {
        Self::new(theme::CHROME_STOPS)
    }

    pub fn panel() -> Self {
        Self::new(theme::PANEL_STOPS)
    }

    pub fn well() -> Self {
        Self::new(theme::WELL_STOPS)
    }

    pub fn stars(mut self, panel: StarPanel) -> Self {
        self.stars = Some(panel);
        self
    }

    pub fn paint(self, ui: &Ui, rect: Rect) {
        if !rect.is_positive() {
            return;
        }
        theme::gradient(ui.painter(), rect, self.colors);
        if let Some(panel) = self.stars {
            let bounds = rect.intersect(ui.clip_rect());
            if bounds.is_positive() {
                request_ambient_frame(ui.ctx());
                paint_stars(
                    ui.painter(),
                    bounds,
                    ui.input(|input| input.time as f32),
                    panel,
                );
            }
        }
    }
}
