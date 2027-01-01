//! Editor preview shows complete lines while the game keeps its own timing.
use super::*;
use crate::components::icon;
use astrae_dialogue::conditions::{Catalog, Value};
use egui::{Align2, Key, Modifiers, Sense, Vec2, vec2};
use std::collections::BTreeMap;

pub(super) enum Command {
    Restart,
    Reveal(PathBuf, u32),
}

fn shortcut(ui: &Ui, key: Key) -> bool {
    !ui.ctx().text_edit_focused() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, key))
}

fn note(ui: &mut Ui, text: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
        icon::paint(ui, Icon::Alert, AMBER, r.center(), 16.);
        ui.label(RichText::new(text).color(AMBER).size(13.));
    });
}

pub(super) fn show(
    ui: &Ui,
    tab: &mut StoryTab,
    assets: &mut Assets,
    tests: &mut BTreeMap<u64, Value>,
) -> Option<Command> {
    let preview = tab.graph.preview.as_mut()?;
    if let Some(character) = &preview.character {
        let (_, closed) =
            widgets::modal(ui, ("character-preview", tab.id), &character.name, |ui| {
                ui.label(
                    RichText::new(&preview.locale.current().name)
                        .color(FOCUS)
                        .size(13.),
                );
                if !character.description.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&character.description).size(16.).color(TEXT),
                        )
                        .wrap(),
                    );
                }
                for person in &character.portraits {
                    ui.horizontal(|ui| {
                        portrait(ui, assets.images, assets.root, &person.path, 96.);
                        ui.add(
                            egui::Label::new(RichText::new(&person.label).size(15.).color(TEXT))
                                .wrap(),
                        );
                    });
                }
            });
        if closed {
            tab.graph.preview = None;
        }
        return None;
    }
    let captions = &preview.locale;
    if preview.player.phase() == DialoguePhase::Typing {
        preview.player.apply(DialogueAction::Advance, &mut vec![]);
    }
    let (title, end) = preview
        .current_source()
        .unwrap_or((tab.content.title(), false));
    let title = title.to_owned();
    let state = &preview.player;
    let source = state.current_line().and_then(|line| line.source.as_ref());
    let tight = widgets::modal_bounds(ui).height() < 400.;
    let mut action = None;
    let mut reveal = None;
    let (restart, closed) = widgets::modal_header(
        ui,
        ("story-preview", tab.id),
        |ui| {
            let target = source.map(|(_, id)| format!("К ноде #{id}"));
            let space = target
                .as_ref()
                .map_or(0., |s| widgets::width(ui, s, 13.) + 30.);
            let (r, _) = ui.allocate_exact_size(
                vec2((ui.available_width() - space - 38.).max(50.), 30.),
                Sense::hover(),
            );
            icon::paint(ui, Icon::Play, FOCUS, r.left_center() + vec2(9., 0.), 16.);
            widgets::clipped_font(
                ui,
                r.with_min_x(r.left() + 25.),
                &title,
                widgets::strong(17.),
                TEXT,
            );
            if let (Some(label), Some((path, id))) = (target, source)
                && widgets::command(
                    ui,
                    Icon::Branch,
                    &label,
                    "Закрыть предпросмотр и показать ноду",
                    false,
                )
                .clicked()
            {
                reveal = Some(Command::Reveal(path.into(), *id));
            }
        },
        |ui| {
            if let Some(issue) = &preview.issue {
                note(ui, issue);
            } else if let Some(line) = state.current_line() {
                ui.horizontal_top(|ui| {
                    if let Some(path) = state
                        .current_character()
                        .and_then(|c| c.portrait.as_deref())
                    {
                        portrait(
                            ui,
                            assets.images,
                            assets.root,
                            path,
                            if tight { 44. } else { 72. },
                        );
                        ui.add_space(if tight { 0. } else { 4. });
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        if end {
                            ui.label(
                                RichText::new(
                                    captions.ui("dialogue.finished", "Разговор завершён"),
                                )
                                .font(widgets::strong(15.))
                                .color(OK),
                            );
                        } else if !line.speaker.is_empty() {
                            ui.label(
                                RichText::new(&line.speaker)
                                    .font(widgets::strong(15.))
                                    .color(FOCUS),
                            );
                        }
                        if !line.text.is_empty() {
                            ui.add(
                                egui::Label::new(formatted(
                                    &line.text,
                                    &line.text_format,
                                    &line.text_spans,
                                    1.,
                                    usize::MAX,
                                ))
                                .wrap(),
                            );
                        } else if !end {
                            ui.label(
                                RichText::new("Текст реплики не задан")
                                    .size(13.)
                                    .color(MUTED),
                            );
                        }
                    });
                });
                if state.phase() == DialoguePhase::Choices {
                    let digits = [
                        Key::Num1,
                        Key::Num2,
                        Key::Num3,
                        Key::Num4,
                        Key::Num5,
                        Key::Num6,
                        Key::Num7,
                        Key::Num8,
                        Key::Num9,
                    ];
                    // Number keys follow the original rows, while the player
                    // indexes only those choices whose conditions passed.
                    let mut visible = state.choices().into_iter().enumerate().peekable();
                    for (index, choice) in line.choices.iter().enumerate() {
                        let Some((i, _)) = visible.next_if(|(_, item)| std::ptr::eq(*item, choice))
                        else {
                            continue;
                        };
                        if choice.next_id.is_empty() {
                            note(
                                ui,
                                &format!("{}. {} · переход не задан", index + 1, choice.text),
                            );
                        } else if answer(ui, Some(index), &choice.text, tight)
                            || digits.get(index).is_some_and(|&key| shortcut(ui, key))
                        {
                            action = Some(DialogueAction::Choose(i));
                        }
                    }
                } else if !end {
                    if !line.choices.is_empty() {
                        note(
                            ui,
                            "Условия скрыли все варианты ответа. Проверьте тестовые значения.",
                        );
                    } else if line.next_id.is_empty() {
                        note(ui, "Подключите выход к следующей ноде");
                    } else if answer(ui, None, state.continue_caption(), tight)
                        || ui.memory(|m| m.focused().is_none())
                            && (shortcut(ui, Key::Space) || shortcut(ui, Key::Enter))
                    {
                        action = Some(DialogueAction::Advance);
                    }
                }
            } else {
                ui.label(
                    RichText::new(captions.ui("dialogue.finished", "Разговор завершён"))
                        .font(widgets::strong(16.))
                        .color(OK),
                );
            }
            widgets::divider(ui);
            let history = state.history();
            let key = ui.scope_id().with("preview-drawer");
            let mut open = ui.data(|d| d.get_temp::<u8>(key)).unwrap_or_default();
            let mut restart = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                if !assets.catalog.variables.is_empty() {
                    let sign = if open == 1 { "−" } else { "+" };
                    let title = if tests.is_empty() {
                        format!("{sign} Тестовые значения")
                    } else {
                        format!("{sign} Тестовые значения · {}", tests.len())
                    };
                    if widgets::toggle(ui, &title, open == 1).clicked() {
                        open = if open == 1 { 0 } else { 1 };
                    }
                }
                if !history.is_empty()
                    && widgets::toggle(ui, &format!("История · {}", history.len()), open == 2)
                        .clicked()
                {
                    open = if open == 2 { 0 } else { 2 };
                }
                let valid = preview
                    .test_inputs
                    .values()
                    .all(|s| s.trim().parse::<i64>().is_ok());
                restart = ui
                    .add_enabled_ui(valid, |ui| {
                        widgets::command(
                            ui,
                            Icon::Refresh,
                            "Начать заново",
                            "Применить тестовые значения и начать сначала",
                            false,
                        )
                        .on_disabled_hover_text("Исправьте числа в тестовых значениях")
                        .clicked()
                    })
                    .inner;
            });
            ui.data_mut(|d| d.insert_temp(key, open));
            if open == 1 && !assets.catalog.variables.is_empty() {
                test_values(ui, assets.catalog, tests, &mut preview.test_inputs);
            } else if open == 2 {
                for entry in history {
                    let speaker = &entry.speaker;
                    if !speaker.is_empty() {
                        ui.label(
                            RichText::new(speaker)
                                .font(widgets::strong(12.))
                                .color(if entry.player { BLUE } else { FOCUS }),
                        );
                    }
                    let message: String =
                        text::styled_runs(&entry.text, &Default::default(), &[], usize::MAX)
                            .into_iter()
                            .map(|(text, _)| text)
                            .collect();
                    ui.label(RichText::new(message).size(14.).color(TEXT));
                }
            }
            restart
        },
    );
    if let Some(action) = action {
        preview.player.apply(action, &mut vec![]);
        ui.ctx().request_repaint();
    }
    if closed || reveal.is_some() || restart {
        tab.graph.preview = None;
        ui.ctx().request_repaint();
    }
    if closed {
        None
    } else {
        reveal.or_else(|| restart.then_some(Command::Restart))
    }
}

fn test_values(
    ui: &mut Ui,
    catalog: &Catalog,
    tests: &mut BTreeMap<u64, Value>,
    inputs: &mut BTreeMap<u64, String>,
) {
    ui.label(
        RichText::new("Начните диалог заново, чтобы применить значения.")
            .size(12.)
            .color(MUTED),
    );
    egui::ScrollArea::vertical()
        .id_salt("test-variables")
        .max_height(210.)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8., 6.);
            for (&id, var) in &catalog.variables {
                let mut value = tests.get(&id).copied().unwrap_or(var.default);
                let mut changed = false;
                let mut valid = true;
                ui.push_id(id, |ui| {
                    ui.horizontal(|ui| {
                        let (name, r) = ui.allocate_exact_size(
                            vec2((ui.available_width() - 124.).max(32.), 36.),
                            Sense::hover(),
                        );
                        match value {
                            Value::Flag(b) => {
                                let (rect, r) =
                                    ui.allocate_exact_size(vec2(116., 34.), Sense::click());
                                let color = widgets::selection(ui, &r, b, 1.);
                                let at = rect.left_center() + vec2(22., 0.);
                                if b {
                                    icon::paint(ui, Icon::Checked, color, at, 16.);
                                } else {
                                    ui.painter().rect_stroke(
                                        Rect::from_center_size(at, Vec2::splat(13.)),
                                        2.,
                                        Stroke::new(1.0_f32, MUTED),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                widgets::label(
                                    ui,
                                    at + vec2(18., 0.),
                                    Align2::LEFT_CENTER,
                                    value.label(),
                                    13.,
                                    color,
                                );
                                r.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::CheckBox,
                                        r.enabled(),
                                        b,
                                        &var.name,
                                    )
                                });
                                if r.clicked() {
                                    value = Value::Flag(!b);
                                    changed = true;
                                }
                            }
                            Value::Number(n) => {
                                let input = inputs.entry(id).or_insert_with(|| n.to_string());
                                let rect = ui.allocate_space(vec2(116., 36.)).1;
                                let field =
                                    widgets::integer(ui, ui.scope_id().with("number"), rect, input);
                                if let Ok(number) = input.trim().parse() {
                                    value = Value::Number(number);
                                    changed = field.changed();
                                } else {
                                    valid = false;
                                }
                            }
                        }
                        let label = if !valid {
                            Some("Введите целое число".to_owned())
                        } else if value != var.default {
                            Some(format!("Изменено · по умолчанию {}", var.default.label()))
                        } else {
                            None
                        };
                        let title = if let Some(label) = label {
                            widgets::clipped(
                                ui,
                                name.with_min_y(name.center().y),
                                &label,
                                12.,
                                if valid { FOCUS } else { AMBER },
                            );
                            name.with_max_y(name.center().y)
                        } else {
                            name
                        };
                        widgets::clipped(ui, title, &var.name, 13., TEXT);
                        r.on_hover_text(&var.name);
                    });
                });
                if changed {
                    if value == var.default {
                        tests.remove(&id);
                    } else {
                        tests.insert(id, value);
                    }
                }
            }
        });
    if widgets::action(ui, "Сбросить тестовые значения", false).clicked() {
        tests.clear();
        inputs.clear();
    }
}

fn answer(ui: &mut Ui, number: Option<usize>, title: &str, tight: bool) -> bool {
    let width = ui.available_width();
    let left = if number.is_some() { 46. } else { 14. };
    let text = if title.trim().is_empty() {
        "Ответ без текста"
    } else {
        title
    };
    let galley = ui.painter().layout(
        text.to_owned(),
        egui::FontId::proportional(14.),
        TEXT,
        (width - left - 42.).max(24.),
    );
    let padding = if tight { 16. } else { 28. };
    let (rect, r) = ui.allocate_exact_size(
        vec2(width, (galley.size().y + padding).max(padding + 20.)),
        Sense::click(),
    );
    if let Some(index) = number {
        crate::mcp::inspect::response(ui, format_args!("preview.answer.{index}"), "answer", &r);
    } else {
        crate::mcp::inspect::response(ui, "preview.advance", "button", &r);
    }
    let hot = r.hovered() || theme::keyboard_focused(ui, &r);
    ui.painter().rect(
        rect,
        9.,
        WELL,
        Stroke::new(
            1.0_f32,
            if hot {
                FOCUS
            } else {
                widgets::accent(FOCUS, 0.18)
            },
        ),
        egui::StrokeKind::Inside,
    );
    widgets::plate(ui, &r, 9., false);
    if let Some(i) = number {
        let at = rect.left_center() + vec2(23., 0.);
        ui.painter().rect_filled(
            Rect::from_center_size(at, Vec2::splat(24.)),
            5.,
            theme::ACTIVE,
        );
        widgets::label(ui, at, Align2::CENTER_CENTER, i + 1, 13., FOCUS);
    }
    icon::paint(
        ui,
        Icon::Forward,
        if hot { FOCUS } else { MUTED },
        rect.right_center() - vec2(19., 0.),
        16.,
    );
    ui.painter().galley(
        rect.left_center() + vec2(left, -galley.size().y * 0.5),
        galley,
        TEXT,
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), text));
    r.clicked()
}
