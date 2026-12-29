//! Project file picker shared by portrait and dataset fields.
use super::*;
use crate::components::icon;
use egui::{Sense, Vec2, vec2};

pub(super) fn image(ui: &Ui, r: Rect, assets: &mut Assets, path: &str) {
    ui.painter().rect_filled(r, 12., WELL);
    if let Some(texture) =
        assets
            .images
            .image(ui.ctx(), assets.root, Path::new(path), Kind::Image, None)
    {
        let size = texture.resolution_vec2();
        let rect = Rect::from_center_size(r.center(), size * (r.size() / size).min_elem());
        egui::Image::new((texture.id(), size))
            .corner_radius(12.)
            .paint_at(ui, rect);
    } else {
        icon::paint(
            ui,
            Icon::Picture,
            MUTED,
            r.center(),
            r.width().min(84.) * 0.5,
        );
    }
}
pub(super) fn show(ui: &Ui, tab: &mut StoryTab, assets: &mut Assets, target: Popup) {
    let (title, all_files) = match target {
        Popup::Image(Some(_)) => ("Заменить портрет", false),
        Popup::Image(None) => ("Добавить портрет", false),
        Popup::DataAsset(index) => {
            let Content::Dataset(data) = &tab.content else {
                return;
            };
            if data.fields[index].kind == astrae_assets::dataset::Kind::Asset {
                ("Выбрать файл", true)
            } else {
                ("Выбрать изображение", false)
            }
        }
        _ => return,
    };
    let key = ui.scope_id().with(("assets", tab.id, target));
    let saved = ui.data_mut(|m| m.remove_temp::<(String, usize)>(key));
    let fresh = saved.is_none();
    let (mut query, mut cursor) = saved.unwrap_or_default();
    let mut choice = None;
    let (_, closed) = widgets::modal(ui, key, title, |ui| {
        let id = key.with("filter");
        let [up, down, enter] = widgets::list_keys(ui, id);
        let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
        let search = widgets::search(ui, id, rect, &mut query, "Найти по имени или папке");
        if fresh {
            search.request_focus();
        }
        if search.changed() {
            cursor = 0;
        }
        let needle = widgets::normalized(&query);
        let files: Vec<_> = assets
            .entries
            .iter()
            .filter(|e| {
                if e.directory || (!all_files && !files::is_image(&e.path)) {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                let path = widgets::normalized(&e.path.to_string_lossy());
                needle.split_whitespace().all(|w| path.contains(w))
            })
            .collect();
        if files.is_empty() {
            let message = if needle.is_empty() {
                if all_files {
                    "Добавьте файлы в проект."
                } else {
                    "Добавьте PNG, JPG или WebP в ассеты проекта через файловый менеджер."
                }
            } else {
                "Ничего не найдено. Попробуйте другое имя."
            };
            ui.colored_label(MUTED, message);
            return;
        }
        if up {
            cursor = cursor.saturating_sub(1);
        }
        if down {
            cursor += 1;
        }
        cursor = cursor.min(files.len() - 1);
        if enter {
            choice = Some(portable(&files[cursor].path));
        }
        ui.spacing_mut().item_spacing.y = 2.;
        egui::ScrollArea::vertical()
            .id_salt("images")
            .max_height(ui.available_height().clamp(52., 390.))
            .auto_shrink([false, true])
            .show_rows(ui, 52., files.len(), |ui, range| {
                if fresh || search.changed() || up || down {
                    widgets::reveal_row(ui, range.start, cursor, 52.);
                }
                for i in range {
                    let file = &files[i].path;
                    let path = portable(file);
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    let (rect, r) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 52.), Sense::click());
                    let active = search.has_focus() && i == cursor;
                    if active {
                        ui.painter().rect_filled(rect, 7., theme::HOVER);
                    }
                    widgets::plate(ui, &r, 7., false);
                    let avatar = Rect::from_center_size(
                        rect.left_center() + vec2(26., 0.),
                        Vec2::splat(42.),
                    );
                    if files::is_image(file) {
                        image(ui, avatar, assets, &path);
                    } else {
                        icon::paint(ui, Icon::File, MUTED, avatar.center(), 21.);
                    }
                    let line = rect
                        .shrink2(vec2(0., 5.))
                        .with_min_x(rect.left() + 58.)
                        .with_max_x(rect.right() - 32.);
                    let title =
                        if let Some(parent) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
                            widgets::clipped(
                                ui,
                                line.with_min_y(line.center().y),
                                &portable(parent),
                                12.,
                                MUTED,
                            );
                            line.with_max_y(line.center().y)
                        } else {
                            line
                        };
                    widgets::clipped_font(ui, title, &name, widgets::strong(13.), TEXT);
                    if active || r.hovered() {
                        icon::paint(
                            ui,
                            Icon::Forward,
                            FOCUS,
                            rect.right_center() - vec2(16., 0.),
                            15.,
                        );
                    }
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), &path)
                    });
                    if r.on_hover_text(&path).clicked() {
                        choice = Some(path);
                    }
                }
            });
    });
    if closed || choice.is_some() {
        tab.popup = None;
        if let Some(path) = choice {
            match target {
                Popup::DataAsset(i) => {
                    tab.data_edit(crate::editor::narrative::dataset::Edit::Asset(i, path))
                }
                Popup::Image(index) => character::choose_portrait(ui, tab, index, path),
                _ => unreachable!(),
            }
        }
    } else {
        ui.data_mut(|m| m.insert_temp(key, (query, cursor)));
    }
}
