use super::*;

const TYPES: [(FieldKind, &str); 8] = [
    (FieldKind::Text, "Текст"),
    (FieldKind::Multiline, "Многострочный текст"),
    (FieldKind::Integer, "Целое число"),
    (FieldKind::Number, "Дробное число"),
    (FieldKind::Bool, "Да / нет"),
    (FieldKind::Color, "Цвет"),
    (FieldKind::Image, "Изображение"),
    (FieldKind::Asset, "Файл проекта"),
];

fn label(kind: FieldKind) -> &'static str {
    TYPES.iter().find(|(k, _)| *k == kind).unwrap().1
}

pub(super) fn show(
    ui: &mut Ui,
    data: &Dataset,
    popup: &mut Option<Popup>,
    change: &mut Option<Edit>,
    reveal: Option<usize>,
) {
    if widgets::command(
        ui,
        Icon::Plus,
        "Добавить поле",
        "Новое поле для всех записей",
        true,
    )
    .clicked()
    {
        *popup = Some(Popup::DataField(None));
    }
    ui.add_space(4.);
    for (i, field) in data.fields.iter().enumerate() {
        let row = ui.push_id(i, |ui| {
            let wide = ui.available_width() >= 460.;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.;
                let w = (ui.available_width() - 102.).max(100.);
                let (r, open) = ui.allocate_exact_size(vec2(w, 58.), Sense::click());
                widgets::plate(ui, &open, 6., false);
                let inner = r.shrink2(vec2(8., 6.));
                let text = if wide {
                    inner.with_max_x(inner.right() - 172.)
                } else {
                    inner
                };
                let name = if field.required {
                    format!("{} *", field.label)
                } else {
                    field.label.clone()
                };
                widgets::clipped_font(
                    ui,
                    text.with_max_y(text.center().y),
                    &name,
                    widgets::strong(15.),
                    TEXT,
                );
                let hint = if wide {
                    field.key.clone()
                } else {
                    format!("{} · {}", field.key, label(field.kind))
                };
                widgets::clipped(ui, text.with_min_y(text.center().y), &hint, 13., MUTED);
                if wide {
                    widgets::clipped(
                        ui,
                        inner.with_min_x(inner.right() - 166.),
                        label(field.kind),
                        13.,
                        MUTED,
                    );
                }
                open.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, open.enabled(), &name)
                });
                if open.on_hover_text("Изменить поле").clicked()
                    || widgets::icon_button(ui, Icon::Pencil, "Изменить поле").clicked()
                {
                    *popup = Some(Popup::DataField(Some(i)));
                }
                if tool(ui, i > 0, Icon::Up, "Переместить выше") {
                    *change = Some(Edit::MoveField(i, i - 1));
                }
                if tool(
                    ui,
                    i + 1 < data.fields.len(),
                    Icon::Down,
                    "Переместить ниже",
                ) {
                    *change = Some(Edit::MoveField(i, i + 1));
                }
            });
        });
        if reveal == Some(i) {
            row.response.scroll_to_me(None);
        }
    }
}

fn draft_error(data: &Dataset, index: Option<usize>, field: &Field) -> Option<&'static str> {
    if field.label.trim().is_empty() {
        Some("Введите название поля")
    } else if !astrae_assets::dataset::valid_key(&field.key) {
        Some("Укажите ключ без пробелов. Подойдут буквы, цифры, точка, дефис и подчёркивание.")
    } else if data
        .fields
        .iter()
        .enumerate()
        .any(|(i, f)| Some(i) != index && f.key == field.key)
    {
        Some("Этот ключ уже занят")
    } else if let Some(old) = index.map(|i| &data.fields[i])
        && old.kind != field.kind
        && data.records.iter().any(|r| {
            r.values
                .get(&old.key)
                .is_some_and(|v| !field.kind.accepts(v) && *v != old.kind.initial())
        })
    {
        Some("В записях есть несовместимые значения. Сначала перенесите их в другое поле.")
    } else {
        None
    }
}

pub(in crate::ui::narrative) fn field_dialog(ui: &Ui, tab: &mut StoryTab, index: Option<usize>) {
    let Content::Dataset(data) = &tab.content else {
        return;
    };
    let id = ui.scope_id().with(("data-field", tab.id, index));
    let draft = ui.data(|m| m.get_temp::<Field>(id));
    let fresh = draft.is_none();
    let mut field = draft.unwrap_or_else(|| {
        index
            .map(|i| data.fields[i].clone())
            .unwrap_or_else(|| Field::new("", "", FieldKind::Text))
    });
    let mut change = None;
    let mut cancel = false;
    let name = if index.is_none() {
        "Новое поле"
    } else {
        "Изменить поле"
    };
    let (_, closed) = widgets::modal(ui, id, name, |ui| {
        ui.label("Название");
        let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
        let title = widgets::field(
            ui,
            id.with("name"),
            rect,
            &mut field.label,
            "Например, Урон",
            1.,
            false,
        );
        if fresh {
            title.request_focus();
        }
        ui.label("Ключ в игровом коде");
        let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
        widgets::field(
            ui,
            id.with("key"),
            rect,
            &mut field.key,
            "damage",
            1.,
            false,
        );
        ui.label("Тип значения");
        ui.horizontal_wrapped(|ui| {
            for (kind, name) in TYPES {
                if widgets::toggle(ui, name, field.kind == kind).clicked() {
                    field.kind = kind;
                }
            }
        });
        ui.checkbox(&mut field.required, "Обязательное поле");
        if let Some(i) = index
            && data.fields[i].key != field.key
        {
            ui.colored_label(
                AMBER,
                "Ключ изменится у всех записей. Обновите обращения к нему в игре.",
            );
        }
        let problem = draft_error(data, index, &field);
        if let Some(error) = problem
            && !fresh
            && (!field.label.is_empty() || !field.key.is_empty())
        {
            ui.colored_label(theme::ERROR, error);
        }
        widgets::divider(ui);
        ui.horizontal_wrapped(|ui| {
            let apply = ui
                .add_enabled_ui(problem.is_none(), |ui| {
                    widgets::action(
                        ui,
                        if index.is_some() {
                            "Применить"
                        } else {
                            "Добавить"
                        },
                        true,
                    )
                })
                .inner;
            if apply
                .on_disabled_hover_text(problem.unwrap_or_default())
                .clicked()
            {
                change = Some(Edit::ReplaceField(index, field.clone()));
            }
            cancel = widgets::action(ui, "Отмена", false).clicked();
            if let Some(i) = index
                && widgets::command(
                    ui,
                    Icon::Trash,
                    "Удалить поле",
                    "Удалить из всех записей · можно отменить",
                    false,
                )
                .clicked()
            {
                change = Some(Edit::RemoveField(i));
            }
        });
    });
    if closed || cancel || change.is_some() {
        ui.data_mut(|m| m.remove::<Field>(id));
        tab.popup = None;
        if let Some(change) = change {
            tab.data_edit(change);
        }
    } else {
        ui.data_mut(|m| m.insert_temp(id, field));
    }
}
