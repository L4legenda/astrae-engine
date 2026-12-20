use egui::{Color32, Sense, Ui, Vec2};

use crate::{
    components::icon,
    effects::paint_button_fx,
    theme::{self, ACTIVE, DISABLED_TEXT, FOCUS, GOLD, HOVER, Icon, MUTED, TEXT},
};

#[derive(Clone, Copy)]
pub enum ToggleStyle {
    /// Viewport tool: gold selected fill and a dark icon.
    Tool,
    /// Small square toolbar toggle in a well group.
    Toolbar,
    /// Viewport shading mode toggle.
    Shading,
}

pub struct Toggle<'a> {
    icon: Icon,
    active: bool,
    hint: &'a str,
    style: ToggleStyle,
}

impl<'a> Toggle<'a> {
    pub fn tool(icon: Icon, active: bool, hint: &'a str) -> Self {
        Self {
            icon,
            active,
            hint,
            style: ToggleStyle::Tool,
        }
    }

    pub fn toolbar(icon: Icon, active: bool, hint: &'a str) -> Self {
        Self {
            icon,
            active,
            hint,
            style: ToggleStyle::Toolbar,
        }
    }

    pub fn shading(icon: Icon, active: bool, hint: &'a str) -> Self {
        Self {
            icon,
            active,
            hint,
            style: ToggleStyle::Shading,
        }
    }

    pub fn show(self, ui: &mut Ui, target: &'static str) -> bool {
        let hint = self.hint;
        self.show_with_tooltip(ui, target, |ui| {
            ui.label(hint);
        })
    }

    pub fn show_with_tooltip(
        self,
        ui: &mut Ui,
        target: &'static str,
        tooltip: impl FnOnce(&mut Ui),
    ) -> bool {
        let size = match self.style {
            ToggleStyle::Shading => Vec2::new(29., 28.),
            ToggleStyle::Tool | ToggleStyle::Toolbar => Vec2::new(30., 29.),
        };
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        crate::mcp::inspect::response(ui, target, "toggle", &response);
        let enabled = response.enabled();
        let over = response.hovered() || response.is_pointer_button_down_on();
        let painter = ui.painter_at(rect);
        let fill = match self.style {
            ToggleStyle::Tool => {
                if self.active {
                    Some(GOLD)
                } else if over {
                    Some(HOVER)
                } else {
                    None
                }
            }
            ToggleStyle::Toolbar => {
                if self.active {
                    Some(ACTIVE)
                } else if over {
                    Some(HOVER)
                } else {
                    None
                }
            }
            ToggleStyle::Shading => {
                if self.active {
                    Some(ACTIVE)
                } else if !enabled {
                    Some(Color32::from_rgb(31, 30, 39))
                } else if over {
                    Some(HOVER)
                } else {
                    Some(Color32::from_rgb(31, 30, 39))
                }
            }
        };
        let radius = match self.style {
            ToggleStyle::Tool | ToggleStyle::Toolbar => 2.,
            ToggleStyle::Shading => 2.,
        };
        if let Some(fill) = fill {
            painter.rect_filled(rect, radius, fill);
        }
        paint_button_fx(ui, &response, 0.85, 4.);
        if theme::keyboard_focused(ui, &response) {
            painter.rect_stroke(
                rect,
                2.,
                egui::Stroke::new(1.0_f32, FOCUS),
                egui::StrokeKind::Inside,
            );
        }
        let (icon_size, tint) = match self.style {
            ToggleStyle::Tool => (
                18.,
                if !enabled {
                    DISABLED_TEXT
                } else if self.active {
                    Color32::from_rgb(25, 19, 14)
                } else {
                    MUTED
                },
            ),
            ToggleStyle::Toolbar | ToggleStyle::Shading => (
                16.,
                if !enabled {
                    DISABLED_TEXT
                } else if self.active {
                    GOLD
                } else {
                    TEXT
                },
            ),
        };
        icon::paint(ui, self.icon, tint, rect.center(), icon_size);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, self.active, self.hint)
        });
        response.on_hover_ui(tooltip).clicked()
    }
}
