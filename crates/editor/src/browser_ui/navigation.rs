use egui::{Align, FontId, Layout, Rect, Sense, Ui, Vec2, pos2, vec2};

use crate::{
    components::{
        icon, region as region_ui,
        surface::{Effect, FocusRing, Surface},
    },
    editor::Browser,
    theme::{DISABLED_TEXT, Icon, MUTED, TEXT},
};

use super::{Action, filename};

pub(super) fn navigation(
    ui: &mut Ui,
    browser: &Browser,
    active_breadcrumb: egui::TextureId,
    action: &mut Option<Action>,
) {
    const HEIGHT: f32 = 29.;
    const LABEL_PADDING: f32 = 10.;
    const ACTION_ICON_WIDTH: f32 = 14.;
    const ACTION_ICON_GAP: f32 = 4.;
    ui.spacing_mut().item_spacing.x = 6.;
    for (icon, enabled, hint, handler) in [
        (
            Icon::Back,
            browser.can_back(),
            "Предыдущая папка",
            Action::Back,
        ),
        (
            Icon::Forward,
            browser.can_forward(),
            "Следующая папка",
            Action::Forward,
        ),
        (
            Icon::Up,
            !browser.folder.as_os_str().is_empty(),
            "На уровень выше",
            Action::Up,
        ),
    ] {
        let response = ui
            .add_enabled_ui(enabled, |ui| {
                ui.allocate_exact_size(vec2(30., HEIGHT), Sense::click()).1
            })
            .inner;
        let name = match icon {
            Icon::Back => "browser.back",
            Icon::Forward => "browser.forward",
            _ => "browser.up",
        };
        crate::mcp::inspect::response(ui, name, "button", &response);
        navigation_surface(ui, &response, hint, None);
        icon::paint_loaded(
            ui,
            icon,
            if enabled { TEXT } else { DISABLED_TEXT },
            Rect::from_center_size(response.rect.center(), Vec2::splat(16.)),
        );
        if response.on_hover_text(hint).clicked() {
            *action = Some(handler);
        }
    }

    let right_actions = [
        (Icon::Down, "Свернуть", Action::Collapse),
        (Icon::Refresh, "Обновить", Action::Refresh),
    ]
    .map(|(icon, label, handler)| {
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), FontId::proportional(13.), TEXT);
        let width = galley.size().x + LABEL_PADDING * 2. + ACTION_ICON_GAP + ACTION_ICON_WIDTH;
        (icon, label, galley, width, handler)
    });
    let actions_width = right_actions.iter().map(|item| item.3).sum::<f32>() + 12.;
    let width = (ui.available_width() - actions_width).max(0.);
    let (_, crumbs) = ui.allocate_space(vec2(width, HEIGHT));
    let mut path_ui = region_ui::region(
        ui,
        "breadcrumbs",
        crumbs,
        Layout::left_to_right(Align::Center),
    );
    path_ui.spacing_mut().item_spacing.x = 2.;
    for (index, path) in browser
        .folder
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .enumerate()
    {
        if index != 0 {
            let (_, separator) = path_ui.allocate_space(Vec2::splat(14.));
            icon::paint_loaded(&path_ui, Icon::Forward, MUTED, separator);
        }
        let name = if path.as_os_str().is_empty() {
            "Ассеты".into()
        } else {
            filename(path)
        };
        let galley =
            path_ui
                .painter()
                .layout_no_wrap(name.to_string(), FontId::proportional(13.), TEXT);
        let (_, rect) = path_ui.allocate_space(vec2(galley.size().x + 2. * LABEL_PADDING, HEIGHT));
        let response = path_ui.interact(rect, path_ui.id().with(path), Sense::click());
        crate::mcp::inspect::response(
            &path_ui,
            format_args!("browser.path.{}", path.display()),
            "breadcrumb",
            &response,
        );
        navigation_surface(
            &path_ui,
            &response,
            &name,
            (path == browser.folder).then_some(active_breadcrumb),
        );
        path_ui.painter_at(rect).galley(
            pos2(
                rect.left() + LABEL_PADDING,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            TEXT,
        );
        if super::folder_drop(&response, path, action) {
            path_ui.painter().rect_stroke(
                rect,
                6.,
                egui::Stroke::new(1.5_f32, crate::theme::GOLD),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            *action = Some(Action::Enter(path.to_owned()));
        }
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        for (icon, label, galley, width, handler) in right_actions {
            let (rect, response) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::click());
            navigation_surface(ui, &response, label, None);
            let icon_rect = Rect::from_center_size(
                pos2(
                    rect.right() - LABEL_PADDING - ACTION_ICON_WIDTH * 0.5,
                    rect.center().y,
                ),
                Vec2::splat(ACTION_ICON_WIDTH),
            );
            icon::paint_loaded(ui, icon, TEXT, icon_rect);
            ui.painter_at(rect).galley(
                pos2(
                    rect.left() + LABEL_PADDING,
                    rect.center().y - galley.size().y * 0.5,
                ),
                galley,
                TEXT,
            );
            if response.clicked() {
                *action = Some(handler);
            }
        }
    });
}

fn navigation_surface(
    ui: &Ui,
    response: &egui::Response,
    label: &str,
    active: Option<egui::TextureId>,
) {
    Surface::new(6.)
        .active_texture(active)
        .effect(Effect::Regular)
        .focus(FocusRing::PressOrKeyboard)
        .paint(ui, response);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
}
