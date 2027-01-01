use super::*;

pub(super) const PRESETS: &[(&str, &str)] = &[
    ("en", "English"),
    ("ru", "Русский"),
    ("uk", "Українська"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("es", "Español"),
    ("pt-BR", "Português (Brasil)"),
    ("it", "Italiano"),
    ("pl", "Polski"),
    ("tr", "Türkçe"),
];

fn input(ui: &mut Ui, key: &str, label: &str, value: &mut String, hint: &str) {
    let caption = controls::caption(ui, label);
    let field = ui
        .add(TextInput::new(value, hint).id(ui.scope_id().with(key)))
        .labelled_by(caption.id);
    focus::ring(ui, &field);
    inspect::response(ui, format_args!("translations.{key}"), "input", &field);
}

fn language(ui: &mut Ui, code: &mut String, name: &mut String) {
    let r = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
    let preset = PRESETS
        .iter()
        .position(|(id, _)| code.eq_ignore_ascii_case(id))
        .unwrap_or(PRESETS.len());
    if let Some(i) = selector(
        ui,
        r,
        "translations.preset",
        Icon::Globe,
        preset,
        PRESETS.iter().map(|(_, name)| *name).chain(["Другой язык"]),
    ) {
        let (id, label) = PRESETS.get(i).copied().unwrap_or_default();
        *code = id.into();
        *name = label.into();
    }
    input(ui, "code", "Код языка", code, "Например, en или pt-BR");
    input(ui, "name", "Название в игре", name, "Например, English");
    controls::hint(
        ui,
        "Можно выбрать готовый вариант или указать свой язык и регион.",
    );
}

pub(super) fn show(ctx: &egui::Context, editor: &mut Editor, ws: &mut Workspace) -> bool {
    let Some(form) = &mut ws.form else {
        return true;
    };
    let (title, ok) = match form {
        Form::EditLanguage { .. } => ("Язык перевода", "Применить"),
        Form::RemoveLanguage => ("Удалить язык?", "Удалить"),
        Form::Language { source: true, .. } => ("Исходный язык", "Применить"),
        Form::Language { source: false, .. } => ("Новый язык", "Добавить"),
        Form::Interface { edit: true, .. } => ("Исходная надпись", "Применить"),
        Form::Interface { edit: false, .. } => ("Строка интерфейса", "Добавить"),
        Form::Leave => ("Сохранить переводы?", "Сохранить"),
    };
    let leave = matches!(form, Form::Leave);
    let removing = matches!(form, Form::RemoveLanguage);
    let editing = matches!(form, Form::EditLanguage { .. });
    let size = ctx.content_rect().size();
    let width = (size.x - 72.).clamp(246., 406.);
    let modal = Modal::new(Id::unique(("translation-form", title)), width)
        .margin(18)
        .spacing(10.)
        .show(ctx, |ui| {
            ui.label(RichText::new(title).size(18.).color(TEXT));
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height((size.y - 172.).max(98.))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match form {
                        Form::Language { code, name, .. } | Form::EditLanguage { code, name } => language(ui, code, name),
                        Form::RemoveLanguage => {
                            let language = &ws.catalog.languages[ws.target];
                            ui.add(egui::Label::new(format!("«{}» и его переводы будут удалены при сохранении словаря. Строк в словаре — {}.", language.name, language.strings.len())).wrap());
                            if ws.catalog.default_language.eq_ignore_ascii_case(&language.code) {
                                controls::hint(ui, "Языком игры станет исходный язык проекта.");
                            }
                        }
                        Form::Interface {
                            edit,
                            key,
                            original,
                        } => {
                            if *edit {
                                ui.add(
                                    egui::Label::new(RichText::new(&*key).monospace().color(FOCUS))
                                        .wrap(),
                                );
                                controls::hint(
                                    ui,
                                    "После изменения другие языки потребуют проверки.",
                                );
                            } else {
                                input(ui, "ui_key", "Ключ", key, "menu.play");
                                controls::hint(
                                    ui,
                                    "По этому ключу код игры запрашивает надпись из словаря.",
                                );
                            }
                            controls::caption(ui, "Текст на исходном языке");
                            let field = detail::multiline(
                                ui,
                                ui.scope_id().with("original"),
                                original,
                                3,
                                "Например, Начать игру",
                            );
                            inspect::response(ui, "translations.ui_original", "input", &field);
                        }
                        Form::Leave => {
                            ui.add(
                                egui::Label::new("В словаре есть несохранённые изменения.").wrap(),
                            );
                        }
                    }
                    if let Some(error) = &ws.error {
                        ui.add(
                            egui::Label::new(RichText::new(error).size(13.).color(ERROR)).wrap(),
                        );
                    }
                });
            ui.add_space(6.);
            // Constrain vertical centering to one button row, even after a taller form.
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.),
                Layout::right_to_left(Align::Center).with_main_wrap(true),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let apply = ui.add(if removing {
                        Button::dialog(ok, false).tint(ERROR)
                    } else {
                        Button::dialog(ok, true)
                    });
                    inspect::response(ui, "translations.apply", "button", &apply);
                    let cancel = ui.add(Button::dialog("Отмена", false));
                    inspect::response(ui, "translations.cancel", "button", &cancel);
                    let secondary = if leave {
                        Some(("translations.discard", "Выйти без сохранения"))
                    } else if editing {
                        Some(("translations.remove_language", "Удалить язык…"))
                    } else {
                        None
                    };
                    let clicked = secondary.is_some_and(|(key, label)| {
                        let button = ui.add(Button::dialog(label, false).tint(ERROR));
                        inspect::response(ui, key, "button", &button);
                        button.clicked()
                    });
                    (apply.clicked(), cancel.clicked(), clicked)
                },
            )
            .inner
        });
    let (apply, cancel, secondary) = modal.inner;
    if leave && secondary {
        return false;
    }
    if editing && secondary {
        ws.form = Some(Form::RemoveLanguage);
        ws.error = None;
    } else if cancel || modal::key(ctx, &modal, Modifiers::NONE, Key::Escape) {
        ws.form = None;
        ws.error = None;
    } else if apply || (!removing && modal::key(ctx, &modal, Modifiers::COMMAND, Key::Enter)) {
        if leave {
            ws.form = None;
            match ws.save(editor) {
                Ok(()) => return false,
                Err(error) => ws.error = Some(format!("{error:#}")),
            }
        } else if let Err(error) = ws.apply_form() {
            ws.error = Some(format!("{error:#}"));
        }
    }
    true
}
