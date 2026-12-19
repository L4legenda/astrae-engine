use super::*;
use conditions::{Catalog, Operator, Rule, Value, Variable};
use runtime::{DialogueAction, DialoguePhase, DialogueState};
#[test]
fn branching_roundtrip_preserves_speakers_portraits_and_cycles() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let c = create(&root, Path::new(""), true).unwrap();
    let mut character = Character {
        version: VERSION,
        name: "Астра".into(),
        description: "Навигатор".into(),
        portraits: vec![
            Portrait {
                uid: None,
                label: "Спокойствие".into(),
                path: "portraits/calm.png".into(),
            },
            Portrait {
                uid: None,
                label: "Тревога".into(),
                path: "portraits/worried.png".into(),
            },
        ],
    };
    Content::Character(character.clone())
        .save(&root, &c)
        .unwrap();
    assert_eq!(
        Content::read(&root, &c).unwrap(),
        Content::Character(character.clone())
    );
    character.name = "Новое имя".into();
    Content::Character(character.clone())
        .save(&root, &c)
        .unwrap();
    assert_eq!(
        Content::read(&root, &c).unwrap(),
        Content::Character(character)
    );
    let path = create(&root, Path::new(""), false).unwrap();
    let mut d = Dialogue::new("Прибытие".into());
    d.extensions.insert(
        "clinic".into(),
        serde_json::json!({"lines": {"1": {"id": "arrival", "sound": "audio/arrival.ogg"}}}),
    );
    let first = d.add(NodeKind::Line, 0);
    let n = d.node_mut(first).unwrap();
    n.speaker = Some(c.to_string_lossy().into_owned());
    n.portrait = 1;
    n.text = "Сигнал принят?".into();
    n.add_answer();
    let end = d.add(NodeKind::End, first);
    d.node_mut(first).unwrap().choices.push(Choice {
        text: "Повторить".into(),
        target: Some(first),
        condition: Default::default(),
        dialogue: None,
    });
    assert!(d.warnings().is_empty());
    Content::Dialogue(d.clone()).save(&root, &path).unwrap();
    assert_eq!(
        Content::read(&root, &path).unwrap(),
        Content::Dialogue(d.clone())
    );
    d.delete(end);
    assert!(d.node(first).unwrap().choices[0].target.is_none());
    d.delete(0);
    assert!(d.node(0).is_some());
}

#[test]
fn a_line_reuses_its_continuation_when_the_first_answer_is_added_and_removed() {
    let mut d = Dialogue::new("Тест".into());
    let line = d.add(NodeKind::Line, 0);
    let n = d.node(line).unwrap();
    assert!(n.choices.is_empty() && n.output_exists(0));
    assert!(!n.output_exists(1));

    let end = d.add(NodeKind::End, line);
    let n = d.node_mut(line).unwrap();
    assert!(n.answers().is_empty());
    assert_eq!(n.output_target(0), Some(end));
    n.add_answer();
    assert!(!n.has_direct_output());
    assert_eq!(n.answers().len(), 1);
    assert_eq!(n.output_target(0), Some(end));
    n.remove_answer(0);
    assert!(n.answers().is_empty());
    assert_eq!(n.output_target(0), Some(end));

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let path = Path::new("continuation.dialog");
    Content::Dialogue(d.clone()).save(&root, path).unwrap();
    assert_eq!(Content::read(&root, path).unwrap(), Content::Dialogue(d));
}

#[test]
fn validation_finds_unreachable_and_incomplete_branches_without_rejecting_drafts() {
    let mut d = Dialogue::new("Draft".into());
    let first = d.add(NodeKind::Line, 0);
    d.node_mut(0).unwrap().choices[0].target = None;
    assert!(d.validate().is_ok());
    assert!(d.warnings().iter().any(|w| w.contains("недоступна")));
    d.nodes.push(d.node(first).unwrap().clone());
    assert!(d.validate().is_err());
}

#[test]
fn legacy_dialogue_link_loads_as_a_connected_jump_node() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let file = Path::new("legacy.dialog");
    let mut original = Dialogue::new("Сигнал".into());
    original.nodes[0].choices[0].dialogue = Some("Дальше.dialog".into());
    Content::Dialogue(original).save(&root, file).unwrap();
    let Content::Dialogue(migrated) = Content::read(&root, file).unwrap() else {
        unreachable!();
    };
    let choice = &migrated.nodes[0].choices[0];
    assert!(choice.dialogue.is_none());
    let jump = migrated.node(choice.target.unwrap()).unwrap();
    assert_eq!(jump.kind, NodeKind::Jump);
    assert_eq!(jump.dialogue.as_deref(), Some("Дальше.dialog"));
    assert!(migrated.warnings().is_empty());
}

#[test]
fn preview_and_game_use_same_conditions_and_jump_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut catalog = Catalog::default();
    catalog.variables.insert(
        1,
        Variable {
            name: "ключ".into(),
            default: Value::Flag(false),
        },
    );
    catalog.save(root).unwrap();
    let locked = Condition {
        any: false,
        rules: vec![Rule {
            variable: 1,
            operator: Operator::Eq,
            value: Value::Flag(true),
        }],
    };
    let mut linked = Dialogue::new("Открыто".into());
    linked.node_mut(0).unwrap().condition = locked.clone();
    let line = linked.add(NodeKind::Line, 0);
    linked.node_mut(line).unwrap().text = "Добро пожаловать".into();
    Content::Dialogue(linked)
        .save(root, Path::new("open.dialog"))
        .unwrap();
    let mut d = Dialogue::new("Дверь".into());
    let question = d.add(NodeKind::Line, 0);
    let jump = d.add_from(NodeKind::Jump, question, Some(0));
    d.node_mut(jump).unwrap().dialogue = Some("open.dialog".into());
    let fallback = d.add_from(NodeKind::End, jump, Some(OTHERWISE));
    d.node_mut(fallback).unwrap().text = "Закрыто".into();
    let n = d.node_mut(question).unwrap();
    n.add_answer();
    n.add_answer();
    n.choices[1].target = Some(fallback);
    n.choices[1].condition = locked;
    Content::Dialogue(d)
        .save(root, Path::new("door.dialog"))
        .unwrap();
    let mut library = DialogueLibrary::new(root);
    for (key, expected, count) in [(false, "Закрыто", 1), (true, "Добро пожаловать", 2)]
    {
        let mut state = DialogueState::default();
        state.set_variable("ключ", key);
        let mut events = vec![];
        state.apply(
            DialogueAction::Start {
                id: "door".into(),
                data: library.load("door.dialog").unwrap(),
            },
            &mut events,
        );
        state.apply(DialogueAction::Advance, &mut events);
        assert_eq!(state.phase(), DialoguePhase::Choices);
        assert_eq!(state.choices().len(), count);
        state.apply(DialogueAction::Choose(0), &mut events);
        assert_eq!(state.plain_text(), expected);
    }
}

#[test]
fn cyrillic_typing_counts_characters_across_bevy_spans_and_inline_tags() {
    let raw = "Ёж [color=red]идёт[/color]!";
    let base = TextFormat::default();
    let spans = text::apply(raw, &base, &[], 0.."Ёж".len(), |f| f.bold = true);
    let runs = text::styled_runs(raw, &base, &spans, 5);
    assert!(runs[0].1.bold);
    assert_eq!(runs.last().unwrap().1.color, Some([224, 55, 51]));
    assert_eq!(runs.iter().map(|r| r.0).collect::<String>(), "Ёж ид");
    let full = text::styled_runs(raw, &base, &spans, usize::MAX);
    assert_eq!(
        full.iter().map(|r| r.0).collect::<String>(),
        runtime::plain_text(raw)
    );
    assert!(full.last().unwrap().1.color.is_none());
}

#[test]
fn paths_are_confined_and_silent_cycles_terminate() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut d = Dialogue::new("loop".into());
    let jump = d.add_from(NodeKind::Jump, 0, Some(0));
    d.node_mut(jump).unwrap().dialogue = Some("../x.dialog".into());
    assert!(d.validate().is_err());
    d.node_mut(jump).unwrap().dialogue = Some("loop.dialog".into());
    let data = graph::compile(root, "loop.dialog", d, "runtime").unwrap();
    let mut state = DialogueState::default();
    state.apply(
        DialogueAction::Start {
            id: "loop".into(),
            data: data.into(),
        },
        &mut vec![],
    );
    assert!(!state.is_active());
    assert!(Content::read(root, Path::new("../outside.dialog")).is_err());
    assert!(
        DialogueLibrary::new(root)
            .load("../outside.dialog")
            .is_err()
    );
}
