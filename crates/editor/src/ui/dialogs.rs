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

pub(super) fn show(ctx: &egui::Context, editor: &mut Editor) {
    let Some(mut dialog) = editor.dialog.take() else {
        return;
    };
    let keep = match &mut dialog {
        Dialog::Image(spec) => Some(image_dialog(ctx, editor, spec)),
        Dialog::ImageCopy(spec) => Some(image_copy_dialog(ctx, editor, spec)),
        Dialog::Folder { name, focus, error } => {
            Some(folder_dialog(ctx, editor, name, focus, error))
        }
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
        | Dialog::ImageCopy(_) => unreachable!(),
        Dialog::Move { .. } => "Переименование / перенос",
        Dialog::DeleteFile(_) => "Удалить файл",
        Dialog::Import(_) => "Импорт из Bevy",
        Dialog::Report(_) => "Отчёт",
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
                | Dialog::ImageCopy(_) => {
                    unreachable!()
                }
                Dialog::Move { old, path } => {
                    ui.label("Новый путь внутри assets");
                    ui.add(TextInput::new(path, ""));
                    if ui.add(Button::action("Применить")).clicked() {
                        result = editor.move_file(old, Path::new(path.trim()));
                        keep = result.is_err();
                    }
                }
                Dialog::DeleteFile(path) => {
                    ui.label(path.display().to_string());
                    ui.label("Редактор проверит ссылки перед удалением.");
                    if ui.add(Button::action("Удалить")).clicked() {
                        result = editor.delete_file(path);
                        keep = result.is_err();
                    }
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
                Dialog::Report(warnings) => {
                    egui::ScrollArea::vertical()
                        .max_height(380.)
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
            let location = crate::browser_ui::asset_location(&editor.browser.folder);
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
        match editor.create_folder(Path::new(name.trim())) {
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
