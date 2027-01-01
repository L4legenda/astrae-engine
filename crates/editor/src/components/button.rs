mod dialog;
mod editor;
mod manager;

use egui::{Color32, Rect, Response, Sense, Ui, Vec2, Widget};

use crate::{components::text, theme::Icon};

#[derive(Clone, Copy)]
enum Look {
    Action,
    EditorMenu,
    MenuChoice,
    FlatIcon,
    IconOnly,
    Dialog { primary: bool },
    Overlay,
    Manager,
    ManagerMenu,
    ManagerPrimary,
    ManagerWindow { close: bool },
}

/// One button widget for editor surfaces, dialogs, menus and the project
/// manager. Visual differences live in the [`Look`] variants instead of in
/// separate implementations in each screen.
pub struct Button<'a> {
    label: &'a str,
    text: Option<&'a str>,
    icon: Option<Icon>,
    shortcut: &'a str,
    tooltip: Option<&'a str>,
    look: Look,
    keyboard_activation: bool,
    size: Option<Vec2>,
    icon_size: Option<f32>,
    tint: Option<Color32>,
    close_on_click: bool,
}

impl<'a> Button<'a> {
    /// Project-manager action button.
    pub fn new(label: &'a str) -> Self {
        Self::base(label, Look::Manager, Some(label))
    }

    pub fn action(label: &'a str) -> Self {
        Self::base(label, Look::Action, Some(label))
    }

    pub fn menu(icon: Icon, label: &'a str, shortcut: &'a str) -> Self {
        Self::base(label, Look::EditorMenu, Some(label))
            .icon(icon, true)
            .shortcut(shortcut)
    }

    pub fn submenu(icon: Icon, label: &'a str) -> Self {
        let mut button = Self::menu(icon, label, "");
        button.close_on_click = false;
        button
    }

    pub fn menu_choice(icon: Icon, label: &'a str) -> Self {
        Self::base(label, Look::MenuChoice, Some(label))
            .icon(icon, true)
            .close_on_click()
    }

    pub fn flat_icon(icon: Icon, hint: &'a str) -> Self {
        Self::base(hint, Look::FlatIcon, None)
            .icon(icon, false)
            .tooltip(hint)
    }

    pub fn icon_only(icon: Icon, name: &'a str) -> Self {
        Self::base(name, Look::IconOnly, None)
            .icon(icon, false)
            .tooltip(name)
    }

    pub fn dialog(label: &'a str, primary: bool) -> Self {
        Self::base(label, Look::Dialog { primary }, Some(label))
    }

    pub fn overlay(label: &'a str) -> Self {
        Self::base(label, Look::Overlay, Some(label))
    }

    fn base(label: &'a str, look: Look, text: Option<&'a str>) -> Self {
        Self {
            label,
            text,
            icon: None,
            shortcut: "",
            tooltip: None,
            look,
            keyboard_activation: false,
            size: None,
            icon_size: None,
            tint: None,
            close_on_click: matches!(look, Look::EditorMenu),
        }
    }

    pub fn icon(mut self, icon: Icon, show_label: bool) -> Self {
        self.icon = Some(icon);
        if !show_label {
            self.text = None;
        }
        self
    }

    pub fn menu_item(mut self) -> Self {
        self.look = Look::ManagerMenu;
        self.close_on_click = true;
        self
    }

    pub fn primary(mut self) -> Self {
        self.look = match self.look {
            Look::Dialog { .. } => Look::Dialog { primary: true },
            _ => Look::ManagerPrimary,
        };
        self
    }

    pub fn window(mut self, icon: Icon) -> Self {
        self.look = Look::ManagerWindow {
            close: matches!(icon, Icon::Close),
        };
        self.icon(icon, false)
    }

    pub fn keyboard_activation(mut self, activated: bool) -> Self {
        self.keyboard_activation = activated;
        self
    }

    pub fn shortcut(mut self, shortcut: &'a str) -> Self {
        self.shortcut = shortcut;
        self
    }

    pub fn tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    pub fn size(mut self, size: impl Into<Vec2>) -> Self {
        self.size = Some(size.into());
        self
    }

    pub fn icon_size(mut self, size: f32) -> Self {
        self.icon_size = Some(size);
        self
    }

    pub fn tint(mut self, color: Color32) -> Self {
        self.tint = Some(color);
        self
    }

    pub fn close_on_click(mut self) -> Self {
        self.close_on_click = true;
        self
    }

    /// Show the button at an explicit rect without moving the layout cursor.
    /// Used for overlay controls and icon buttons in painted rows.
    pub fn show_at(self, ui: &Ui, rect: Rect, id: impl egui::AsIdSalt) -> Response {
        let response = ui.interact(rect, ui.scope_id().with(id), Sense::click());
        let response = self.paint(ui, response);
        if self.close_on_click && response.clicked() {
            ui.close();
        }
        response
    }
}

impl Button<'_> {
    fn text_width(&self, ui: &Ui, size: f32) -> f32 {
        self.text.map_or(0., |text| text::size(ui, text, size).x)
    }

    fn tooltip_or_label(&self) -> Option<&str> {
        self.tooltip
            .or_else(|| self.text.is_none().then_some(self.label))
    }

    fn paint(&self, ui: &Ui, response: Response) -> Response {
        let enabled = response.enabled();
        match self.look {
            Look::Action
            | Look::EditorMenu
            | Look::MenuChoice
            | Look::FlatIcon
            | Look::IconOnly
            | Look::Overlay => editor::paint(self, ui, &response),
            Look::Dialog { .. } => dialog::paint(self, ui, &response),
            Look::Manager
            | Look::ManagerMenu
            | Look::ManagerPrimary
            | Look::ManagerWindow { .. } => manager::paint(self, ui, &response),
        }
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, self.label));
        if let Some(tooltip) = self.tooltip_or_label() {
            response.on_hover_text(tooltip)
        } else {
            response
        }
    }
}

impl Widget for Button<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let size = match self.look {
            Look::Action => self.size.unwrap_or_else(|| {
                let width = self.text_width(ui, 13.);
                Vec2::new(width + 18., 29.)
            }),
            Look::EditorMenu => self.size.unwrap_or(Vec2::new(242., 34.)),
            Look::MenuChoice => Vec2::new(160., 27.),
            Look::FlatIcon => self.size.unwrap_or_else(|| Vec2::new(34., 30.)),
            Look::IconOnly => self.size.unwrap_or_else(|| Vec2::new(30., 30.)),
            Look::Overlay => self.size.unwrap_or_else(|| Vec2::new(80., 30.)),
            Look::Dialog { .. } => {
                let width = self.text_width(ui, 13.);
                Vec2::new((width + 26.).max(88.), 34.)
            }
            Look::Manager | Look::ManagerMenu | Look::ManagerPrimary => {
                if self.text.is_none() {
                    Vec2::new(30., 30.)
                } else {
                    let icon_size = self.icon_size.unwrap_or(15.);
                    let icon_width = if self.icon.is_some() { icon_size } else { 0. };
                    let gap = if self.icon.is_some() && self.text.is_some() {
                        6.
                    } else {
                        0.
                    };
                    let text_width = self.text.map_or(0., |text| text::size(ui, text, 14.).x);
                    Vec2::new(icon_width + gap + text_width + 20., 30.)
                }
            }
            Look::ManagerWindow { .. } => Vec2::new(30., 30.),
        };
        let (_, response) = ui.allocate_exact_size(size, Sense::click());
        let response = self.paint(ui, response);
        if self.close_on_click && response.clicked() {
            ui.close();
        }
        response
    }
}
