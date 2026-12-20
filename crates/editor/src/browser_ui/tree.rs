use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use egui::{Rect, Sense, Ui, Vec2, pos2, vec2};

use crate::{
    components::{
        button::Button,
        icon,
        surface::{Effect, Surface},
        text::{self, TextWrap},
    },
    editor::Browser,
    theme::{FOLDER as GOLD, Icon, TEXT},
};

use super::{Action, filename, folder_drop, menu};

pub(super) fn folder_rows(
    children: &HashMap<PathBuf, Vec<PathBuf>>,
    expanded: &HashSet<PathBuf>,
) -> Vec<(PathBuf, usize)> {
    let mut rows = Vec::new();
    let mut remaining = vec![(Path::new(""), 0)];
    while let Some((path, depth)) = remaining.pop() {
        let root = path.as_os_str().is_empty();
        rows.push((path.to_owned(), depth));
        if (root || expanded.contains(path))
            && let Some(items) = children.get(path)
        {
            remaining.extend(
                items
                    .iter()
                    .rev()
                    .map(|child| (child.as_path(), depth + usize::from(!root))),
            );
        }
    }
    rows
}

pub(super) fn folder_row(
    ui: &mut Ui,
    browser: &Browser,
    has_children: bool,
    path: &Path,
    depth: usize,
    action: &mut Option<Action>,
) -> bool {
    let root = path.as_os_str().is_empty();
    let open = root || browser.expanded.contains(path);
    let indent = (3. + 14. * depth as f32).min(ui.available_width() * 0.45);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    let active = browser.folder == path;
    let toggle = Rect::from_min_size(row.min + vec2(indent, 2.), vec2(19., 24.));
    let item = Rect::from_min_max(pos2(toggle.right() + 2., row.top()), row.max);
    if !root
        && has_children
        && ui
            .put(
                toggle,
                Button::icon_only(
                    if open { Icon::Down } else { Icon::Forward },
                    if open {
                        "Свернуть папку"
                    } else {
                        "Развернуть папку"
                    },
                )
                .tint(TEXT)
                .icon_size(12.)
                .size([19., 24.]),
            )
            .clicked()
    {
        *action = Some(Action::Expand(path.to_owned()));
    }
    let response = ui.interact(
        item,
        ui.scope_id().with(path),
        if root {
            Sense::click()
        } else {
            Sense::click_and_drag()
        },
    );
    if !root && response.drag_started_by(egui::PointerButton::Primary) {
        response.dnd_set_drag_payload(path.to_owned());
    }
    let drop_target = folder_drop(&response, path, action);
    Surface::new(4.)
        .active(active || drop_target)
        .effect(Effect::Editor { strength: 1. })
        .paint(ui, &response);
    let icon_rect =
        Rect::from_center_size(pos2(item.left() + 12., item.center().y), Vec2::splat(14.));
    icon::paint_rect(
        ui,
        if open { Icon::Open } else { Icon::Folder },
        GOLD,
        icon_rect,
    );
    let name = if root {
        "Ассеты".into()
    } else {
        filename(path)
    };
    text::paint(
        ui,
        Rect::from_min_max(item.min + vec2(26., 0.), item.max),
        &name,
        12.,
        TEXT,
        TextWrap::SingleLine,
    );
    if response.clicked() {
        *action = Some(Action::Enter(path.to_owned()));
    }
    if !root {
        menu(&response, path, Some((path, true)), &[], action);
    } else {
        menu(&response, path, None, &browser.missing, action);
    }
    ui.rect_contains_pointer(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_labels_are_vertically_centered_in_their_rows() {
        let assets = tempfile::tempdir().unwrap();
        let browser = Browser::new(assets.path()).unwrap();
        let root = Path::new("");
        let children = HashMap::from([(root.to_owned(), vec![PathBuf::from("models")])]);
        let context = egui::Context::default();
        crate::theme::style(&context);
        let output = crate::checks::ui_frame(&context, egui::RawInput::default(), |ui| {
            for (path, depth) in folder_rows(&children, &browser.expanded) {
                folder_row(
                    ui,
                    &browser,
                    children.contains_key(&path),
                    &path,
                    depth,
                    &mut None,
                );
            }
        });

        for name in ["Ассеты", "models"] {
            let (text, rect) = output
                .shapes
                .iter()
                .find_map(|entry| match &entry.shape {
                    egui::Shape::Text(text) if text.galley.text() == name => {
                        Some((text, entry.clip_rect))
                    }
                    _ => None,
                })
                .expect("folder label");
            let center = text.pos.y + text.galley.size().y * 0.5;
            assert!(
                (center - rect.center().y).abs() < 0.5,
                "{name} is off center"
            );
        }
    }
}
