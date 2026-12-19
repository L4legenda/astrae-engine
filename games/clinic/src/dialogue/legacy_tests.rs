//! Dialogue files exported by the previous editor, shared with the Bevy tests.
use serde_json::Value;

use super::runtime::*;
use crate::dialogue::DialogueLibrary;

fn start(state: &mut DialogueState, id: &str) {
    let root = crate::test_assets_root()
        .parent()
        .unwrap()
        .join("tests/fixtures/legacy_dialogue");
    let data = DialogueLibrary::new(root)
        .load(&format!("{id}.json"))
        .unwrap();
    state.apply(
        DialogueAction::Start {
            id: id.into(),
            data,
        },
        &mut Vec::new(),
    );
    assert_eq!(state.phase(), DialoguePhase::Typing);
}

fn follow(state: &mut DialogueState) {
    let mut events = Vec::new();
    state.apply(DialogueAction::Advance, &mut events);
    assert_eq!(state.phase(), DialoguePhase::Continue);
    state.apply(DialogueAction::Advance, &mut events);
}

#[test]
fn intro_reveals_text_before_allowing_choices_and_ignores_tags() {
    let mut state = DialogueState::default();
    let mut events = Vec::new();
    start(&mut state, "intro");
    state.update(0.05, &mut events);
    state.apply(DialogueAction::Choose(0), &mut events);
    assert_eq!(state.visible_characters(), 2);
    for line in ["intro", "tired"] {
        assert_eq!(state.current_line().unwrap().id, line);
        state.apply(DialogueAction::Advance, &mut events);
        assert_eq!(state.phase(), DialoguePhase::Choices);
        state.apply(DialogueAction::Choose(0), &mut events);
        assert!(state.history().last().unwrap().player);
    }
    assert_eq!(state.current_character().unwrap().character_name, "Стресс");
    let line = state.current_line().unwrap();
    assert_eq!(line.id, "stress");
    let count = line
        .text
        .replace("[color=red]", "")
        .replace("[/color]", "")
        .chars()
        .count();
    state.apply(DialogueAction::Advance, &mut events);
    assert_eq!(state.visible_characters(), count);
    state.apply(DialogueAction::Choose(0), &mut events);
    assert!(!state.is_active());
}

#[test]
fn exam_skips_used_answers_and_follows_the_first_matching_branch() {
    let mut state = DialogueState::default();
    let mut events = Vec::new();
    start(&mut state, "exam");
    follow(&mut state);
    state.apply(DialogueAction::Advance, &mut events);
    state.apply(DialogueAction::Choose(0), &mut events);
    follow(&mut state);
    for (index, target, reaction) in [
        (0, "touch_shoulders", "reaction_first"),
        (1, "touch_clavicle", "reaction_second"),
    ] {
        state.apply(DialogueAction::Advance, &mut events);
        let choices = state.choices();
        assert_eq!(choices.len(), 3);
        assert_eq!(choices[0].next_id, target);
        events.clear();
        state.apply(DialogueAction::Choose(0), &mut events);
        assert!(
            matches!(events.first(), Some(DialogueEvent::ChoiceSelected { choice_index, .. }) if *choice_index == index)
        );
        assert_eq!(
            state.get_variable("touch_count"),
            Some(&Value::from(index + 1))
        );
        assert_eq!(
            state.get_variable("touched_shoulders"),
            Some(&Value::from(true))
        );
        for _ in 0..3 {
            follow(&mut state);
        }
        assert_eq!(state.current_line().unwrap().id, reaction);
    }
}

#[test]
fn another_report_resets_only_the_variables_it_declares() {
    let mut state = DialogueState::default();
    state.set_variable("office_visits", 3);
    state.set_variable("diagnosis_confirmed", true);
    for answer in [1, 0] {
        start(&mut state, "ayano_report");
        assert_eq!(
            state.get_variable("diagnosis_confirmed"),
            Some(&Value::from(false))
        );
        state.apply(DialogueAction::Advance, &mut Vec::new());
        state.apply(DialogueAction::Choose(answer), &mut Vec::new());
        follow(&mut state);
        assert!(!state.is_active());
        assert_eq!(
            state.get_variable("diagnosis_confirmed"),
            Some(&Value::from(answer == 0))
        );
        assert_eq!(state.get_variable("office_visits"), Some(&Value::from(3)));
    }
}
