//! Drive actual graph controls through egui, including intermediate frames.
use super::*;
use astrae_dialogue::{
    Character, Portrait,
    conditions::{Catalog, Operator, Rule, Value, Variable},
};
use egui::{
    Context, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2,
};

struct Canvas {
    editor: Editor,
    ctx: Context,
    size: egui::Vec2,
    time: f64,
    toolbar: bool,
    _project: tempfile::TempDir,
}
impl Canvas {
    fn new() -> Self {
        let (temp, _) = project();
        let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
        editor.create_story(false).unwrap();
        editor
            .stories
            .current_mut()
            .unwrap()
            .add(NodeKind::Line, None);
        let ctx = Context::default();
        // Canvas::key simulates winit on Windows, including Ctrl+End.
        ctx.set_os(egui::os::OperatingSystem::Windows);
        crate::theme::style(&ctx);
        Self {
            editor,
            ctx,
            size: vec2(1280., 814.),
            time: 0.,
            toolbar: false,
            _project: temp,
        }
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.075;
        crate::checks::ui_frame(
            &self.ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                predicted_dt: 0.075,
                events,
                ..Default::default()
            },
            |ui| {
                if self.toolbar {
                    egui::Panel::top("tools")
                        .frame(egui::Frame::NONE)
                        .show_separator_line(false)
                        .exact_size(50.)
                        .show(ui, |ui| {
                            crate::ui::story_toolbar(ui, ui.max_rect().top(), &mut self.editor)
                        });
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| crate::ui::story_canvas(ui, &mut self.editor));
                } else {
                    crate::ui::story_canvas(ui, &mut self.editor);
                }
            },
        )
    }
    fn settle(&mut self) -> FullOutput {
        for _ in 0..8 {
            self.frame(vec![]);
        }
        self.frame(vec![])
    }
    fn pointer(&mut self, pos: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    fn click_at(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        self.pointer(pos, true);
        self.pointer(pos, false);
    }
    fn click(&mut self, text: &str) {
        let pos = label(&self.settle(), text);
        self.click_at(pos);
    }
    fn key(&mut self, key: Key, mut modifiers: Modifiers) {
        // Match winit on Windows. TextEdit uses the platform command flag.
        modifiers.command = modifiers.ctrl;
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }
    fn type_text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.into())]);
    }
    fn scroll_number(&mut self, text: &str, steps: f32) {
        let pos = label(&self.settle(), text);
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0., steps),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        }]);
    }
    fn line_mut(&mut self) -> &mut astrae_dialogue::DialogueNode {
        let Content::Dialogue(doc) = &mut self.editor.stories.current_mut().unwrap().content else {
            unreachable!()
        };
        doc.node_mut(1).unwrap()
    }
    fn line(&self) -> &astrae_dialogue::DialogueNode {
        let Content::Dialogue(d) = &self.editor.stories.current().unwrap().content else {
            unreachable!()
        };
        d.node(1).unwrap()
    }
}
fn label(out: &FullOutput, title: &str) -> Pos2 {
    let mut seen = vec![];
    // The preview can have a button with the same text as a disabled
    // card underneath it. Pick the frontmost visible match.
    for shape in out.shapes.iter().rev() {
        if let Shape::Text(t) = &shape.shape {
            seen.push(t.galley.text());
            let point = t.pos + t.galley.rect.center().to_vec2();
            if t.galley.text() == title && shape.clip_rect.contains(point) {
                return point;
            }
        }
    }
    panic!("Missing or clipped {title:?}: {seen:?}");
}

#[test]
fn dataset_ui_edits_abilities_picks_an_icon_and_adds_a_numeric_field() {
    use astrae_assets::dataset::{Dataset, Kind};
    let mut ui = Canvas::new();
    ui.toolbar = true;
    image::RgbaImage::new(6, 6)
        .save(ui.editor.root.join("models/shield.png"))
        .unwrap();
    ui.editor.refresh().unwrap();
    ui.editor
        .create_story_in("".into(), crate::documents::DocumentKind::Dataset)
        .unwrap();
    let path = ui.editor.stories.current().unwrap().path.clone();
    ui.click("Шаблон «Способности»");
    // Pick the input rather than the matching entry in the sidebar.
    let id = label(&ui.settle(), "ID");
    ui.click_at(id + vec2(34., 34.));
    ui.key(Key::A, Modifiers::CTRL);
    ui.type_text("shield");
    ui.click("Название");
    ui.type_text("Ледяной щит");
    ui.click("Выбрать");
    label(&ui.settle(), "Выбрать изображение");
    ui.type_text("shield");
    ui.key(Key::Enter, Modifiers::NONE);
    ui.click("Поля");
    ui.size.y = 625.;
    ui.click("Добавить поле");
    label(&ui.settle(), "Новое поле");
    ui.type_text("Длительность");
    ui.click("damage");
    ui.type_text("duration");
    ui.click("Дробное число");
    ui.click("Добавить");
    label(&ui.settle(), "Длительность");
    ui.size.y = 814.;
    ui.click("Просмотр");
    label(&ui.settle(), "Ледяной щит");
    label(&ui.settle(), "Длительность");
    ui.click("Сохранить");
    let data = Dataset::read(&ui.editor.root, &path).unwrap();
    let row = data.record("shield").unwrap();
    assert_eq!(row.text("name"), Some("Ледяной щит"));
    assert_eq!(row.text("icon"), Some("models/shield.png"));
    assert_eq!(row.values["duration"], serde_json::json!(0));
    assert_eq!(data.fields.last().unwrap().kind, Kind::Number);
    ui.key(Key::F, Modifiers::CTRL);
    ui.type_text("огонь");
    label(&ui.settle(), "Записей не найдено");
    assert!(!ui.editor.stories.current().unwrap().dirty());
}

#[test]
fn dataset_search_arrows_and_preview_stay_in_their_own_tab() {
    use crate::documents::DocumentKind::Dataset;
    use crate::editor::narrative::dataset::{Edit, Mode};
    let mut ui = Canvas::new();
    ui.toolbar = true;
    ui.editor.create_story_in("".into(), Dataset).unwrap();
    let tab = ui.editor.stories.current_mut().unwrap();
    let (id, path) = (tab.id, tab.path.clone());
    for title in ["Лёд", "Молния", "Ледяная стена"] {
        tab.data_edit(Edit::Add);
        let Content::Dataset(data) = &mut tab.content else {
            panic!()
        };
        data.records
            .last_mut()
            .unwrap()
            .set("name", serde_json::json!(title));
    }
    ui.editor.save_story(id).unwrap();
    ui.settle();
    ui.key(Key::F, Modifiers::CTRL);
    ui.type_text("лед");
    ui.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(ui.editor.stories.current().unwrap().selected, 0);
    ui.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(ui.editor.stories.current().unwrap().selected, 2);
    ui.editor.preview_story().unwrap();
    ui.editor.create_story_in("".into(), Dataset).unwrap();
    ui.settle();
    let second = ui.editor.stories.current().unwrap();
    assert!(second.data.query.is_empty() && second.data.mode == Mode::Record);
    ui.editor.open(path).unwrap();
    let first = ui.editor.stories.current().unwrap();
    assert_eq!(first.selected, 2);
    assert_eq!(first.data.query, "лед");
    assert!(first.data.mode == Mode::Preview && !first.dirty());
}

#[test]
fn graph_search_matches_russian_answers_and_only_moves_the_view() {
    let mut ui = Canvas::new();
    ui.toolbar = true;
    ui.line_mut().add_answer();
    ui.line_mut().choices[0].text = "Ёжик в туманности".into();
    let tab = ui.editor.stories.current_mut().unwrap();
    tab.selected = 0;
    let before = tab.content.clone();
    tab.graph.zoom = 0.48;
    tab.graph.fitted_size = None;
    ui.settle();
    ui.key(Key::F, Modifiers::CTRL);
    label(&ui.settle(), "Поиск по графу");
    ui.type_text("туман ЕЖИК");
    label(&ui.settle(), "Ответ 1  ·  Ёжик в туманности");
    ui.key(Key::Enter, Modifiers::NONE);
    let graph = ui.settle();
    let tab = ui.editor.stories.current().unwrap();
    assert_eq!(tab.content, before);
    assert!(tab.popup.is_none() && tab.graph.zoom >= 1.);
    assert_eq!(tab.selected, 1);
    label(&graph, "РЕПЛИКА #1");
    ui.click("Поиск");
    ui.type_text("#0");
    ui.key(Key::Enter, Modifiers::NONE);
    ui.settle();
    let tab = ui.editor.stories.current().unwrap();
    assert_eq!(tab.selected, 0);
    assert_eq!(tab.content, before);
}

#[test]
fn issues_and_target_picker_share_navigation_and_only_linking_changes_content() {
    let mut ui = Canvas::new();
    let tab = ui.editor.stories.current_mut().unwrap();
    let Content::Dialogue(doc) = &mut tab.content else {
        unreachable!()
    };
    let dest = doc.add(NodeKind::End, 1);
    assert_eq!(dest, 2);
    doc.node_mut(1).unwrap().set_output(0, None);
    let problems = doc.node_warnings();
    assert_eq!(
        problems.iter().map(|v| v.node).collect::<Vec<_>>(),
        vec![1, 2]
    );
    let before = tab.content.clone();
    ui.click(&format!("{}  ·  ещё 1", problems[0]));
    label(&ui.settle(), "Замечания к графу");
    ui.key(Key::ArrowDown, Modifiers::NONE);
    ui.key(Key::Enter, Modifiers::NONE);
    ui.settle();
    let tab = ui.editor.stories.current_mut().unwrap();
    assert_eq!(tab.content, before);
    assert_eq!(tab.selected, 2);
    tab.graph.link = Some((1, 0));
    ui.size = vec2(493., 310.);
    let hint = ui.settle();
    for title in ["+ Реплика", "+ Конец", "Список нод", "Другой диалог"]
    {
        label(&hint, title);
    }
    ui.click("Список нод");
    label(&ui.settle(), "Выберите ноду для перехода");
    ui.type_text("#2");
    ui.key(Key::Enter, Modifiers::NONE);
    ui.settle();
    assert_eq!(ui.line().output_target(0), Some(2));
    let tab = ui.editor.stories.current_mut().unwrap();
    assert!(tab.graph.link.is_none() && tab.popup.is_none());
    tab.history(false);
    assert_eq!(tab.content, before);
}

#[test]
fn compact_toolbar_and_full_cards_work_without_horizontal_scrolling() {
    let mut ui = Canvas::new();
    ui.toolbar = true;
    for width in [493., 624., 664., 724., 873., 874., 900., 1124., 1320.] {
        ui.size = vec2(width, 420.);
        let output = ui.settle();
        let save = label(&output, "Сохранить");
        assert!(
            save.x < width - 34. && save.y < 45.,
            "save outside {width} at {save:?}"
        );
        if width >= 624. {
            label(&output, "Проверить");
        }
        if width >= 664. {
            label(&output, "Переменные");
        }
        if width >= 724. {
            label(&output, "Поиск");
        }
        label(
            &output,
            if width >= 874. {
                "+ Другой диалог"
            } else {
                "Добавить"
            },
        );
    }
    ui.size = vec2(493., 254.);
    ui.click("Добавить");
    let menu = ui.settle();
    let end = label(&menu, "Конец");
    ui.click_at(end);
    // Fitting the graph preserves the controls of a newly created card.
    label(&ui.settle(), "ЗАВЕРШЕНИЕ #2");
    ui.editor.stories.current_mut().unwrap().graph.fitted_size = Some(egui::Vec2::ZERO);
    let graph = ui.settle();
    label(&graph, "Подпись завершения");
    let card = label(&graph, "ЗАВЕРШЕНИЕ #2");
    ui.click_at(card);
    ui.click_at(card);
    label(&ui.settle(), "ЗАВЕРШЕНИЕ #2");
    let tab = ui.editor.stories.current().unwrap();
    assert_eq!(tab.selected, 2);
    assert!(tab.graph.zoom >= 1.);
}

#[test]
fn zooming_out_keeps_inline_editing_and_answer_buttons_live() {
    let mut ui = Canvas::new();
    ui.toolbar = true;
    ui.size = vec2(900., 640.);
    ui.line_mut().text = "Сигнал".into();
    let Content::Dialogue(doc) = &mut ui.editor.stories.current_mut().unwrap().content else {
        unreachable!()
    };
    doc.add(NodeKind::End, 1);
    let graph = ui.settle();
    label(&graph, "62%");
    label(&graph, "Выбрать персонажа");
    label(&graph, "Текст реплики");
    label(&graph, "Условие");
    ui.click_at(label(&graph, "Сигнал"));
    ui.key(Key::End, Modifiers::NONE);
    ui.type_text(" принят");
    assert_eq!(ui.line().text, "Сигнал принят");

    // Change scale across both former cutoffs with the caret still in the line.
    for zoom in [0.75, 0.62, 0.05, 0.25] {
        ui.editor
            .stories
            .current_mut()
            .unwrap()
            .zoom_at(ui.size * 0.5, zoom);
        ui.settle();
        assert!(ui.ctx.text_edit_focused());
    }
    ui.type_text("!");
    assert_eq!(ui.line().text, "Сигнал принят!");
    ui.click("+ Вариант ответа");
    let graph = ui.settle();
    label(&graph, "01");
    assert_eq!(ui.line().answers().len(), 1);
    assert_eq!(ui.editor.stories.current().unwrap().graph.zoom, 0.25);
}

#[test]
fn inline_continuation_is_one_undo_and_following_an_existing_link_is_view_only() {
    let mut ui = Canvas::new();
    let before = ui.editor.stories.current().unwrap().content.clone();
    ui.click("Продолжение");
    ui.settle();
    assert_eq!(ui.line().output_target(0), Some(2));
    let after = ui.editor.stories.current().unwrap().content.clone();
    ui.click("К ноде #2");
    ui.settle();
    let tab = ui.editor.stories.current_mut().unwrap();
    assert_eq!(tab.selected, 2);
    assert_eq!(tab.content, after);
    tab.history(false);
    assert_eq!(tab.content, before);
}

#[test]
fn answer_reorder_menu_moves_the_entire_choice_and_has_one_undo() {
    let mut ui = Canvas::new();
    let n = ui.line_mut();
    n.add_answer();
    n.add_answer();
    n.choices[0].text = "Первая ветка".into();
    n.choices[0].condition.rules.push(Rule {
        variable: 1,
        operator: Operator::Eq,
        value: Value::Flag(true),
    });
    n.set_output(0, Some(1));
    let before = n.clone();
    let graph = ui.settle();
    let zoom = ui.editor.stories.current().unwrap().graph.zoom;
    ui.click_at(label(&graph, "01") - vec2(20. * zoom, 0.));
    ui.click("Переместить ниже");
    ui.settle();
    assert_eq!(ui.line().choices[1], before.choices[0]);
    ui.editor.stories.current_mut().unwrap().history(false);
    assert_eq!(ui.line(), &before);
}

#[test]
fn preview_shortcuts_keep_original_choice_numbers_and_reveal_the_source() {
    let mut ui = Canvas::new();
    ui.editor.stories.catalog = Catalog {
        next_id: 3,
        variables: [
            (
                1,
                Variable {
                    name: "Доступ".into(),
                    default: Value::Flag(false),
                },
            ),
            (
                2,
                Variable {
                    name: "Число".into(),
                    default: Value::Number(17),
                },
            ),
        ]
        .into(),
    };
    ui.editor.stories.catalog.save(&ui.editor.root).unwrap();
    let tab = ui.editor.stories.current_mut().unwrap();
    let Content::Dialogue(doc) = &mut tab.content else {
        unreachable!()
    };
    let line = doc.node_mut(1).unwrap();
    line.text = "Дверь закрыта".into();
    line.add_answer();
    line.add_answer();
    line.choices[0].text = "Открыть дверь".into();
    line.choices[0].condition.rules.push(Rule {
        variable: 1,
        operator: Operator::Eq,
        value: Value::Flag(true),
    });
    line.choices[1].text = "Вернуться".into();
    for i in 0..2 {
        let dest = doc.add(NodeKind::End, 1);
        doc.node_mut(dest).unwrap().text = format!("Финал {i}");
        doc.node_mut(1).unwrap().set_output(i, Some(dest));
    }
    let before = tab.content.clone();
    ui.editor.preview_story().unwrap();
    let preview = ui.settle();
    label(&preview, "2");
    ui.key(Key::Num1, Modifiers::NONE);
    label(&ui.settle(), "К ноде #1");
    ui.click("+ Тестовые значения");
    ui.click("17");
    ui.key(Key::Num2, Modifiers::NONE);
    ui.type_text("2");
    assert!(
        ui.editor
            .stories
            .current()
            .unwrap()
            .graph
            .preview
            .as_ref()
            .unwrap()
            .player
            .current_line()
            .unwrap()
            .text
            == "Дверь закрыта"
    );
    ui.click("Сбросить тестовые значения");
    ui.key(Key::Num2, Modifiers::NONE);
    let end = ui.settle();
    label(&end, "Финал 1");
    label(&end, "Разговор завершён");
    ui.click("К ноде #3");
    ui.settle();
    let tab = ui.editor.stories.current().unwrap();
    assert!(tab.graph.preview.is_none());
    assert_eq!(tab.selected, 3);
    assert_eq!(tab.content, before);
}

#[test]
fn formatted_line_uses_visible_offsets_in_card_and_editor() {
    let mut ui = Canvas::new();
    let raw = "Наш [b]позывной[/b] — [color=#efbe7d]завтра[/color].";
    let plain = "Наш позывной — завтра.";
    ui.line_mut().text = raw.into();
    let stored = ui.line().clone();
    let check =
        |out: &FullOutput| {
            let mut found = false;
            for item in &out.shapes {
                let Shape::Text(t) = &item.shape else {
                    continue;
                };
                assert!(!t.galley.text().contains("[color="));
                if t.galley.text() == plain {
                    found = true;
                    let sections = &t.galley.job.sections;
                    assert!(sections.iter().any(|s| &plain
                        [s.byte_range.start.0..s.byte_range.end.0]
                        == "завтра"
                        && s.format.color == egui::Color32::from_rgb(239, 190, 125)));
                    assert!(sections.iter().any(|s| &plain
                        [s.byte_range.start.0..s.byte_range.end.0]
                        == "позывной"
                        && s.format.font_id.family
                            == egui::FontFamily::Name("NarrativeBold".into())));
                }
            }
            assert!(found);
        };
    let card = ui.settle();
    check(&card);
    ui.click("Редактор");
    check(&ui.settle());
    let session = ui
        .editor
        .stories
        .current()
        .unwrap()
        .graph
        .text_edit
        .as_ref()
        .unwrap();
    assert_eq!(session.draft.text, plain);
    assert!(!session.dirty());
    ui.key(Key::Escape, Modifiers::NONE);
    assert_eq!(ui.line(), &stored);
    let card = ui.settle();
    ui.click_at(label(&card, plain));
    ui.key(Key::End, Modifiers::CTRL);
    ui.type_text(" Точно.");
    assert_eq!(ui.line().text, format!("{plain} Точно."));
    assert!(
        ui.line()
            .text_spans
            .iter()
            .any(|s| &ui.line().text[s.start..s.end] == "завтра"
                && s.format.color == Some([239, 190, 125]))
    );
}

#[test]
fn wheel_and_drag_adjust_font_size_without_moving_the_graph() {
    let mut ui = Canvas::new();
    ui.line_mut().text = "Астра".into();
    ui.click("Редактор");
    ui.click("Выделить всё");
    let zoom = ui.editor.stories.current().unwrap().graph.zoom;
    let at = label(&ui.settle(), "17");
    ui.frame(vec![Event::PointerMoved(at)]);
    let scroll = |y| Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0., y),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    ui.frame(vec![scroll(1.)]);
    label(&ui.settle(), "18");
    ui.frame(vec![scroll(-2.)]);
    label(&ui.settle(), "16");
    ui.pointer(at, true);
    ui.frame(vec![Event::PointerMoved(at + vec2(60., 0.))]);
    label(&ui.settle(), "26");
    let left = at - vec2(12., 0.);
    ui.frame(vec![Event::PointerMoved(left)]);
    ui.pointer(left, false);
    label(&ui.settle(), "14");
    ui.key(Key::Enter, Modifiers::CTRL);
    assert_eq!(ui.line().text_spans[0].format.font_size, 14.);
    assert_eq!(ui.editor.stories.current().unwrap().graph.zoom, zoom);
}

#[test]
fn font_size_field_replaces_the_value_and_returns_focus_to_the_line() {
    let mut ui = Canvas::new();
    ui.line_mut().text = "Астра".into();
    ui.click("Редактор");
    ui.click("Выделить всё");
    ui.click("17");
    ui.type_text("24");
    ui.key(Key::Enter, Modifiers::NONE);
    ui.key(Key::End, Modifiers::CTRL);
    ui.click("24");
    ui.type_text("18");
    ui.key(Key::Enter, Modifiers::NONE);
    ui.type_text("!");
    ui.key(Key::Enter, Modifiers::CTRL);
    let line = ui.line();
    assert_eq!(line.text, "Астра!");
    assert_eq!(line.text_spans[0].format.font_size, 24.);
    assert_eq!(line.text_spans[1].format.font_size, 18.);
}

#[test]
fn formatting_the_caret_only_styles_new_typing() {
    let mut ui = Canvas::new();
    ui.line_mut().text = "Позывной ".into();
    ui.click("Редактор");
    ui.settle();
    ui.key(Key::B, Modifiers::CTRL);
    ui.type_text("Астра");
    ui.key(Key::B, Modifiers::CTRL);
    ui.type_text("!");
    ui.key(Key::Enter, Modifiers::CTRL);
    let n = ui.line();
    assert_eq!(n.text, "Позывной Астра!");
    assert_eq!(n.text_spans.len(), 1);
    let bold = &n.text_spans[0];
    assert_eq!(&n.text[bold.start..bold.end], "Астра");
    assert!(bold.format.bold);
}

#[test]
fn search_highlights_across_styles_and_paste_restores_the_visible_caret() {
    let mut ui = Canvas::new();
    ui.line_mut().text = "Сиг[b]нал[/b]. Сигнал.".into();
    ui.click("Редактор");
    ui.settle();
    ui.key(Key::F, Modifiers::CTRL);
    ui.type_text("сигнал");
    let frame = ui.settle();
    let value = "Сигнал. Сигнал.";
    let styled = frame
        .shapes
        .iter()
        .rev()
        .find_map(|shape| match &shape.shape {
            Shape::Text(t) if t.galley.text() == value => Some(&t.galley.job.sections),
            _ => None,
        })
        .unwrap();
    let hits: String = styled
        .iter()
        .filter(|s| s.format.background != egui::Color32::TRANSPARENT)
        .map(|s| &value[s.byte_range.start.0..s.byte_range.end.0])
        .collect();
    assert_eq!(hits, "СигналСигнал");
    ui.key(Key::Escape, Modifiers::NONE);
    ui.key(Key::End, Modifiers::CTRL);
    ui.frame(vec![Event::Paste(" [color=#efbe7d]Астра[/color]".into())]);
    ui.settle();
    ui.type_text("!");
    ui.key(Key::Enter, Modifiers::CTRL);
    let node = ui.line();
    assert_eq!(node.text, "Сигнал. Сигнал. Астра!");
    assert_eq!(node.text_spans[1].format.color, Some([239, 190, 125]));
    assert_eq!(
        &node.text[node.text_spans[0].start..node.text_spans[0].end],
        "нал"
    );
}

#[test]
fn compact_text_draft_survives_cancel_and_has_local_search_and_history() {
    let mut ui = Canvas::new();
    ui.line_mut().text = "Сигнал. Сигнал.".into();
    let original = ui.line().clone();
    ui.click("Редактор");
    ui.size = vec2(493., 254.);
    label(&ui.settle(), "Применить · Ctrl+Enter");
    ui.key(Key::F, Modifiers::CTRL);
    ui.settle();
    ui.type_text("СИгнал");
    let found = ui.settle();
    label(&found, "Всего 2");
    ui.key(Key::Enter, Modifiers::NONE);
    label(&ui.settle(), "1 / 2");
    ui.click("Заменить на");
    ui.type_text("Маяк");
    ui.click("Заменить все");
    assert_eq!(
        ui.editor
            .stories
            .current()
            .unwrap()
            .graph
            .text_edit
            .as_ref()
            .unwrap()
            .draft
            .text,
        "Маяк. Маяк."
    );
    ui.key(Key::Escape, Modifiers::NONE);
    ui.click("Отмена");
    label(&ui.settle(), "Применить изменения текста?");
    ui.click("К тексту");
    ui.settle();
    assert_eq!(ui.line(), &original);
    ui.key(Key::Z, Modifiers::CTRL);
    assert_eq!(
        ui.editor
            .stories
            .current()
            .unwrap()
            .graph
            .text_edit
            .as_ref()
            .unwrap()
            .draft
            .text,
        original.text
    );
    ui.key(Key::Y, Modifiers::CTRL);
    ui.key(Key::Enter, Modifiers::CTRL);
    assert_eq!(ui.line().text, "Маяк. Маяк.");
    assert!(
        ui.editor
            .stories
            .current()
            .unwrap()
            .graph
            .text_edit
            .is_none()
    );
    ui.editor.stories.current_mut().unwrap().history(false);
    assert_eq!(ui.line(), &original);
}

#[test]
fn primary_portrait_star_swaps_whole_portraits_and_undo_restores_them() {
    let mut ui = Canvas::new();
    ui.size = vec2(493., 625.);
    ui.editor.create_story(true).unwrap();
    let tab = ui.editor.stories.current_mut().unwrap();
    let Content::Character(character) = &mut tab.content else {
        unreachable!()
    };
    character.portraits = ["Радость", "Печаль"]
        .into_iter()
        .map(|name| Portrait {
            label: name.into(),
            path: format!("{name}.png"),
            uid: Some(format!("id-{name}")),
        })
        .collect();
    let original = character.clone();
    let first = ui.settle();
    assert!(!first.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if matches!(t.galley.text(), "Основной" | "Назначить" | "Сделать основным"))));
    let marks = portrait_marks(&first);
    assert_eq!(marks.len(), 2);
    // Move the first portrait right, then move it back from the second slot.
    ui.click_at(marks[1] - vec2(68., 0.));
    let moved = ui.settle();
    assert!(label(&moved, "Печаль").x < label(&moved, "Радость").x);
    ui.click_at(marks[1] + vec2(marks[1].x - marks[0].x - 101., 0.));
    ui.settle();
    assert_eq!(
        ui.editor.stories.current().unwrap().content,
        Content::Character(original.clone())
    );
    for (point, hint) in marks
        .iter()
        .zip(["Основной портрет", "Сделать основным портретом"])
    {
        ui.frame(vec![Event::PointerMoved(*point)]);
        label(&ui.settle(), hint);
    }
    ui.click_at(marks[0]);
    assert_eq!(
        ui.editor.stories.current().unwrap().content,
        Content::Character(original.clone())
    );
    ui.click_at(marks[1]);
    let changed = ui.settle();
    let mut expected = original.clone();
    expected.portraits.swap(0, 1);
    assert_eq!(
        ui.editor.stories.current().unwrap().content,
        Content::Character(expected)
    );
    assert!(label(&changed, "Печаль").x < label(&changed, "Радость").x);
    ui.editor.stories.current_mut().unwrap().history(false);
    let restored = ui.settle();
    assert_eq!(
        ui.editor.stories.current().unwrap().content,
        Content::Character(original)
    );
    assert!(label(&restored, "Радость").x < label(&restored, "Печаль").x);
}

fn has_portrait_effect(frame: &FullOutput) -> bool {
    frame.shapes.iter().any(|s| {
        matches!(&s.shape, Shape::Callback(cb)
            if (cb.rect.height() - 256.).abs() < 1. && cb.rect.width() > 200.)
    })
}

#[test]
fn first_portrait_opens_on_drop_but_replacing_it_does_not_replay_the_eclipse() {
    let mut ui = Canvas::new();
    ui.size = vec2(493., 625.);
    ui.editor.create_story(true).unwrap();
    let original = ui.editor.stories.current().unwrap().content.clone();
    let drop_image = |ui: &mut Canvas, point: Pos2, name: &str| {
        ui.frame(vec![Event::PointerMoved(point)]);
        ui.pointer(point, true);
        egui::DragAndDrop::set_payload(&ui.ctx, std::path::PathBuf::from(name));
        ui.pointer(point, false);
    };
    let preview = label(&ui.settle(), "Выбрать портрет");
    drop_image(&mut ui, preview, "Рассвет.png");
    assert!(has_portrait_effect(&ui.frame(vec![])));
    ui.editor.stories.current_mut().unwrap().history(false);
    assert!(!has_portrait_effect(&ui.frame(vec![])));
    assert_eq!(ui.editor.stories.current().unwrap().content, original);
    ui.settle();
    drop_image(&mut ui, egui::pos2(240., 430.), "Рассвет.png");
    assert!(has_portrait_effect(&ui.frame(vec![])));
    ui.settle();
    assert!(
        has_portrait_effect(&ui.frame(vec![])),
        "eclipse should still be visible after 750 ms"
    );
    ui.time += 0.10;
    let settled = ui.frame(vec![]);
    assert!(!has_portrait_effect(&settled));
    assert_eq!(portrait_marks(&settled).len(), 1);
    drop_image(&mut ui, preview, "Закат.png");
    assert!(!has_portrait_effect(&ui.frame(vec![])));
    let Content::Character(c) = &ui.editor.stories.current().unwrap().content else {
        unreachable!()
    };
    assert_eq!(c.portraits.len(), 1);
    assert_eq!(c.portraits[0].path, "Закат.png");
    assert_eq!(c.portraits[0].label, "Рассвет");
}

#[test]
fn newly_added_row_scrolls_into_view_while_the_portrait_assembles() {
    let mut ui = Canvas::new();
    ui.size = vec2(493., 460.);
    ui.editor.create_story(true).unwrap();
    let Content::Character(c) = &mut ui.editor.stories.current_mut().unwrap().content else {
        unreachable!()
    };
    c.portraits = ["День", "Ночь"]
        .map(|label| Portrait {
            path: format!("{label}.png"),
            label: label.into(),
            uid: None,
        })
        .to_vec();
    ui.settle();
    let point = egui::pos2(245., 310.);
    ui.frame(vec![Event::PointerMoved(point)]);
    ui.pointer(point, true);
    egui::DragAndDrop::set_payload(&ui.ctx, std::path::PathBuf::from("Сумерки.png"));
    ui.pointer(point, false);
    let mut visible = false;
    for _ in 0..8 {
        visible |= has_portrait_effect(&ui.frame(vec![]));
    }
    assert!(
        visible,
        "the new row must be visible before the effect ends"
    );
    label(&ui.settle(), "Сумерки");
}

#[test]
fn portrait_removal_is_immediate_and_undo_interrupts_the_animation() {
    let mut ui = Canvas::new();
    ui.size = vec2(493., 625.);
    ui.editor.create_story(true).unwrap();
    let tab = ui.editor.stories.current_mut().unwrap();
    let Content::Character(character) = &mut tab.content else {
        unreachable!()
    };
    character.portraits = ["День", "Ночь"]
        .map(|label| Portrait {
            path: format!("{label}.png"),
            uid: Some(format!("uid-{label}")),
            label: label.into(),
        })
        .to_vec();
    let original = character.clone();
    let mut remaining = original.clone();
    remaining.portraits.remove(0);
    let marks = portrait_marks(&ui.settle());
    let remove = egui::pos2(marks[1].x - 68., marks[0].y + 149.);
    ui.click_at(remove);
    assert_eq!(
        ui.editor.stories.current().unwrap().content,
        Content::Character(remaining.clone())
    );
    assert!(has_portrait_effect(&ui.frame(vec![])));
    ui.editor.stories.current_mut().unwrap().history(false);
    let restored = ui.frame(vec![]);
    assert!(!has_portrait_effect(&restored));
    assert_eq!(
        ui.editor.stories.current().unwrap().content,
        Content::Character(original)
    );
    ui.editor.stories.current_mut().unwrap().history(true);
    ui.settle();
    ui.click_at(remove);
    remaining.portraits.clear();
    assert_eq!(
        ui.editor.stories.current().unwrap().content,
        Content::Character(remaining)
    );
    assert!(has_portrait_effect(&ui.frame(vec![])));
    let empty = ui.settle();
    assert!(!has_portrait_effect(&empty));
    assert!(portrait_marks(&empty).is_empty());
}

#[test]
fn selected_star_shows_the_speaker_and_clicks_through_to_the_row() {
    let mut ui = Canvas::new();
    let story = ui.editor.stories.active.unwrap();
    ui.editor.create_story(true).unwrap();
    let tab = ui.editor.stories.current_mut().unwrap();
    let Content::Character(person) = &mut tab.content else {
        unreachable!()
    };
    person.name = "Астра".into();
    let path = tab.path.to_string_lossy().into_owned();
    ui.editor.stories.active = Some(story);
    ui.line_mut().speaker = Some(path.clone());
    let before = ui.line().clone();
    ui.click("Астра");
    let popup = ui.settle();
    label(&popup, "Добавить портрет");
    let rows = visible_picker_rows(&popup);
    assert_eq!(rows.len(), 1);
    let row = rows[0];
    let mark = row.right_center() - vec2(crate::effects::narrative::PICKER_STAR_INSET, 0.);
    ui.frame(vec![Event::PointerMoved(mark)]);
    ui.settle();
    let tip = ui.settle();
    label(&tip, "Выбранный персонаж");
    label(&tip, &path);
    ui.click_at(mark);
    assert!(ui.editor.stories.current().unwrap().popup.is_none());
    assert_eq!(*ui.line(), before);
}

#[test]
fn keyboard_portrait_selection_scrolls_the_strip_and_changes_only_the_line() {
    let mut ui = Canvas::new();
    let story = ui.editor.stories.active.unwrap();
    ui.editor.create_story(true).unwrap();
    let tab = ui.editor.stories.current_mut().unwrap();
    let path = tab.path.clone();
    let person = tab.id;
    let character = Character {
        version: 1,
        name: "Астра".into(),
        description: "Навигатор".into(),
        portraits: (0..9)
            .map(|i| Portrait {
                label: format!("Образ {i}"),
                uid: Some(format!("uid-{i}")),
                path: format!("{i}.png"),
            })
            .collect(),
    };
    tab.content = Content::Character(character.clone());
    ui.editor.stories.active = Some(story);
    ui.line_mut().speaker = Some(path.to_string_lossy().into_owned());
    ui.click("Астра");
    ui.size = vec2(493., 254.);
    let popup = ui.settle();
    label(&popup, "Портрет");
    label(&popup, "Астра");
    assert!(
        popup
            .shapes
            .iter()
            .all(|s| !matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Текущий"))
    );
    ui.key(Key::ArrowLeft, Modifiers::NONE);
    label(&ui.settle(), "Образ 8");
    ui.key(Key::Enter, Modifiers::NONE);
    assert_eq!(ui.line().portrait, 8);
    ui.editor.stories.current_mut().unwrap().history(false);
    assert_eq!(ui.line().portrait, 0);
    assert_eq!(
        ui.editor.stories.get(person).unwrap().content,
        Content::Character(character)
    );
}

#[test]
fn compact_rules_keep_apply_visible_and_reject_invalid_numbers() {
    use crate::editor::narrative::Popup;
    let mut ui = Canvas::new();
    ui.editor.stories.catalog = Catalog {
        next_id: 3,
        variables: [
            (
                1,
                Variable {
                    name: "Число".into(),
                    default: Value::Number(0),
                },
            ),
            (
                2,
                Variable {
                    name: "Ключ".into(),
                    default: Value::Flag(false),
                },
            ),
        ]
        .into(),
    };
    ui.line_mut().condition.rules = vec![
        Rule {
            variable: 1,
            operator: Operator::Ge,
            value: Value::Number(17),
        },
        Rule {
            variable: 2,
            operator: Operator::Eq,
            value: Value::Flag(false),
        },
    ];
    let before = ui.line().clone();
    ui.size = vec2(493., 254.);
    ui.editor.stories.current_mut().unwrap().popup = Some(Popup::Condition(1, None));
    ui.click("Хотя бы одно");
    ui.click("Да");
    ui.scroll_number("17", -1.);
    assert_eq!(ui.line(), &before);
    ui.click("16");
    ui.key(Key::A, Modifiers::CTRL);
    ui.type_text("-");
    label(&ui.settle(), "Введите целое число.");
    ui.click("Применить");
    assert_eq!(ui.line(), &before);
    assert!(ui.editor.stories.current().unwrap().popup.is_some());
    ui.click("-");
    ui.key(Key::A, Modifiers::CTRL);
    ui.type_text("-13");
    ui.click("Применить");
    assert_eq!(ui.line().condition.rules[0].value, Value::Number(-13));
    assert_eq!(ui.line().condition.rules[1].value, Value::Flag(true));
    assert!(ui.line().condition.any);
    ui.editor.stories.current_mut().unwrap().history(false);
    assert_eq!(ui.line(), &before);
}

#[test]
fn navigation_reveals_an_offscreen_answer_in_a_tall_card() {
    let mut ui = Canvas::new();
    ui.size = vec2(740., 410.);
    let line = ui.line_mut();
    for i in 0..16 {
        line.add_answer();
        line.set_output(i, Some(1));
    }
    line.choices[15].text = "Запасной выход".into();
    line.choices[15].condition.rules.push(Rule {
        variable: 402,
        operator: Operator::Eq,
        value: Value::Flag(true),
    });
    let before = line.clone();
    ui.settle();
    ui.key(Key::F, Modifiers::CTRL);
    ui.settle();
    ui.type_text("запасной");
    ui.key(Key::Enter, Modifiers::NONE);
    label(&ui.settle(), "Запасной выход");
    let tab = ui.editor.stories.current_mut().unwrap();
    tab.graph.fitted_size = Some(egui::Vec2::ZERO);
    let graph = ui.settle();
    let problem = label(
        &graph,
        "Реплика #1 · заново выберите переменную для ответа 16",
    );
    ui.click_at(problem);
    label(&ui.settle(), "Замечания к графу");
    ui.key(Key::Enter, Modifiers::NONE);
    label(&ui.settle(), "Запасной выход");
    assert_eq!(ui.line(), &before);
}

#[test]
fn fit_preserves_full_cards_and_double_click_focuses_the_last_header() {
    let mut ui = Canvas::new();
    ui.toolbar = true;
    let tab = ui.editor.stories.current_mut().unwrap();
    for _ in 0..11 {
        tab.add(NodeKind::Line, None);
    }
    let before = tab.content.clone();
    ui.click("Весь граф");
    let graph = ui.settle();
    let start = label(&graph, "НАЧАЛО");
    let last = label(&graph, "РЕПЛИКА #12");
    label(&graph, "Выбрать персонажа");
    label(&graph, "+ Вариант ответа");
    assert!(ui.editor.stories.current().unwrap().graph.zoom < 0.30);
    assert!(start.x > 10. && last.x < ui.size.x - 10.);
    ui.click_at(last);
    ui.click_at(last);
    let editing = ui.settle();
    label(&editing, "РЕПЛИКА #12");
    let tab = ui.editor.stories.current().unwrap();
    assert_eq!(tab.selected, 12);
    assert_eq!(tab.content, before);
    assert!(tab.graph.zoom >= 1.);
}

#[test]
fn preview_opens_the_linked_draft_at_the_actual_line_without_creating_a_tab() {
    let mut ui = Canvas::new();
    ui.line_mut().text = "Несохранённая реплика".into();
    let linked = ui.editor.stories.current_mut().unwrap();
    linked.selected = 0;
    let linked_id = linked.id;
    let path = linked.path.clone();
    let draft = linked.content.clone();

    ui.editor.create_story(false).unwrap();
    let origin = ui.editor.stories.current_mut().unwrap();
    origin.graph.link = Some((0, 0));
    origin.add(NodeKind::Jump, None);
    let Content::Dialogue(doc) = &mut origin.content else {
        unreachable!()
    };
    doc.nodes[1].dialogue = Some(path.to_string_lossy().replace('\\', "/"));
    let before = origin.content.clone();

    ui.editor.preview_story().unwrap();
    label(&ui.settle(), "Несохранённая реплика");
    ui.click("К ноде #1");
    ui.settle();
    let current = ui.editor.stories.current().unwrap();
    assert_eq!(current.id, linked_id);
    assert_eq!(current.selected, 1);
    assert_eq!(current.content, draft);
    assert!(current.dirty());
    assert_eq!(ui.editor.stories.tabs.len(), 2);
    assert_eq!(ui.editor.stories.tabs[1].content, before);
    assert!(
        ui.editor
            .stories
            .tabs
            .iter()
            .all(|t| t.graph.preview.is_none())
    );
}

#[test]
fn header_condition_keeps_the_comparison_visible_and_opens_the_right_node() {
    let mut ui = Canvas::new();
    let name = "Количество расшифрованных сигналов с орбитальной станции";
    ui.editor.stories.catalog.variables.insert(
        1,
        Variable {
            name: name.into(),
            default: Value::Number(0),
        },
    );
    let tab = ui.editor.stories.current_mut().unwrap();
    let Content::Dialogue(d) = &mut tab.content else {
        unreachable!()
    };
    let line = d.node_mut(1).unwrap();
    line.condition.rules.push(Rule {
        variable: 1,
        operator: Operator::Ge,
        value: Value::Number(17),
    });
    let before = line.clone();
    for zoom in [0.5, 0.62, 0.65, 1., 1.5] {
        let tab = ui.editor.stories.current_mut().unwrap();
        tab.graph.zoom = zoom;
        tab.graph.pan = vec2(40., 15.) - egui::Vec2::from(before.position) * zoom;
        tab.graph.fitted_size = None;
        let graph = ui.settle();
        let comparison = label(&graph, "≥ 17");
        let title = label(&graph, "РЕПЛИКА #1");
        assert!(title.x < label(&graph, name).x && label(&graph, name).x < comparison.x);
        for (text, elided) in [(name, true), ("≥ 17", false), ("РЕПЛИКА #1", false)] {
            assert!(graph.shapes.iter().any(|s| matches!(
                &s.shape, Shape::Text(t) if t.galley.text() == text && t.galley.elided == elided
            )));
        }
        ui.click_at(comparison);
        label(&ui.settle(), "Условие");
        assert_eq!(ui.editor.stories.current().unwrap().selected, 1);
        ui.click("×");
        label(&ui.settle(), "Без проверок условие всегда выполняется.");
        ui.key(Key::Escape, Modifiers::NONE);
        assert!(ui.editor.stories.current().unwrap().popup.is_none());
        assert_eq!(ui.line(), &before);
    }
}

#[test]
fn a_form_opened_from_a_short_library_has_room_to_grow() {
    let mut ui = Canvas::new();
    ui.editor.stories.catalog = Catalog {
        next_id: 2,
        variables: [(
            1,
            Variable {
                name: "Ключ найден".into(),
                default: Value::Flag(false),
            },
        )]
        .into(),
    };
    ui.editor.stories.show_variables = true;
    let start = ui.settle();
    label(&start, "Ключ найден");
    let create = label(&start, "Создать");
    ui.click_at(create);
    let form = ui.settle();
    let top = label(&form, "Новая переменная");
    let bottom = label(&form, "Создать");
    assert!(bottom.y - top.y > 245.);
    let input = label(&form, "Флаг (да / нет)");
    ui.click_at(input);
    ui.click("Целое число");
    label(&ui.settle(), "Целое число");
    ui.click("Отмена");
    label(&ui.settle(), "Ключ найден");
    ui.key(Key::Escape, Modifiers::NONE);
    assert!(!ui.editor.stories.show_variables);
    assert_eq!(ui.editor.stories.catalog.variables.len(), 1);
}

#[test]
fn line_portrait_is_local_and_preserves_character_metadata() {
    let mut ui = Canvas::new();
    let story = ui.editor.stories.active.unwrap();
    ui.editor.create_story(true).unwrap();
    let tab = ui.editor.stories.current_mut().unwrap();
    let path = tab.path.clone();
    let character = Character {
        version: 1,
        name: "Астра".into(),
        description: String::new(),
        portraits: ["calm", "alert"]
            .map(|key| Portrait {
                uid: Some(format!("uid-{key}")),
                label: key.into(),
                path: format!("{key}.png"),
            })
            .into(),
    };
    tab.content = Content::Character(character.clone());
    let person = tab.id;
    ui.editor.stories.active = Some(story);
    let tab = ui.editor.stories.current_mut().unwrap();
    let Content::Dialogue(doc) = &mut tab.content else {
        unreachable!()
    };
    doc.node_mut(1).unwrap().speaker = Some(path.to_string_lossy().to_string());
    ui.click("Астра");
    let menu = ui.settle();
    let pos = label(&menu, "Портрет");
    ui.click_at(pos + vec2(70., 40.));
    assert_eq!(ui.line().portrait, 1);
    assert!(ui.editor.stories.current().unwrap().popup.is_none());
    assert_eq!(
        ui.editor.stories.get(person).unwrap().content,
        Content::Character(character)
    );
    ui.editor.stories.current_mut().unwrap().history(false);
    assert_eq!(ui.line().portrait, 0);
}

#[test]
fn channel_wheel_updates_the_hex_preview_before_applying() {
    let mut ui = Canvas::new();
    let before = ui.line().clone();
    ui.click("Редактор");
    ui.click("Выделить всё");
    ui.click("Цвет");
    ui.scroll_number("241", -2.);
    label(&ui.settle(), "EFEEE6");
    assert_eq!(ui.line(), &before);
    ui.click("ОК");
    ui.key(Key::Enter, Modifiers::CTRL);
    assert_eq!(ui.line().text_spans[0].format.color, Some([239, 238, 230]));
}

#[test]
fn text_styles_and_color_are_cancellable_and_commit_as_one_edit() {
    let mut ui = Canvas::new();
    let before = ui.line().clone();
    ui.click("Редактор");
    ui.click("Выделить всё");
    ui.click("B");
    ui.click("Цвет");
    let dlg = ui.settle();
    label(&dlg, "Цвет выделенного текста");
    ui.key(Key::Escape, Modifiers::NONE);
    let session = ui
        .editor
        .stories
        .current()
        .unwrap()
        .graph
        .text_edit
        .as_ref()
        .unwrap();
    assert!(session.color.is_none());
    assert_eq!(session.draft.selected_format().color, None);
    assert_eq!(&before, ui.line());
    ui.click("Цвет");
    ui.click("F1EEE6");
    ui.key(Key::A, Modifiers::CTRL);
    ui.frame(vec![Event::Text("#7FB7FF".into())]);
    ui.click("ОК");
    let session = ui
        .editor
        .stories
        .current()
        .unwrap()
        .graph
        .text_edit
        .as_ref()
        .unwrap();
    assert_eq!(session.draft.selected_format().color, Some([127, 183, 255]));
    assert!(session.draft.selected_format().bold);
    ui.click("Применить · Ctrl+Enter");
    assert!(
        ui.editor
            .stories
            .current()
            .unwrap()
            .graph
            .text_edit
            .is_none()
    );
    assert_eq!(ui.line().text, before.text);
    assert!(!ui.line().text_spans.is_empty());
    ui.editor.stories.current_mut().unwrap().history(false);
    assert_eq!(&before, ui.line());
}

#[test]
fn answer_drag_previews_moving_rows_and_commits_only_on_valid_release() {
    let mut ui = Canvas::new();
    let tab = ui.editor.stories.current_mut().unwrap();
    let Content::Dialogue(d) = &mut tab.content else {
        unreachable!()
    };
    for (i, name) in ["Один", "Два", "Три"].into_iter().enumerate() {
        let line = d.node_mut(1).unwrap();
        line.add_answer();
        line.choices[i].text = name.into();
        line.set_output(i, Some(1));
    }
    let before = ui.line().clone();
    for (zoom, commit) in [(0.62, false), (0.65, false), (1.2, true)] {
        let tab = ui.editor.stories.current_mut().unwrap();
        tab.graph.zoom = zoom;
        tab.graph.pan = vec2(40., 15.) - egui::Vec2::from(before.position) * zoom;
        tab.graph.fitted_size = None;
        let graph = ui.settle();
        let grip = label(&graph, "01") - vec2(20. * zoom, 0.);
        let end = label(&graph, "03") - vec2(20. * zoom, 0.);
        ui.frame(vec![Event::PointerMoved(grip)]);
        ui.pointer(grip, true);
        ui.frame(vec![Event::PointerMoved(end)]);
        let moving = ui.settle();
        assert!(label(&moving, "Один").y > label(&moving, "Три").y);
        assert!((label(&moving, "01").y - end.y).abs() < 2.);
        assert_eq!(ui.line(), &before);
        if !commit {
            ui.key(Key::Escape, Modifiers::NONE);
        }
        ui.pointer(end, false);
        if commit {
            assert_eq!(ui.line().choices[2], before.choices[0]);
            ui.editor.stories.current_mut().unwrap().history(false);
        }
        assert_eq!(ui.line(), &before);
    }
}

#[test]
fn line_signal_clips_the_deleted_card_and_reverses_on_undo_at_graph_zoom() {
    for zoom in [0.65, 1., 1.5] {
        let mut ui = Canvas::new();
        ui.line_mut().text = "Эхо сигнала".into();
        // Keep the pitch above the automatic spacing threshold for legacy graphs.
        let origin = vec2(470., 75.);
        ui.line_mut().position = origin.into();
        let tab = ui.editor.stories.current_mut().unwrap();
        tab.graph.zoom = zoom;
        tab.graph.pan = egui::Vec2::ZERO;
        tab.graph.fitted_size = None;
        let before = tab.content.clone();
        let steady = ui.settle();
        let text = label(&steady, "Эхо сигнала");
        let title = label(&steady, "РЕПЛИКА #1");
        ui.click_at(Pos2::ZERO + (origin + vec2(339., 23.)) * zoom);
        let Content::Dialogue(d) = &ui.editor.stories.current().unwrap().content else {
            unreachable!()
        };
        assert!(
            d.node(1).is_none(),
            "missed trash at {zoom}x, header {title:?}"
        );
        let first = ui.frame(vec![]);
        // Reprojecting the saved paint from world space may round at fractional zoom.
        assert!(label(&first, "РЕПЛИКА #1").distance(title) < 0.1);
        for _ in 0..2 {
            ui.frame(vec![]);
        }
        let closing = ui.frame(vec![]);
        assert!(label(&closing, "Эхо сигнала").distance(text) < 0.1);
        let title_hidden = |out: &FullOutput| {
            !out.shapes.iter().any(|s| {
                matches!(&s.shape, Shape::Text(t)
                if t.galley.text() == "РЕПЛИКА #1" && s.clip_rect.contains(title))
            })
        };
        assert!(title_hidden(&closing));
        ui.editor.stories.current_mut().unwrap().history(false);
        let restored = ui.frame(vec![]);
        assert!(title_hidden(&restored));
        assert!(label(&restored, "Эхо сигнала").distance(text) < 0.1);
        assert!(label(&ui.settle(), "РЕПЛИКА #1").distance(title) < 0.1);
        assert_eq!(ui.editor.stories.current().unwrap().content, before);
    }
}

#[test]
fn deleting_a_card_and_appending_answers_keep_the_canvas_still() {
    let mut ui = Canvas::new();
    let before = label(&ui.settle(), "НАЧАЛО");
    ui.click("+ Вариант ответа");
    assert_eq!(label(&ui.settle(), "НАЧАЛО"), before);
    ui.editor.stories.current_mut().unwrap().delete_node();
    assert_eq!(label(&ui.settle(), "НАЧАЛО"), before);
    ui.editor.stories.current_mut().unwrap().history(false);
    assert_eq!(label(&ui.settle(), "НАЧАЛО"), before);
    ui.editor
        .stories
        .current_mut()
        .unwrap()
        .add(NodeKind::End, None);
    label(&ui.settle(), "ЗАВЕРШЕНИЕ #2");
}

#[test]
fn preview_distinguishes_unfinished_lines_and_endings() {
    let mut ui = Canvas::new();
    ui.editor.preview_story().unwrap();
    label(&ui.settle(), "Подключите выход к следующей ноде");
    ui.editor.preview_story().unwrap();
    let tab = ui.editor.stories.current_mut().unwrap();
    tab.graph.link = Some((1, 0));
    tab.add(NodeKind::End, None);
    let Content::Dialogue(d) = &mut tab.content else {
        unreachable!()
    };
    d.node_mut(2).unwrap().text = "Финал".into();
    ui.editor.preview_story().unwrap();
    ui.click("Продолжить");
    let end = ui.settle();
    label(&end, "Разговор завершён");
    label(&end, "Финал");
    ui.click("Начать заново");
    label(&ui.settle(), "Продолжить");
}

#[test]
fn preview_test_values_remain_local_and_reset_together() {
    let mut ui = Canvas::new();
    ui.editor.stories.catalog = Catalog {
        next_id: 3,
        variables: [
            (
                1,
                Variable {
                    name: "Готов".into(),
                    default: Value::Flag(true),
                },
            ),
            (
                2,
                Variable {
                    name: "Число".into(),
                    default: Value::Number(17),
                },
            ),
        ]
        .into(),
    };
    ui.editor.preview_story().unwrap();
    ui.click("+ Тестовые значения");
    ui.click("Да");
    ui.scroll_number("17", 2.);
    assert_eq!(ui.editor.stories.tests.get(&2), Some(&Value::Number(19)));
    ui.click("19");
    ui.key(Key::A, Modifiers::CTRL);
    ui.frame(vec![Event::Text("-3".into())]);
    let sheet = ui.settle();
    label(&sheet, "Изменено · по умолчанию Да");
    label(&sheet, "Изменено · по умолчанию 17");
    assert_eq!(ui.editor.stories.tests.get(&1), Some(&Value::Flag(false)));
    assert_eq!(ui.editor.stories.tests.get(&2), Some(&Value::Number(-3)));
    ui.click("Сбросить тестовые значения");
    assert!(ui.editor.stories.tests.is_empty());
    label(&ui.settle(), "17");
    assert_eq!(
        ui.editor.stories.catalog.variables[&2].default,
        Value::Number(17)
    );
}
