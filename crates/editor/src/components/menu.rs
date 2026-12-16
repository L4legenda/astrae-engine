use egui::{Color32, Frame, Sense, Ui};

use crate::{
    components::{
        button::Button,
        text::{self, TextWrap},
    },
    theme::{self, Icon, MUTED, PANEL},
};

/// Shared popup frame for context menus and dropdown menus.
pub fn frame(fill: Color32) -> Frame {
    theme::chrome(fill).inner_margin(6).corner_radius(8)
}

pub fn context(response: &egui::Response) -> egui::Popup<'_> {
    egui::Popup::context_menu(response).frame(frame(PANEL))
}

pub fn popup(response: &egui::Response) -> egui::Popup<'_> {
    egui::Popup::menu(response).frame(frame(PANEL))
}

pub fn header(ui: &mut Ui, label: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(242., 21.), Sense::hover());
    text::paint(
        ui,
        rect.shrink2(egui::vec2(7., 0.)),
        label,
        11.,
        MUTED,
        TextWrap::SingleLine,
    );
}

pub fn item(ui: &mut Ui, icon: Icon, label: &str, shortcut: &str) -> bool {
    ui.add(Button::menu(icon, label, shortcut)).clicked()
}
