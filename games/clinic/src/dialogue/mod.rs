//! Presentation and metadata namespace owned by this game.
pub mod view;
pub use astrae_dialogue::{DialogueLibrary, runtime};
pub fn library(root: impl Into<std::path::PathBuf>) -> DialogueLibrary {
    DialogueLibrary::new(root).with_extension("clinic")
}

#[cfg(test)]
mod legacy_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        crate::test_assets_root()
    }

    #[test]
    fn every_shipped_dialogue_loads_including_redirected_case_files() {
        let mut library = library(root());
        for id in [
            "intro",
            "seated",
            "shift_break",
            "chapter_one_end",
            "cases/ayano_complaint",
            "cases/ayano_report",
            "cases/kenji_complaint",
            "cases/kenji_report",
            "cases/misaki_complaint",
            "cases/misaki_report",
        ] {
            let data = library
                .load(id)
                .unwrap_or_else(|error| panic!("{id}: {error:#}"));
            assert!(!data.lines.is_empty(), "{id} has no lines");
        }
    }

    #[test]
    fn report_graph_exposes_diagnose_correct_and_wrong_lines() {
        let mut library = library(root());
        let data = library.load("cases/kenji_report").unwrap();
        for id in ["diagnose", "correct", "wrong"] {
            assert!(
                data.lines.iter().any(|line| line.id == id),
                "missing line {id}"
            );
        }
        let diagnose = data
            .lines
            .iter()
            .find(|line| line.id == "diagnose")
            .unwrap();
        assert_eq!(diagnose.choices.len(), 4);
        assert_eq!(diagnose.choices[1].text, "Синдром переполнения");
    }

    #[test]
    fn intro_starts_with_ulyana_and_reaches_stress_choice() {
        let mut library = library(root());
        let data = library.load("intro").unwrap();
        let mut state = runtime::DialogueState::default();
        let mut events = Vec::new();
        state.apply(
            runtime::DialogueAction::Start {
                id: "intro".to_owned(),
                data,
            },
            &mut events,
        );
        assert_eq!(state.current_line().unwrap().id, "intro");
        assert_eq!(state.current_line().unwrap().speaker, "Ульяна");
        for _ in 0..10 {
            if state.phase() == runtime::DialoguePhase::Closed {
                break;
            }
            match state.phase() {
                runtime::DialoguePhase::Typing | runtime::DialoguePhase::Continue => {
                    state.apply(runtime::DialogueAction::Advance, &mut events);
                }
                runtime::DialoguePhase::Choices => {
                    assert_eq!(state.current_line().unwrap().id, "stress");
                    assert_eq!(state.current_line().unwrap().speaker, "Стресс");
                    state.apply(runtime::DialogueAction::Choose(0), &mut events);
                }
                runtime::DialoguePhase::Closed => break,
            }
        }
        assert!(
            events
                .iter()
                .any(|event| matches!(event, runtime::DialogueEvent::ChoiceSelected { speaker, .. } if speaker == "Стресс"))
        );
    }
}
