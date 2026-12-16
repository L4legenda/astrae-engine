use egui::{Align, Layout, Rect, RichText, TextureId, Ui, Vec2, pos2, vec2};

use crate::{
    components::{
        button::Button,
        region,
        text::{self, TextWrap},
    },
    theme::{Icon, MUTED, TEXT},
};

#[derive(Clone, Copy)]
pub enum ControlStyle {
    Editor,
    Manager,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    Minimize,
    ToggleMaximize,
    Close,
}

/// Minimize / maximize / close controls shared by the editor and the project
/// manager title bars.
pub fn window_controls(
    ui: &mut Ui,
    rect: Rect,
    maximized: bool,
    style: ControlStyle,
) -> Option<WindowAction> {
    let mut controls = region::region(
        ui,
        "window_controls",
        rect,
        Layout::right_to_left(Align::Center),
    );
    controls.spacing_mut().item_spacing.x = match style {
        ControlStyle::Editor => 2.,
        ControlStyle::Manager => 5.,
    };
    let (button_size, icon_size) = match style {
        ControlStyle::Editor => (vec2(34., 30.), 14.),
        ControlStyle::Manager => (vec2(30., 30.), 13.),
    };
    let mut action = None;
    let close = match style {
        ControlStyle::Editor => controls.add(
            Button::flat_icon(Icon::Close, "Закрыть окно")
                .size(button_size)
                .icon_size(icon_size),
        ),
        ControlStyle::Manager => controls.add(Button::new("Закрыть окно").window(Icon::Close)),
    };
    if close.clicked() {
        action = Some(WindowAction::Close);
    }
    let (glyph, hint) = if maximized {
        (Icon::Copy, "Восстановить окно")
    } else {
        (Icon::Maximize, "Развернуть окно")
    };
    let maximize = match style {
        ControlStyle::Editor => controls.add(
            Button::flat_icon(glyph, hint)
                .size(button_size)
                .icon_size(icon_size),
        ),
        ControlStyle::Manager => controls.add(Button::new(hint).window(glyph)),
    };
    if maximize.clicked() {
        action = action.or(Some(WindowAction::ToggleMaximize));
    }
    let minimize = match style {
        ControlStyle::Editor => controls.add(
            Button::flat_icon(Icon::Minimize, "Свернуть окно")
                .size(button_size)
                .icon_size(icon_size),
        ),
        ControlStyle::Manager => controls.add(Button::new("Свернуть окно").window(Icon::Minimize)),
    };
    if minimize.clicked() {
        action = action.or(Some(WindowAction::Minimize));
    }
    action
}

#[derive(Clone, Copy)]
pub enum BrandStyle {
    Editor,
    Manager,
}

/// Logo, project/brand title and subtitle. Manager headers paint into an
/// existing rect; editor titles use a layout child so the tab strip follows.
pub fn brand(
    ui: &mut Ui,
    rect: Rect,
    logo: TextureId,
    title: &str,
    subtitle: &str,
    style: BrandStyle,
) {
    match style {
        BrandStyle::Editor => {
            let mut brand = region::region(ui, "brand", rect, Layout::left_to_right(Align::Center));
            brand.add(egui::Image::new((logo, Vec2::splat(30.))));
            brand.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(title).size(16.)).truncate());
                ui.add(egui::Label::new(RichText::new(subtitle).size(9.).color(MUTED)).truncate());
            });
        }
        BrandStyle::Manager => {
            let center = rect.center().y;
            let logo_rect =
                Rect::from_center_size(pos2(rect.left() + 31., center), Vec2::splat(30.));
            if rect.width() > 31. {
                egui::Image::new((logo, logo_rect.size())).paint_at(ui, logo_rect);
            }
            let right = rect.right() - 6.;
            let label_rect = |y: f32| {
                Rect::from_min_max(
                    pos2(logo_rect.right() + 11., y - 9.),
                    pos2(right.max(logo_rect.right() + 11.), y + 9.),
                )
            };
            text::paint(
                ui,
                label_rect(center - 5.),
                title,
                16.,
                TEXT,
                TextWrap::SingleLine,
            );
            text::paint(
                ui,
                label_rect(center + 10.),
                subtitle,
                9.,
                MUTED,
                TextWrap::SingleLine,
            );
        }
    }
}
