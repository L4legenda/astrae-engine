use std::path::Path;

use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::{
    components::{
        icon,
        text::{self, TextWrap},
    },
    editor::Browser,
    effects::paint_button_fx,
    files::Entry,
    theme::{
        ACTIVE, AMBER, BLUE, CARD, CARD_HEIGHT, CARD_PREVIEW as PREVIEW, EDGE, FOLDER as GOLD,
        Icon, MUTED, OK as GREEN, TEXT, WELL,
    },
    thumbnails::{Kind, Thumbnails},
};

use super::{Action, file_size, filename, folder_drop, menu, stem};

pub(super) fn card(
    ui: &mut Ui,
    thumbnails: &mut Thumbnails,
    root: &Path,
    browser: &Browser,
    entry: &Entry,
    hidden: bool,
) -> egui::Response {
    let model = !entry.directory && astrae_assets::files::is_model(&entry.path);
    let (rect, _) = ui.allocate_exact_size(vec2(CARD, CARD_HEIGHT), Sense::hover());
    let response = ui.interact(
        rect,
        ui.scope_id().with(&entry.path),
        Sense::click_and_drag(),
    );
    crate::mcp::inspect::response(
        ui,
        format_args!("browser.asset.{}", entry.path.display()),
        "asset",
        &response,
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }
    if hidden {
        return response;
    }
    let painter = ui.painter_at(rect);
    let selected = browser.selected.as_ref() == Some(&entry.path);
    let background = if selected {
        ACTIVE
    } else if response.hovered() {
        Color32::from_rgb(40, 37, 47)
    } else {
        Color32::from_rgb(22, 22, 29)
    };
    painter.rect_filled(rect, 10., background);
    let inner = Rect::from_min_size(rect.min + vec2(1., 1.), vec2(CARD - 2., PREVIEW));
    let top_corners = egui::CornerRadius {
        nw: 9,
        ne: 9,
        sw: 0,
        se: 0,
    };
    let extension = entry
        .path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_uppercase();
    let catalog = browser.catalog_item(&entry.path);
    let name = catalog.map_or_else(|| filename(&entry.path), |item| item.label.as_str().into());
    let scene = !entry.directory && astrae_assets::files::is_scene_path(&entry.path);
    let picture = !entry.directory && astrae_assets::files::is_image(&entry.path);
    let (icon, accent, label, preview) = if entry.directory {
        (Icon::Folder, MUTED, "Папка".into(), None)
    } else if model {
        (
            Icon::Box,
            BLUE,
            format!(
                "{extension} · {}",
                catalog
                    .filter(|item| !item.category.is_empty())
                    .map_or_else(|| stem(&entry.path), |item| item.category.as_str().into())
            ),
            Some(Kind::Model),
        )
    } else if scene {
        (
            Icon::Layer,
            AMBER,
            format!("Сцена · {}", stem(&entry.path)),
            Some(Kind::Scene),
        )
    } else if astrae_assets::files::is_dialogue(&entry.path) {
        (Icon::Dialogue, BLUE, "Диалог".to_owned(), None)
    } else if astrae_assets::files::is_character(&entry.path) {
        (Icon::Character, AMBER, "Персонаж".to_owned(), None)
    } else if picture {
        (
            Icon::Picture,
            GREEN,
            format!("{extension} · {}", file_size(entry.bytes)),
            Some(Kind::Image),
        )
    } else {
        (
            Icon::File,
            MUTED,
            format!(
                "{} · {}",
                if extension.is_empty() {
                    "Файл"
                } else {
                    &extension
                },
                file_size(entry.bytes)
            ),
            None,
        )
    };
    painter.rect_filled(inner, top_corners, WELL);
    if picture {
        egui::Image::new((thumbnails.checker(ui.ctx()), inner.size()))
            .uv(Rect::from_min_size(egui::Pos2::ZERO, inner.size() / 32.))
            .corner_radius(top_corners)
            .paint_at(ui, inner);
    }
    let thumb = preview.and_then(|kind| thumbnails.image(ui.ctx(), root, &entry.path, kind));
    if let Some(thumb) = thumb {
        let size = thumb.resolution_vec2();
        let area = if picture {
            let factor = (inner.width() / size.x).min(inner.height() / size.y);
            Rect::from_center_size(inner.center(), size * factor)
        } else {
            inner
        };
        let rounded = if (area.size() - inner.size()).length_sq() < 0.01 {
            top_corners
        } else {
            egui::CornerRadius::ZERO
        };
        egui::Image::new((thumb.id(), area.size()))
            .corner_radius(rounded)
            .paint_at(ui, area);
    } else {
        let icon = if picture && thumbnails.failed(&entry.path) {
            Icon::File
        } else {
            icon
        };
        let size = if entry.directory { 57. } else { 47. };
        icon::paint(
            ui,
            icon,
            if entry.directory {
                GOLD
            } else if picture && thumbnails.failed(&entry.path) {
                MUTED
            } else {
                accent
            },
            inner.center(),
            size,
        );
        if matches!(icon, Icon::File) {
            let ext = if extension.is_empty() {
                "FILE".to_owned()
            } else {
                extension.chars().take(6).collect()
            };
            painter.text(
                inner.center() + vec2(0., 8.),
                Align2::CENTER_CENTER,
                ext,
                FontId::proportional(9.),
                MUTED,
            );
        }
    }
    let label = if picture && let Some(size) = thumbnails.dimensions(&entry.path) {
        format!("{extension} · {} × {}", size.x as u32, size.y as u32)
    } else if picture && thumbnails.failed(&entry.path) {
        format!("{extension} · Нет превью")
    } else {
        label
    };
    painter.hline(
        inner.x_range(),
        inner.bottom(),
        Stroke::new(1.0_f32, accent.gamma_multiply(0.65)),
    );
    paint_button_fx(ui, &response, 0.75, 10.);
    text::paint(
        ui,
        Rect::from_min_max(
            pos2(rect.left() + 8., inner.bottom() + 7.),
            pos2(rect.right() - 8., inner.bottom() + 38.),
        ),
        &name,
        13.,
        TEXT,
        TextWrap::Lines(2),
    );
    text::paint(
        ui,
        Rect::from_min_max(
            pos2(rect.left() + 8., inner.bottom() + 43.),
            pos2(rect.right() - 8., rect.bottom() - 2.),
        ),
        &label,
        11.,
        accent,
        TextWrap::Lines(1),
    );
    if selected || response.hovered() {
        painter.rect_stroke(
            rect,
            10.,
            Stroke::new(1.0_f32, if selected { GOLD } else { EDGE }),
            StrokeKind::Inside,
        );
    }
    response
}

pub(super) fn card_action(
    ui: &Ui,
    response: egui::Response,
    entry: &Entry,
    action: &mut Option<Action>,
) {
    if !entry.directory
        && crate::editor::images::editable(&entry.path)
        && ui.is_rect_visible(response.rect)
    {
        let rect = Rect::from_min_size(
            response.rect.min + vec2(CARD - 31., PREVIEW - 31.),
            vec2(26., 26.),
        );
        let edit = ui.interact(rect, response.id.with("edit-image"), Sense::click());
        ui.painter()
            .rect_filled(rect, 6., if edit.hovered() { ACTIVE } else { WELL });
        icon::paint(
            ui,
            Icon::Pencil,
            if edit.hovered() { GOLD } else { TEXT },
            rect.center(),
            15.,
        );
        paint_button_fx(ui, &edit, 0.75, 6.);
        let clicked = edit.clicked();
        edit.on_hover_text("Редактировать изображение");
        if clicked {
            *action = Some(Action::EditPicture(entry.path.clone()));
            return;
        }
    }
    if entry.directory && folder_drop(&response, &entry.path, action) {
        ui.painter().rect_stroke(
            response.rect,
            10.,
            Stroke::new(1.5_f32, GOLD),
            StrokeKind::Inside,
        );
    }
    if response.drag_started_by(egui::PointerButton::Primary) {
        response.dnd_set_drag_payload(entry.path.clone());
        if !entry.directory
            && (astrae_assets::files::is_image(&entry.path)
                || astrae_assets::files::is_model(&entry.path)
                || astrae_assets::authoring::native::is_source(&entry.path))
        {
            *action = Some(Action::Drag(entry.path.clone()));
        }
    } else if response.double_clicked() {
        *action = Some(if entry.directory {
            Action::Enter(entry.path.clone())
        } else {
            Action::Open(entry.path.clone())
        });
    } else if response.clicked() {
        *action = Some(Action::Choose(entry.path.clone()));
    }
    if ui.is_rect_visible(response.rect) {
        menu(
            &response,
            entry.path.parent().unwrap_or(Path::new("")),
            Some((&entry.path, entry.directory)),
            action,
        );
    }
}
