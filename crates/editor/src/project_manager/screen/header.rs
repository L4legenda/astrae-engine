use egui::{Rect, Ui, pos2, vec2};

use crate::{
    components::{
        button::Button,
        panel::PanelBackground,
        title_bar::{self, BrandStyle, ControlStyle, WindowAction},
    },
    effects::StarPanel,
    theme::{self, EDGE},
};

use super::super::{Action, Manager, window::Placement};

impl Manager {
    pub(super) fn header(
        &mut self,
        ui: &mut Ui,
        window: &winit::window::Window,
        logo: egui::TextureId,
        placement: &mut Placement,
    ) -> Option<Action> {
        let bounds = ui.max_rect();
        PanelBackground::chrome()
            .stars(StarPanel::Header)
            .paint(ui, bounds);
        theme::horizon(
            ui.painter(),
            Rect::from_min_max(bounds.left_bottom() - vec2(0., 1.), bounds.right_bottom()),
        );

        let mut right = bounds.right() - 18.;
        let center = bounds.center().y;
        let mut reserve = |width, height, gap| {
            let min = pos2(right - width, center - height * 0.5);
            right = min.x - gap;
            Rect::from_min_size(min, vec2(width, height))
        };
        let close = reserve(30., 30., 5.);
        let maximize = reserve(30., 30., 5.);
        let minimize = reserve(30., 30., 10.);
        let divider = reserve(1., 30., 10.);
        let show_labels = bounds.width() >= 540.;
        let create = reserve(if show_labels { 134. } else { 36. }, 30., 12.);
        let open = reserve(if show_labels { 106. } else { 36. }, 30., 8.);
        self.drag_rect = Rect::from_min_max(bounds.min, pos2(right, bounds.bottom()));

        title_bar::brand(
            ui,
            self.drag_rect,
            logo,
            "Astrae Editor",
            "МЕНЕДЖЕР ПРОЕКТОВ",
            BrandStyle::Manager,
        );
        ui.painter().rect_filled(divider, 0., EDGE);

        let (new_shortcut, open_shortcut) = if self.form.is_none() {
            ui.input_mut(|input| {
                (
                    input.consume_key(egui::Modifiers::COMMAND, egui::Key::N),
                    input.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
                )
            })
        } else {
            (false, false)
        };
        let mut actions = ui.new_child(egui::UiBuilder::new());
        if self.form.is_some() {
            actions.disable();
        }
        let opening = actions.place(
            open,
            Button::new("Открыть…")
                .icon(theme::Icon::Open, show_labels)
                .keyboard_activation(open_shortcut),
        );
        let creating = actions.place(
            create,
            Button::new("Новый проект")
                .icon(theme::Icon::Plus, show_labels)
                .primary()
                .keyboard_activation(new_shortcut),
        );
        let controls = title_bar::window_controls(
            ui,
            close.union(maximize).union(minimize),
            placement.maximized(window),
            ControlStyle::Manager,
        );
        if self.form.is_some() {
            return None;
        }
        match controls {
            Some(WindowAction::Minimize) => {
                window.set_minimized(true);
                return None;
            }
            Some(WindowAction::ToggleMaximize) => {
                placement.toggle(window);
                return None;
            }
            Some(WindowAction::Close) => return Some(Action::Quit),
            None => {}
        }
        if creating.clicked() || new_shortcut {
            Some(Action::CreateForm)
        } else if opening.clicked() || open_shortcut {
            Some(Action::OpenForm)
        } else {
            None
        }
    }
}
