use std::path::Path;

use egui::{Align, Layout, RichText, Ui};

use crate::{
    components::{
        button::Button,
        focus,
        input::TextInput,
        modal::{self, Modal},
    },
    editor::{CloseRequest, Dialog, Editor},
    theme::{AMBER, ERROR, MUTED},
};

pub(super) fn show(ctx: &egui::Context, editor: &mut Editor, view: &mut crate::view::View) {
    let Some(mut dialog) = editor.dialog.take() else {
        return;
    };
    let keep = match &mut dialog {
        Dialog::Image(spec) => Some(image_dialog(ctx, editor, spec)),
        Dialog::ImageCopy(spec) => Some(image_copy_dialog(ctx, editor, spec)),
        Dialog::DeleteFile(check, focus) => Some(delete_dialog(ctx, editor, check, focus)),
        Dialog::Relink {
            uid,
            old,
            query,
            error,
        } => Some(relink_dialog(ctx, editor, uid, old, query, error)),
        Dialog::Move {
            old,
            path,
            focus,
            error,
        } => Some(move_dialog(ctx, editor, old, path, focus, error)),
        Dialog::Project(draft) => Some(super::settings::show(ctx, editor, view, draft)),
        Dialog::Create(form) => Some(super::creation::show(ctx, editor, form)),
        Dialog::Folder {
            folder,
            name,
            focus,
            error,
        } => Some(folder_dialog(ctx, editor, folder, name, focus, error)),
        Dialog::ConfirmClose {
            request,
            focus,
            error,
        } => Some(close_dialog(ctx, editor, *request, focus, error)),
        Dialog::Save {
            tab,
            path,
            after,
            focus,
            error,
        } => Some(save_dialog(ctx, editor, *tab, path, *after, focus, error)),
        _ => None,
    };
    if let Some(keep) = keep {
        if keep && editor.dialog.is_none() {
            editor.dialog = Some(dialog);
        }
        return;
    }
    let title = match dialog {
        Dialog::Save { .. }
        | Dialog::ConfirmClose { .. }
        | Dialog::Folder { .. }
        | Dialog::Image(_)
        | Dialog::ImageCopy(_)
        | Dialog::Create(_)
        | Dialog::Project(_) => unreachable!(),
        Dialog::Move { .. } | Dialog::DeleteFile(..) | Dialog::Relink { .. } => unreachable!(),
        Dialog::Import(_) => "Импорт из Bevy",
        Dialog::Report(_) => "Результат импорта",
        Dialog::ProjectError(_) => "Настройки проекта",
        Dialog::Rename { .. } => "Переименовать объект",
    };
    let mut keep = true;
    let modal = Modal::new(egui::Id::unique("editor_dialog"), 396.)
        .margin(12)
        .spacing(12.)
        .show(ctx, |ui| {
            ui.label(RichText::new(title).size(21.));
            let mut result = Ok(());
            match &mut dialog {
                Dialog::Save { .. }
                | Dialog::ConfirmClose { .. }
                | Dialog::Folder { .. }
                | Dialog::Image(_)
                | Dialog::ImageCopy(_)
                | Dialog::Create(_)
                | Dialog::Project(_) => {
                    unreachable!()
                }
                Dialog::Move { .. } | Dialog::DeleteFile(..) | Dialog::Relink { .. } => {
                    unreachable!()
                }
                Dialog::Import(path) => {
                    ui.label("Полный путь к сцене Bevy");
                    ui.add(TextInput::new(path, ""));
                    if ui.add(Button::action("Импортировать копию")).clicked() {
                        result = editor.import(Path::new(path.trim()));
                        keep = result.is_err();
                    }
                }
                Dialog::Rename {
                    tab,
                    node,
                    name,
                    focus,
                } => {
                    let field = TextInput::new(name, "Имя объекта").show(ui);
                    if std::mem::take(focus) && !ui.is_sizing_pass() {
                        field.response.request_focus();
                    }
                    let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if (ui.add(Button::action("Переименовать")).clicked() || enter)
                        && !name.trim().is_empty()
                    {
                        if let Some(tab) = editor.tabs.iter_mut().find(|item| item.id == *tab) {
                            let before = tab.document.clone();
                            if let Some(node) =
                                tab.document.nodes.iter_mut().find(|item| item.id == *node)
                            {
                                node.name = name.trim().to_owned();
                            }
                            tab.checkpoint(before);
                        }
                        keep = false;
                    }
                }
                Dialog::ProjectError(error) => {
                    ui.label(RichText::new(error.as_str()).color(ERROR));
                }
                Dialog::Report(warnings) => {
                    egui::ScrollArea::vertical()
                        .max_height((ctx.content_rect().height() - 170.).clamp(60., 380.))
                        .show(ui, |ui| {
                            for warning in warnings {
                                ui.label(warning.as_str());
                            }
                        });
                }
            }
            if let Err(error) = result {
                ui.label(RichText::new(format!("{error:#}")).color(ERROR));
                editor.status = format!("{error:#}");
            }
            if ui.add(Button::action("Закрыть")).clicked() {
                keep = false;
            }
        });
    if keep && !modal.should_close() && editor.dialog.is_none() {
        editor.dialog = Some(dialog);
    }
}

fn scene_modal<R>(
    ctx: &egui::Context,
    key: &str,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::ModalResponse<R> {
    let content_width = ((ctx.content_rect().width() * 0.9).min(480.) - 48.).max(0.);
    Modal::new(egui::Id::unique(key), content_width)
        .spacing(16.)
        .show(ctx, contents)
}

fn relink_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    uid: &str,
    old: &Path,
    query: &mut String,
    error: &mut Option<String>,
) -> bool {
    let mut choice = None;
    let modal = scene_modal(ctx, "relink", |ui| {
        ui.label(RichText::new("Указать файл").size(21.));
        ui.label(RichText::new(format!("Не найден · {}", old.display())).color(AMBER));
        ui.add(TextInput::new(query, "Найти замену в проекте…"));
        let filter = query.trim().to_lowercase();
        let mut count = 0;
        egui::ScrollArea::vertical()
            .max_height((ctx.content_rect().height() * 0.36).min(280.))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for entry in &editor.browser.entries {
                    if entry.directory || !crate::files::same_extension(&entry.path, old) {
                        continue;
                    }
                    if astrae_assets::authoring::SceneFormat::of_path(&entry.path)
                        != astrae_assets::authoring::SceneFormat::of_path(old)
                    {
                        continue;
                    }
                    let name = entry.path.to_string_lossy().replace('\\', "/");
                    if !name.to_lowercase().contains(&filter) {
                        continue;
                    }
                    count += 1;
                    if ui
                        .add(egui::Button::new(&name).truncate().frame(false))
                        .on_hover_text(name)
                        .clicked()
                    {
                        choice = Some(entry.path.clone());
                    }
                }
                if count == 0 {
                    ui.label(
                        RichText::new("Нет файлов этого формата. Добавьте файл в проект.")
                            .color(MUTED),
                    );
                }
            });
        if let Some(msg) = error.as_deref() {
            ui.label(RichText::new(msg).color(ERROR));
        }
        ui.add(Button::dialog("Отмена", false)).clicked()
    });
    if modal.inner || modal.should_close() {
        return false;
    }
    if let Some(path) = choice {
        match editor.relink(uid, &path) {
            Ok(()) => return false,
            Err(e) => *error = Some(format!("{e:#}")),
        }
    }
    true
}

fn delete_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    check: &crate::editor::deletion::DeleteCheck,
    focus: &mut bool,
) -> bool {
    let modal = scene_modal(ctx, "trash_asset", |ui| {
        let file = check.path.file_name().unwrap_or_default().to_string_lossy();
        ui.add(egui::Label::new(RichText::new(format!("Удалить «{file}»?")).size(21.)).truncate())
            .on_hover_text(check.path.display().to_string());
        if check.references.is_empty() {
            ui.label("Файл или список ссылок изменился. Подтвердите удаление ещё раз.");
        } else {
            ui.label(
                RichText::new("Ресурс станет недоступен в этих документах. Ссылки сохранятся.")
                    .color(AMBER),
            );
            egui::Frame::new()
                .fill(crate::theme::WELL)
                .inner_margin(10)
                .corner_radius(7)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height((ctx.content_rect().height() * 0.3).min(195.))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for (path, open) in &check.references {
                                ui.horizontal(|ui| {
                                    let (_, rect) = ui.allocate_space(egui::Vec2::splat(16.));
                                    crate::components::icon::paint_rect(
                                        ui,
                                        crate::theme::Icon::Layer,
                                        crate::theme::GOLD,
                                        rect,
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if *open {
                                            ui.label(
                                                RichText::new("Открыт").color(MUTED).size(12.),
                                            );
                                        }
                                        ui.with_layout(
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.add(egui::Label::new(path).truncate())
                                                    .on_hover_text(path);
                                            },
                                        );
                                    });
                                });
                            }
                        });
                });
        }
        if check.edits.is_some() {
            let edit = check.path.with_extension("editdata");
            ui.add(
                egui::Label::new("Вместе с моделью в корзину попадёт файл правок .editdata.")
                    .wrap(),
            )
            .on_hover_text(edit.display().to_string());
        }
        ui.label(
            RichText::new(
                "До выхода из редактора удаление можно отменить через Ctrl+Z в файловом менеджере.",
            )
            .size(13.)
            .color(MUTED),
        );
        ui.with_layout(
            Layout::right_to_left(Align::Center).with_main_wrap(true),
            |ui| {
                let remove = ui.add(Button::dialog("Всё равно удалить", false).tint(ERROR));
                let cancel = ui.add(Button::dialog("Отмена", false));
                crate::mcp::inspect::response(ui, "browser.delete.confirm", "button", &remove);
                crate::mcp::inspect::response(ui, "browser.delete.cancel", "button", &cancel);
                if *focus && !ui.is_sizing_pass() {
                    cancel.request_focus();
                    *focus = false;
                }
                (remove.clicked(), cancel.clicked())
            },
        )
        .inner
    });
    if modal.inner.1 || modal.should_close() {
        return false;
    }
    if modal.inner.0 {
        let result = editor.confirm_delete(check.clone());
        editor.report(result);
        return false;
    }
    true
}

fn move_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    old: &Path,
    path: &mut String,
    focus: &mut bool,
    error: &mut Option<String>,
) -> bool {
    let modal = scene_modal(ctx, "move_asset", |ui| {
        ui.label(RichText::new("Переименовать или переместить").size(20.));
        ui.label(
            RichText::new("Путь внутри папки ассетов")
                .size(13.)
                .color(MUTED),
        );
        let mut field = TextInput::new(path, "Новый путь").show(ui);
        crate::mcp::inspect::response(ui, "browser.rename.path", "text", &field.response);
        if *focus && !ui.is_sizing_pass() {
            use egui::text::{CCursor, CCursorRange};
            let start = path.rfind('/').map_or(0, |i| i + 1);
            let name = &path[start..];
            let stem = if editor.root.join(old).is_dir() {
                name
            } else {
                name.strip_suffix(astrae_assets::authoring::LEGACY_SUFFIX)
                    .or_else(|| Path::new(name).file_stem()?.to_str())
                    .unwrap_or(name)
            };
            let a = path[..start].chars().count();
            field.state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(a),
                CCursor::new(a + stem.chars().count()),
            )));
            field.state.store(ctx, field.response.id);
            field.response.request_focus();
            *focus = false;
        }
        if let Some(text) = error.as_deref() {
            ui.label(RichText::new(text).color(ERROR));
        }
        ui.with_layout(
            Layout::right_to_left(Align::Center).with_main_wrap(true),
            |ui| {
                let ok = ui.add(Button::dialog("Применить", true));
                crate::mcp::inspect::response(ui, "browser.rename.confirm", "button", &ok);
                let cancel = ui.add(Button::dialog("Отмена", false));
                (
                    ok.clicked()
                        || (field.response.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))),
                    cancel.clicked(),
                )
            },
        )
        .inner
    });
    if modal.inner.1 || modal.should_close() {
        return false;
    }
    if modal.inner.0 {
        let new = Path::new(path.trim());
        if new == old {
            return false;
        }
        match editor.move_file(old, new) {
            Ok(()) => {
                // The old search term may no longer match the renamed card.
                editor.browser.reveal(new.to_owned());
                return false;
            }
            Err(e) => *error = Some(format!("{e:#}")),
        }
    }
    true
}

fn close_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    request: CloseRequest,
    focus: &mut bool,
    error: &mut Option<String>,
) -> bool {
    let Some(name) = editor
        .tab_index(request.tab())
        .map(|i| editor.tabs[i].document.name.as_str())
        .or_else(|| editor.images.get(request.tab())?.path.file_name()?.to_str())
        .or_else(|| {
            editor
                .stories
                .get(request.tab())
                .map(|tab| tab.content.title())
        })
    else {
        editor.cancel_close();
        return false;
    };
    let destination = match request {
        CloseRequest::Tab(_) => "закрытием вкладки",
        CloseRequest::Exit(_) => "закрытием редактора",
    };
    let modal = scene_modal(ctx, "confirm_scene_close", |ui| {
        ui.label(RichText::new("Сохранить изменения?").size(21.));
        ui.label(RichText::new(format!(
            "В документе «{name}» есть несохранённые изменения. Сохранить их перед {destination}?"
        )).size(14.));
        if let Some(error) = error.as_deref() {
            ui.label(RichText::new(error).size(12.).color(AMBER));
        }
        ui.with_layout(
            Layout::right_to_left(Align::Center).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let save = ui.add(Button::dialog("Сохранить", true));
                let discard = ui.add(Button::dialog("Не сохранять", false));
                let cancel = ui.add(Button::dialog("Отмена", false));
                if *focus && !ui.is_sizing_pass() {
                    cancel.request_focus();
                    *focus = false;
                }
                (save.clicked(), discard.clicked(), cancel.clicked())
            },
        )
        .inner
    });
    let (save, discard, cancel) = modal.inner;
    if cancel || modal::key(ctx, &modal, egui::Modifiers::NONE, egui::Key::Escape) {
        editor.cancel_close();
        false
    } else if save || modal::key(ctx, &modal, egui::Modifiers::CTRL, egui::Key::S) {
        match editor.save_before_close(request) {
            Ok(()) => false,
            Err(failure) => {
                *error = Some(format!("{failure:#}"));
                true
            }
        }
    } else if discard {
        editor.continue_close(request);
        false
    } else {
        true
    }
}

fn save_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    tab: u64,
    path: &mut String,
    after: Option<CloseRequest>,
    focus: &mut bool,
    error: &mut Option<String>,
) -> bool {
    let modal = scene_modal(ctx, "save_scene_path", |ui| {
        ui.label(RichText::new("Сохранение сцены").size(21.));
        let caption = ui.label(
            RichText::new("Путь сцены внутри assets")
                .size(12.)
                .color(MUTED),
        );
        let mut field = TextInput::new(path, "")
            .id(egui::Id::unique("save_scene_path_field"))
            .show(ui);
        let response = (*field.response).clone().labelled_by(caption.id);
        if *focus && !ui.is_sizing_pass() {
            focus::select_all(ctx, &mut field, path.chars().count());
            *focus = false;
        }
        if response.changed() {
            *error = None;
        }
        if let Some(error) = error.as_deref() {
            ui.label(RichText::new(error).size(12.).color(AMBER));
        }
        let enter = response.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter));
        ui.with_layout(
            Layout::right_to_left(Align::Center).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let save = ui.add(Button::dialog("Сохранить", true)).clicked();
                let cancel = ui.add(Button::dialog("Отмена", false)).clicked();
                (save || enter, cancel)
            },
        )
        .inner
    });
    let (save, cancel) = modal.inner;
    if cancel || modal::key(ctx, &modal, egui::Modifiers::NONE, egui::Key::Escape) {
        editor.cancel_close();
        false
    } else if save || modal::key(ctx, &modal, egui::Modifiers::CTRL, egui::Key::S) {
        match editor.complete_save(tab, path.trim().into(), after) {
            Ok(()) => false,
            Err(failure) => {
                *error = Some(format!("{failure:#}"));
                true
            }
        }
    } else {
        true
    }
}

fn folder_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    folder: &Path,
    name: &mut String,
    focus: &mut bool,
    error: &mut Option<String>,
) -> bool {
    let id = egui::Id::unique("create_folder");
    let width = (ctx.content_rect().width() * 0.9).min(440.);
    let modal = Modal::new(id, (width - 46.).max(0.))
        .margin(22)
        .spacing(13.)
        .show(ctx, |ui| {
            ui.label(RichText::new("Создать папку").size(21.));
            let location = crate::browser_ui::asset_location(folder);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("В папке: {location}"))
                        .size(12.)
                        .color(MUTED),
                )
                .truncate(),
            );
            let field = ui
                .vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.;
                    let caption = ui.label(RichText::new("Название папки").size(12.).color(MUTED));
                    let mut field = TextInput::new(name, "").id(id.with("name")).show(ui);
                    let response = (*field.response).clone().labelled_by(caption.id);
                    if *focus && !ui.is_sizing_pass() {
                        focus::select_all(ctx, &mut field, name.chars().count());
                        *focus = false;
                        ctx.request_repaint();
                    }
                    response
                })
                .inner;
            if field.changed() {
                *error = None;
            }
            if let Some(error) = error.as_deref() {
                ui.label(RichText::new(error).size(12.).color(ERROR));
            }
            let enter =
                field.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let create = ui.add(Button::dialog("Создать", true)).clicked();
                let cancel = ui.add(Button::dialog("Отмена", false)).clicked();
                (create || enter, cancel)
            })
            .inner
        });
    let (create, cancel) = modal.inner;
    if cancel || modal.should_close() {
        return false;
    }
    if create {
        match editor.create_folder_in(folder, Path::new(name.trim())) {
            Ok(()) => return false,
            Err(failure) => {
                *error = Some(format!("{failure:#}"));
                modal
                    .response
                    .ctx
                    .memory_mut(|memory| memory.request_focus(id.with("name")));
            }
        }
    }
    true
}

fn image_copy_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    spec: &mut crate::editor::images::ImageCopy,
) -> bool {
    let Some(tab) = editor.images.get(spec.tab) else {
        return false;
    };
    let width = (ctx.content_rect().width() - 64.).clamp(180., 424.);
    let message_height = (ctx.content_rect().height() - 195.).clamp(60., 152.);
    let response = Modal::new(egui::Id::unique("recover_image"), width)
        .margin(16)
        .spacing(10.)
        .show(ctx, |ui| {
            ui.heading("Не удалось сохранить рисунок");
            egui::ScrollArea::vertical()
                .max_height(message_height)
                .show(ui, |ui| {
                    ui.label(RichText::new(&spec.reason).color(AMBER));
                    ui.label(format!(
                        "Правки к «{}» остались в этой вкладке. Сохраните рядом копию PNG и \
                    документ .pastrae со слоями и кадрами. Работа продолжится в копии.",
                        tab.path.display()
                    ));
                });
            let mut field = TextInput::new(&mut spec.name, "Имя копии без расширения").show(ui);
            if spec.focus && !ui.is_sizing_pass() {
                focus::select_all(ctx, &mut field, spec.name.chars().count());
                spec.focus = false;
            }
            if let Some(error) = &spec.error {
                ui.colored_label(ERROR, error);
            }
            let enter =
                field.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.with_layout(
                Layout::right_to_left(Align::Center).with_main_wrap(true),
                |ui| {
                    let save = ui.add(Button::dialog("Сохранить копию", true)).clicked();
                    let cancel = ui
                        .add(Button::dialog("Вернуться к рисунку", false))
                        .clicked();
                    (save || enter, cancel)
                },
            )
            .inner
        });
    if response.inner.1 || response.should_close() {
        editor.activate_image(spec.tab);
        return false;
    }
    if response.inner.0 {
        match editor.save_image_copy(spec.tab, &spec.name) {
            Ok(()) => {
                editor.activate_image(spec.tab);
                return false;
            }
            Err(error) => {
                spec.focus = true;
                spec.error = Some(format!("{error:#}"));
            }
        }
    }
    true
}

fn image_dialog(
    ctx: &egui::Context,
    editor: &mut Editor,
    spec: &mut crate::editor::images::NewImage,
) -> bool {
    let modal = scene_modal(ctx, "new_image", |ui| {
        ui.label(RichText::new("Новое изображение").size(21.));
        ui.label(RichText::new(crate::browser_ui::asset_location(&spec.folder)).color(MUTED));
        let mut name = TextInput::new(&mut spec.name, "Название").show(ui);
        if spec.focus && !ui.is_sizing_pass() {
            focus::select_all(ctx, &mut name, spec.name.chars().count());
            spec.focus = false;
            ctx.request_repaint();
        }
        ui.horizontal(|ui| {
            ui.label("Ширина");
            ui.add(
                egui::DragValue::new(&mut spec.width)
                    .range(1..=8192)
                    .suffix(" px"),
            );
            ui.label("Высота");
            ui.add(
                egui::DragValue::new(&mut spec.height)
                    .range(1..=8192)
                    .suffix(" px"),
            );
        });
        if let Some(error) = &spec.error {
            ui.colored_label(ERROR, error);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let create = ui.add(Button::dialog("Создать", true)).clicked();
            let cancel = ui.add(Button::dialog("Отмена", false)).clicked();
            (create, cancel)
        })
        .inner
    });
    if modal.inner.1 || modal.should_close() {
        return false;
    }
    if modal.inner.0 || ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        match editor.create_picture(spec) {
            Ok(()) => return false,
            Err(e) => spec.error = Some(format!("{e:#}")),
        }
    }
    true
}
