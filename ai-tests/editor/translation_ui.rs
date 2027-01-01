//! Input routing and layout of the working translation page without a GPU.
use super::*;
use crate::editor::translations::{Filter, Workspace};
use astrae_assets::localization::{FILE, Language, Status};

fn draft(rig: &mut Rig) -> &mut Workspace {
    let Some(Dialog::Project(project)) = &mut rig.editor.dialog else {
        panic!("translations closed")
    };
    project.translations.as_deref_mut().unwrap()
}

fn page() -> Rig {
    let mut rig = Rig::new();
    rig.editor.browser.visible = false;
    rig.editor.open_translation_page(false).unwrap();
    let ws = draft(&mut rig);
    ws.catalog.add(Language::new("en", "English")).unwrap();
    ws.catalog.ui.insert("a".into(), "Взять ластик".into());
    ws.catalog
        .ui
        .insert("b".into(), "Рисунок не сохранён".into());
    ws.rows = ws.catalog.ui_sources();
    ws.filter = Filter::Missing;
    ws.ensure_visible();
    rig
}

fn type_text(rig: &mut Rig, text: &str) {
    rig.frame(RawInput {
        events: vec![Event::Text(text.to_owned())],
        ..Default::default()
    });
}

#[test]
fn translation_shortcut_moves_focus_once_and_never_inserts_a_newline() {
    let mut rig = page();
    for (dpi, width) in [(1., 1120.), (1.5, 840.), (2., 740.)] {
        rig.size = vec2(width, 510.);
        rig.dpi = dpi;
        let output = rig.settle();
        let field = label(&output, "Введите перевод…").unwrap();
        let next = label(&output, "Дальше").unwrap();
        let save = label(&output, "Сохранить").unwrap();
        assert!(field.x > width * 0.35 && field.y < next.y && next.x < width);
        assert!((save.y - next.y).abs() < 1. && save.x < next.x);
    }
    let row = label(&rig.settle(), "Взять ластик").unwrap();
    rig.click(row, egui::PointerButton::Primary);
    rig.settle();
    type_text(&mut rig, "Eraser");
    let output = rig.settle();
    let ws = draft(&mut rig);
    assert_eq!(ws.visible(), [0, 1]);
    assert_eq!(ws.text(&ws.rows[0]), "Eraser");
    assert_eq!(ws.catalog.default_language, "ru");
    assert!(!rig.editor.root.join(FILE).exists());
    // The list, live preview and field show the new text simultaneously.
    assert!(
        output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Eraser"))
            .count()
            >= 3
    );
    rig.key(Pos2::ZERO, Key::S, Modifiers::COMMAND);
    rig.settle();
    assert!(rig.editor.root.join(FILE).exists());
    assert_eq!(draft(&mut rig).visible(), [0, 1]);
    rig.key(Pos2::ZERO, Key::Enter, Modifiers::COMMAND);
    rig.settle();
    assert_eq!(draft(&mut rig).selected, Some(1));
    assert_eq!(draft(&mut rig).visible(), [1]);
    type_text(&mut rig, "Unsaved");
    rig.key(Pos2::ZERO, Key::Enter, Modifiers::COMMAND);
    let result = rig.settle();
    let ws = draft(&mut rig);
    assert_eq!(ws.selected, Some(1));
    assert_eq!(ws.text(&ws.rows[1]), "Unsaved");
    assert_eq!(ws.next_index(), None);
    assert!(result.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("В выборке нет пропусков"))));
}

#[test]
fn the_same_field_survives_single_pane_resize_and_search_returns_to_the_list() {
    let mut rig = page();
    let row = label(&rig.settle(), "Взять ластик").unwrap();
    rig.click(row, egui::PointerButton::Primary);
    rig.settle();
    type_text(&mut rig, "Take");
    rig.size = vec2(340., 510.);
    rig.dpi = 2.;
    let output = rig.settle();
    assert!(label(&output, "Предпросмотр").is_some());
    let save = label(&output, "Сохранить").unwrap();
    let next = label(&output, "Дальше").unwrap();
    assert!(0. < save.x && save.x < next.x && next.x < rig.size.x);
    type_text(&mut rig, " an eraser");
    let ws = draft(&mut rig);
    assert_eq!(ws.selected, Some(0));
    assert_eq!(ws.text(&ws.rows[0]), "Take an eraser");
    rig.key(Pos2::ZERO, Key::F, Modifiers::COMMAND);
    rig.settle();
    type_text(&mut rig, "рисунок");
    let ws = draft(&mut rig);
    assert!(!ws.compact_detail);
    assert_eq!(ws.query, "рисунок");
    assert_eq!(ws.visible(), [1]);
    assert_eq!(ws.text(&ws.rows[0]), "Take an eraser");
}

#[test]
fn long_answers_keep_the_question_and_the_selected_choice_in_view() {
    use astrae_assets::localization::Kind;
    use astrae_dialogue::{Choice, Content, Dialogue, NodeKind};

    let mut rig = Rig::new();
    rig.editor.browser.visible = false;
    rig.size = vec2(740., 510.);
    let mut doc = Dialogue::new("Задача".into());
    let line = doc.add(NodeKind::Line, 0);
    let end = doc.add(NodeKind::End, line);
    let node = doc.node_mut(line).unwrap();
    node.text = "Ваш выбор?".into();
    node.choices = ["Первый", "Второй", "Третий", "Последний"]
        .map(|s| Choice {
            text: s.into(),
            target: Some(end),
            ..Default::default()
        })
        .to_vec();
    Content::Dialogue(doc)
        .save(&rig.editor.root, Path::new("test.dialog"))
        .unwrap();
    rig.editor.refresh().unwrap();
    rig.editor.open_translation_page(false).unwrap();
    let ws = draft(&mut rig);
    ws.catalog.add(Language::new("en", "English")).unwrap();
    let line = ws
        .rows
        .iter()
        .position(|s| s.original == "Ваш выбор?")
        .unwrap();
    ws.set_text(line, "Your choice?".into());
    ws.kind = Some(Kind::Answer);
    ws.ensure_visible();
    let answers = ws.visible();
    assert_eq!(answers.len(), 4);
    ws.set_text(answers[1], "A long answer over several lines. ".repeat(12));
    ws.set_text(answers[3], "Last option".into());
    ws.select(Some(answers[3]));
    rig.settle();
    let output = rig.settle();
    for value in ["Your choice?", "Last option"] {
        assert!(
            output.shapes.iter().any(|s| {
                let egui::Shape::Text(t) = &s.shape else {
                    return false;
                };
                let text = Rect::from_min_size(t.pos, t.galley.size());
                t.galley.text() == value
                    && t.pos.x > 300.
                    && t.pos.y < 320.
                    && s.clip_rect.expand(1.).contains_rect(text)
            }),
            "{value} should be fully visible in the preview"
        );
    }
}

#[test]
fn switching_preview_resizing_and_cancelling_exit_dont_accept_a_correction() {
    let mut rig = page();
    let ws = draft(&mut rig);
    let mut before = ws.rows[0].clone();
    before.original = "Взять карандаш".into();
    ws.catalog.languages[0].set(&before, "Pencil".into());
    ws.filter = Filter::All;
    ws.ensure_visible();
    ws.set_text(0, "Eraser".into());
    let original = label(&rig.settle(), "Оригинал").unwrap();
    rig.click(original, egui::PointerButton::Primary);
    assert!(!draft(&mut rig).preview);
    rig.size = vec2(740., 510.);
    rig.dpi = 2.;
    let output = rig.settle();
    assert!(label(&output, "Было    Взять карандаш").is_some());
    assert!(label(&output, "Стало   Взять ластик").is_some());
    let preview = label(&output, "Предпросмотр").unwrap();
    rig.click(preview, egui::PointerButton::Primary);
    assert!(draft(&mut rig).preview);
    rig.key(Pos2::ZERO, Key::Escape, Modifiers::NONE);
    let cancel = label(&rig.settle(), "Отмена").unwrap();
    rig.click(cancel, egui::PointerButton::Primary);
    let output = rig.settle();
    let ws = draft(&mut rig);
    assert_eq!(ws.status(0), Status::Review);
    assert_eq!(ws.translated(&ws.rows[0]), Ok("Eraser"));
    let row = label(&output, "Рисунок не сохранён").unwrap();
    rig.click(row, egui::PointerButton::Primary);
    let ws = draft(&mut rig);
    assert_eq!(ws.selected, Some(1));
    assert_eq!(ws.status(0), Status::Ready);
    assert!(!rig.editor.root.join(FILE).exists());
}
