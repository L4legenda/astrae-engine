//! Actions offered for the background, folders and individual asset types.
use super::*;
use crate::components::menu;

fn menu_row(ui: &mut Ui) -> Rect {
    // The longest menu is for an FBX. Leave room for its header, margins
    // and all fifteen actions at the editor's minimum window height.
    let row_height = ((ui.ctx().content_rect().height() - 60.) / 15. - 2.).clamp(28., 34.);
    ui.allocate_space(vec2(242., row_height)).1
}

fn asset_menu_item(ui: &mut Ui, id: &str, icon: Icon, label: &str, shortcut: &str) -> bool {
    let rect = menu_row(ui);
    let action =
        crate::components::button::Button::menu(icon, label, shortcut).show_at(ui, rect, id);
    crate::mcp::inspect::response(ui, format_args!("browser.menu.{id}"), "button", &action);
    action.clicked()
}

fn submenu(ui: &mut Ui, id: &str, icon: Icon, label: &str, contents: impl FnOnce(&mut Ui)) {
    let rect = menu_row(ui);
    let trigger = crate::components::button::Button::submenu(icon, label).show_at(ui, rect, id);
    crate::components::icon::paint(
        ui,
        Icon::Forward,
        MUTED,
        rect.right_center() - vec2(14., 0.),
        12.,
    );
    crate::mcp::inspect::response(ui, format_args!("browser.menu.{id}"), "button", &trigger);
    egui::containers::menu::SubMenu::new().show(ui, &trigger, |ui| {
        ui.set_width(242.);
        ui.spacing_mut().item_spacing.y = 2.;
        contents(ui);
    });
}

pub(super) fn menu(
    response: &egui::Response,
    folder: &Path,
    entry: Option<(&Path, bool)>,
    missing: &[(String, PathBuf)],
    action: &mut Option<Action>,
) {
    use crate::editor::creation::Kind;
    let folder = entry
        .filter(|(_, directory)| *directory)
        .map_or(folder, |(path, _)| path);
    menu::context(response).show(|ui| {
        let heading = entry.map_or_else(
            || asset_location(folder),
            |(path, _)| filename(path).into_owned(),
        );
        // egui popups initially offer a 400-point layout. Give the scroll
        // area the real window height before it chooses the visible rows.
        let height = (ui.ctx().content_rect().height() - 60.).max(90.);
        ui.set_max_height(height + 36.);
        menu::header(ui, &heading);
        egui::ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| {
                ui.set_width(242.);
                ui.spacing_mut().item_spacing.y = 2.;
                if let Some((path, directory)) = entry {
                    let open_label = if !directory && astrae_assets::files::is_scene_json(path) {
                        "Импортировать сцену"
                    } else {
                        "Открыть"
                    };
                    if (directory
                        || astrae_assets::files::is_narrative(path)
                        || astrae_assets::files::is_scene_path(path)
                        || astrae_assets::files::is_image(path)
                        || astrae_assets::files::is_model(path))
                        && asset_menu_item(ui, "open", Icon::Open, open_label, "")
                    {
                        *action = Some(if directory {
                            Action::Enter(path.to_owned())
                        } else {
                            Action::Open(path.to_owned())
                        });
                    }
                    if !directory
                        && (astrae_assets::files::is_model(path)
                            || astrae_assets::authoring::native::is_source(path))
                        && asset_menu_item(ui, "place", Icon::Layer, "Добавить в сцену", "")
                    {
                        *action = Some(Action::Place(path.to_owned()));
                    }
                    if !directory
                        && astrae_assets::files::is_image(path)
                        && asset_menu_item(
                            ui,
                            "reference",
                            Icon::Picture,
                            "Добавить как референс",
                            "",
                        )
                    {
                        *action = Some(Action::Place(path.to_owned()));
                    }
                    if !directory
                        && crate::files::model::import::convertible(path, true)
                        && asset_menu_item(ui, "convert", Icon::Box, "Преобразовать в GLB", "")
                    {
                        *action = Some(Action::Convert(path.to_owned()));
                    }
                    if !directory
                        && crate::editor::images::editable(path)
                        && asset_menu_item(
                            ui,
                            "edit_image",
                            Icon::Pencil,
                            "Редактировать изображение",
                            "",
                        )
                    {
                        *action = Some(Action::EditPicture(path.into()));
                    }
                    if asset_menu_item(ui, "rename", Icon::Pencil, "Переименовать…", "F2")
                    {
                        *action = Some(Action::Move(path.to_owned()));
                    }
                    if !directory {
                        if asset_menu_item(ui, "duplicate", Icon::Copy, "Дублировать", "Ctrl+D")
                        {
                            *action = Some(Action::Duplicate(path.to_owned()));
                        }
                        if asset_menu_item(ui, "delete", Icon::Trash, "Удалить…", "Delete")
                        {
                            *action = Some(Action::Delete(path.to_owned()));
                        }
                    }
                }
                if asset_menu_item(ui, "reveal", Icon::Open, "Показать в проводнике", "")
                {
                    *action = Some(Action::Reveal(
                        entry.map_or(folder, |(path, _)| path).to_owned(),
                    ));
                }
                if asset_menu_item(ui, "folder", Icon::Folder, "Создать папку", "Ctrl+Shift+N")
                {
                    *action = Some(Action::NewFolder(folder.to_owned()));
                }
                if asset_menu_item(ui, "scene", Icon::Layer, "Создать сцену", "") {
                    *action = Some(Action::Create(folder.to_owned(), Kind::Scene));
                }
                submenu(ui, "dialogues", Icon::Dialogue, "Диалоги", |ui| {
                    for (id, icon, label, character) in [
                        ("dialogue", Icon::Dialogue, "Диалог · .dialog", false),
                        ("character", Icon::Character, "Персонаж · .dcharacter", true),
                    ] {
                        if asset_menu_item(ui, id, icon, label, "") {
                            *action = Some(Action::NewStory(folder.to_owned(), character));
                        }
                    }
                });
                for (id, icon, title, kind) in [
                    ("image", Icon::Picture, "Создать изображение…", Kind::Image),
                    ("primitive", Icon::Box, "Создать примитив…", Kind::Primitive),
                    ("fog", Icon::Fog, "Создать туман…", Kind::Fog),
                ] {
                    if asset_menu_item(ui, id, icon, title, "") {
                        *action = Some(Action::Create(folder.to_owned(), kind));
                    }
                }
                if asset_menu_item(
                    ui,
                    "picture",
                    Icon::Picture,
                    "Создать документ Pastrae…",
                    "",
                ) {
                    *action = Some(Action::NewPicture(folder.to_owned()));
                }
                if asset_menu_item(ui, "build", Icon::Box, "Собрать ресурсы", "") {
                    *action = Some(Action::Build);
                }
                if !missing.is_empty() {
                    submenu(
                        ui,
                        "relink",
                        Icon::Refresh,
                        "Восстановить связь",
                        |ui| {
                            relink_files(ui, missing, action);
                        },
                    );
                }
            });
    });
}

fn relink_files(ui: &mut Ui, missing: &[(String, PathBuf)], action: &mut Option<Action>) {
    egui::ScrollArea::vertical()
        .max_height(240.)
        .show(ui, |ui| {
            for (uid, path) in missing {
                let name = path.display().to_string();
                if ui
                    .add(egui::Button::new(&name).truncate().frame(false))
                    .on_hover_text(&name)
                    .clicked()
                {
                    *action = Some(Action::Relink(uid.clone(), path.clone()));
                    ui.close();
                }
            }
        });
}
