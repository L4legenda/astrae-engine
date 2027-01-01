use super::*;
use conditions::{Catalog, Operator, Rule, Value, Variable};
use runtime::{DialogueAction, DialoguePhase, DialogueState};

#[test]
fn shared_portrait_assets_have_independent_translated_labels() {
    use astrae_assets::localization::{Catalog as Translations, Language, Locale};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let person = Character {
        version: VERSION,
        name: "Астра".into(),
        description: String::new(),
        portraits: ["Первый", "Второй"]
            .map(|label| Portrait {
                uid: None,
                path: "shared.png".into(),
                label: label.into(),
            })
            .to_vec(),
    };
    let rows = localization::character_sources(root, "a.dcharacter", &person);
    assert_ne!(rows[1].key, rows[2].key);
    let mut catalog = Translations::default();
    let mut en = Language::new("en", "English");
    en.set(&rows[1], "First".into());
    en.set(&rows[2], "Second".into());
    catalog.add(en).unwrap();
    catalog.default_language = "en".into();
    let copy =
        localization::localized_character(root, "a.dcharacter", person, &Locale::new(catalog));
    assert_eq!(copy.portraits[0].label, "First");
    assert_eq!(copy.portraits[1].label, "Second");
}

#[test]
fn translation_context_skips_automatic_links_and_identifies_parallel_answers() {
    use astrae_assets::localization::Kind;
    let temp = tempfile::tempdir().unwrap();
    let mut doc = Dialogue::new("Начало".into());
    let line = doc.add(NodeKind::Line, 0);
    let jump = doc.add(NodeKind::Jump, line);
    doc.node_mut(jump).unwrap().text = "Служебный переход".into();
    doc.node_mut(0).unwrap().text = "Служебный старт".into();
    let node = doc.node_mut(line).unwrap();
    node.text = "Можно начать?".into();
    node.choices = ["Начать", "Да"]
        .map(|text| Choice {
            text: text.into(),
            target: Some(jump),
            ..Default::default()
        })
        .to_vec();
    doc.extensions.insert(
        "runtime".into(),
        serde_json::json!({
            "lines": {
                "0": { "appearance": { "display_name": "Служебное имя" } },
                "1": { "appearance": { "display_name": "Говорящий" } }
            }
        }),
    );
    let mut groups = vec![];
    let rows = localization::dialogue_sources_with_context(
        temp.path(),
        "intro.dialog",
        &doc,
        "game",
        |node, group| {
            groups.push(node.id);
            assert_eq!(group[0].kind, Kind::Dialogue);
            assert_eq!(group[1].kind, Kind::Character);
            assert_eq!(group[2].kind, Kind::Answer);
            assert_eq!(group[3].kind, Kind::Answer);
            assert_ne!(group[2].key, group[3].key);
            assert_eq!(
                group[2].key,
                format!("dialogue/intro.dialog/{line}/answer/{jump}/1")
            );
            assert_eq!(
                group[3].key,
                format!("dialogue/intro.dialog/{line}/answer/{jump}/2")
            );
        },
    );
    assert_eq!(groups, [line]);
    assert_eq!(
        rows.iter().map(|s| s.original.as_str()).collect::<Vec<_>>(),
        ["Начало", "Можно начать?", "Говорящий", "Начать", "Да"]
    );
    assert_eq!(
        rows,
        localization::dialogue_sources(temp.path(), "intro.dialog", &doc, "game")
    );
}

#[test]
fn localized_graph_keeps_choices_linked_and_events_in_the_source_language() {
    use astrae_assets::localization::{Catalog as Translations, Language, Locale};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let person = Character {
        version: VERSION,
        name: "Астра".into(),
        description: String::new(),
        portraits: vec![],
    };
    Content::Character(person.clone())
        .save(root, Path::new("a.dcharacter"))
        .unwrap();
    let mut doc = Dialogue::new("Дом".into());
    let line = doc.add(NodeKind::Line, 0);
    let next = doc.add_from(NodeKind::Jump, line, Some(0));
    doc.node_mut(next).unwrap().dialogue = Some("next.dialog".into());
    let end = doc.add_from(NodeKind::End, line, Some(1));
    let question = doc.node_mut(line).unwrap();
    question.speaker = Some("a.dcharacter".to_owned());
    question.text = "Куда?".into();
    question.choices = vec![
        Choice {
            text: "Дальше".into(),
            target: Some(next),
            ..Default::default()
        },
        Choice {
            text: "Назад".into(),
            target: Some(end),
            ..Default::default()
        },
    ];
    let mut linked = Dialogue::new("Путь".into());
    let link_line = linked.add(NodeKind::Line, 0);
    linked.node_mut(link_line).unwrap().text = "Привет".into();
    let mut translations = Translations::default();
    let mut en = Language::new("en", "English");
    for (key, original, text) in [
        ("dialogue.player", "Вы", "You"),
        ("dialogue.finish", "Завершить", "Finish"),
    ] {
        let source = astrae_assets::localization::Source::interface(key, original);
        translations.ui.insert(key.into(), original.into());
        en.set(&source, text.into());
    }
    let mut sources = localization::dialogue_sources(root, "a.dialog", &doc, "runtime");
    sources.extend(localization::dialogue_sources(
        root,
        "next.dialog",
        &linked,
        "runtime",
    ));
    sources.push(localization::character_source(
        root,
        "a.dcharacter",
        &person,
    ));
    for row in sources {
        let translated = match row.original.as_str() {
            "Астра" => "Astra",
            "Куда?" => "Where?",
            "Дальше" => "Next",
            "Назад" => "Back",
            "Привет" => "Hello",
            _ => continue,
        };
        en.set(&row, translated.to_owned());
    }
    doc.node_mut(line).unwrap().choices.swap(0, 1);
    Content::Dialogue(doc.clone())
        .save(root, Path::new("a.dialog"))
        .unwrap();
    Content::Dialogue(linked)
        .save(root, Path::new("next.dialog"))
        .unwrap();
    translations.add(en).unwrap();
    translations.default_language = "en".into();
    let rev = Translations::read(root).unwrap().1;
    translations.save(root, rev).unwrap();
    let data = DialogueLibrary::new(root).load("a.dialog").unwrap();
    let preview = graph::compile(root, "a.dialog", doc, "runtime").unwrap();
    assert!(
        preview
            .lines
            .iter()
            .any(|l| l.text == "Where?" && l.speaker == "Astra")
    );
    let mut state = DialogueState::default();
    let mut events = vec![];
    state.apply(
        DialogueAction::Start {
            id: "a".into(),
            data,
        },
        &mut events,
    );
    assert_eq!(state.plain_text(), "Where?");
    state.apply(DialogueAction::Advance, &mut events);
    assert_eq!(state.choices()[0].text, "Back");
    assert_eq!(state.choices()[1].text, "Next");
    state.apply(DialogueAction::Choose(1), &mut events);
    assert_eq!(state.plain_text(), "Hello");
    assert_eq!(state.continue_caption(), "Finish");
    assert_eq!(state.history().last().unwrap().speaker, "You");
    assert!(events.iter().any(|e| matches!(e, runtime::DialogueEvent::ChoiceSelected { speaker, text, .. } if speaker == "Астра" && text == "Дальше")));
    let mut locale = Locale::load(root);
    assert!(locale.select("ru"));
    let original = DialogueLibrary::localized(root, locale)
        .load("a.dialog")
        .unwrap();
    assert!(
        original
            .lines
            .iter()
            .any(|l| l.text == "Куда?" && l.speaker == "Астра")
    );
}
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
        "sample".into(),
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
