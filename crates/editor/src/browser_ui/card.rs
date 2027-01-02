use std::path::Path;

use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::{
    components::{
        icon,
        text::{self, TextWrap},
    },
    editor::Editor,
    effects::paint_button_fx,
    files::Entry,
    theme::{
        ACTIVE, AMBER, BLUE, CARD, CARD_HEIGHT, CARD_PREVIEW as PREVIEW, EDGE, FOLDER as GOLD,
        Icon, MUTED, OK as GREEN, TEXT, WELL,
    },
    thumbnails::{Kind, Thumbnails},
};

use super::{Action, file_size, filename, folder_drop, menu};

// Numbered chapters often repeat the collection and file number before the title.
fn scene_title<'a>(name: &'a str, path: &Path) -> &'a str {
    let mut parts = name.rsplitn(3, " · ");
    if let (Some(title), Some(number), Some(_)) = (parts.next(), parts.next(), parts.next())
        && !title.trim().is_empty()
        && !number.is_empty()
        && number.bytes().all(|c| c.is_ascii_digit())
        && path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| {
                stem.strip_prefix(number)
                    .is_some_and(|s| s.starts_with(['_', '-', ' ']))
            })
    {
        return title.trim();
    }
    name
}

pub(super) fn card(
    ui: &mut Ui,
    thumbnails: &mut Thumbnails,
    editor: &Editor,
    entry: &Entry,
    height: f32,
    hidden: bool,
) -> egui::Response {
    let browser = &editor.browser;
    let model = !entry.directory && astrae_assets::files::is_model(&entry.path);
    let (rect, _) = ui.allocate_exact_size(vec2(CARD, height), Sense::hover());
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
    let compact = height < CARD_HEIGHT;
    let scene = !entry.directory && astrae_assets::files::is_scene_path(&entry.path);
    let scene_card = scene && !astrae_assets::files::is_scene_json(&entry.path);
    let preview_height = if scene_card {
        height - if compact { 31. } else { 39. }
    } else if compact {
        (height - 45.).min(PREVIEW)
    } else {
        PREVIEW
    };
    let inner = Rect::from_min_size(rect.min + vec2(1., 1.), vec2(CARD - 2., preview_height));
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
    let meta = browser.describe(&entry.path);
    let name = meta
        .map(|m| m.name.as_str())
        .filter(|name| !name.trim().is_empty())
        .or_else(|| catalog.map(|c| c.label.as_str()))
        .map_or_else(|| filename(&entry.path), Into::into);
    let portrait = meta
        .and_then(|m| m.portraits.first())
        .map(|p| Path::new(&p.path));
    let picture = !entry.directory && astrae_assets::files::is_image(&entry.path);
    let (icon, accent, mut label, preview) = if entry.directory {
        (Icon::Folder, MUTED, "Папка".into(), None)
    } else if model {
        (
            Icon::Box,
            BLUE,
            if let Some(catalog) = catalog {
                if catalog.category.is_empty() {
                    filename(&entry.path).into_owned()
                } else {
                    format!("{} · {}", filename(&entry.path), catalog.category)
                }
            } else {
                format!("{extension} · {}", file_size(entry.bytes))
            },
            Some(Kind::Model),
        )
    } else if scene && astrae_assets::files::is_scene_json(&entry.path) {
        (Icon::Layer, AMBER, "Импорт сцены · JSON".into(), None)
    } else if scene {
        (Icon::Layer, AMBER, "Сцена".into(), Some(Kind::Scene))
    } else if entry.path == std::path::Path::new(astrae_assets::localization::FILE) {
        (Icon::Globe, GREEN, "Переводы игры".to_owned(), None)
    } else if astrae_assets::files::is_dialogue(&entry.path) {
        (Icon::Dialogue, BLUE, "Диалог".to_owned(), None)
    } else if astrae_assets::files::is_dataset(&entry.path) {
        (Icon::Dataset, GREEN, "Набор данных".to_owned(), None)
    } else if astrae_assets::files::is_character(&entry.path) {
        (
            Icon::Character,
            AMBER,
            "Персонаж".to_owned(),
            portrait.map(|_| Kind::Image),
        )
    } else if astrae_assets::files::is_material(&entry.path) {
        (Icon::Material, AMBER, "Материал 3D".to_owned(), None)
    } else if extension == "FOG" {
        (Icon::Fog, BLUE, "Пресет тумана".to_owned(), None)
    } else if crate::editor::environment::is_preset(&entry.path) {
        (Icon::Fog, GREEN, "Окружение".to_owned(), None)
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
    let path = portrait.unwrap_or(&entry.path);
    let open = if scene {
        editor
            .tabs
            .iter()
            .find(|tab| tab.source_path() == Some(path))
    } else {
        None
    };
    let thumb = preview
        .and_then(|kind| thumbnails.image(ui.ctx(), &editor.root, path, kind, open))
        .cloned();
    if let Some(thumb) = thumb {
        let size = thumb.resolution_vec2();
        if picture && let Some(dims) = thumbnails.dimensions(path) {
            label = format!("{extension} · {:.0} × {:.0}", dims.x, dims.y);
        }
        let area = if !scene_card && (compact || picture || portrait.is_some()) {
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
        if !picture && portrait.is_some() {
            crate::images::checker(ui, area.shrink(1.), 9.);
        }
        let mut image = egui::Image::new((thumb.id(), area.size()));
        if scene_card {
            let scale = (inner.width() / size.x).max(inner.height() / size.y);
            image = image.uv(Rect::from_center_size(
                pos2(0.5, 0.5),
                inner.size() / (size * scale),
            ));
        }
        image.corner_radius(rounded).paint_at(ui, area);
    } else {
        let icon = if picture && thumbnails.failed(&entry.path) {
            Icon::File
        } else {
            icon
        };
        let hint_space = if preview.is_some() && compact {
            16.
        } else {
            0.
        };
        let size = (inner.height() - hint_space - 8.).min(if entry.directory { 57. } else { 47. });
        icon::paint(
            ui,
            icon,
            if entry.directory { GOLD } else { accent },
            inner.center() - vec2(0., hint_space * 0.5),
            size,
        );
        if preview.is_some() {
            let failed = thumbnails.failed(path);
            painter.text(
                inner.center_bottom() - vec2(0., if compact { 2. } else { 12. }),
                Align2::CENTER_BOTTOM,
                if failed {
                    "Нет превью"
                } else {
                    "Загрузка…"
                },
                FontId::proportional(11.),
                if failed { AMBER } else { MUTED },
            );
        }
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
    if scene_card {
        let caption = Rect::from_min_max(
            pos2(rect.left() + 10., inner.bottom()),
            pos2(rect.right() - 10., rect.bottom()),
        );
        icon::paint(
            ui,
            Icon::Layer,
            accent,
            caption.left_center() + vec2(7., 0.),
            14.,
        );
        let title = if name == filename(&entry.path) {
            entry
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&name)
        } else {
            scene_title(&name, &entry.path)
        };
        text::paint(
            ui,
            Rect::from_min_max(caption.min + vec2(22., 0.), caption.max),
            title,
            13.,
            TEXT,
            TextWrap::SingleLine,
        );
    } else {
        text::paint(
            ui,
            Rect::from_min_max(
                pos2(
                    rect.left() + 8.,
                    inner.bottom() + if compact { 4. } else { 7. },
                ),
                pos2(
                    rect.right() - 8.,
                    inner.bottom() + if compact { 21. } else { 38. },
                ),
            ),
            &name,
            13.,
            TEXT,
            TextWrap::Lines(if compact { 1 } else { 2 }),
        );
        text::paint(
            ui,
            Rect::from_min_max(
                pos2(
                    rect.left() + 8.,
                    inner.bottom() + if compact { 23. } else { 43. },
                ),
                pos2(rect.right() - 8., rect.bottom() - 2.),
            ),
            &label,
            11.,
            accent,
            TextWrap::Lines(1),
        );
    }
    if selected || response.hovered() {
        painter.rect_stroke(
            rect,
            10.,
            Stroke::new(1.0_f32, if selected { GOLD } else { EDGE }),
            StrokeKind::Inside,
        );
    }
    let mut hint = if scene_card {
        format!("{}\n{}", name, entry.path.display())
    } else {
        format!("{}\n{} · {}", name, entry.path.display(), label)
    };
    if let Some(reason) = thumbnails.failure(path) {
        hint.push('\n');
        hint.push_str(reason);
    }
    response.on_hover_text(hint)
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
            response.rect.min
                + vec2(
                    CARD - 31.,
                    if response.rect.height() < CARD_HEIGHT {
                        (response.rect.height() - 45.).min(PREVIEW)
                    } else {
                        PREVIEW
                    } - 31.,
                ),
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
            && (astrae_assets::files::is_model(&entry.path)
                || astrae_assets::files::is_image(&entry.path)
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
