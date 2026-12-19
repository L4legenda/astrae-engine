//! Dialogue graphs, runtime state and (in `view`) the egui presentation.

pub mod graph;
pub mod runtime;
pub mod view;

use std::sync::Arc;

use anyhow::{Context, Result, bail};

use runtime::DialogueData;

/// Loads and caches dialogue documents by their logical id, e.g. `intro`,
/// `cases/ayano_report` or a full asset path ending in `.dialog`.
pub struct DialogueLibrary {
    root: std::path::PathBuf,
    cache: std::collections::HashMap<String, Arc<DialogueData>>,
}

impl DialogueLibrary {
    pub fn new(root: impl Into<std::path::PathBuf>) -> Self {
        Self {
            root: root.into(),
            cache: Default::default(),
        }
    }

    pub fn load(&mut self, id: &str) -> Result<Arc<DialogueData>> {
        if let Some(data) = self.cache.get(id) {
            return Ok(Arc::clone(data));
        }
        let path = if id.ends_with(".dialog") || id.ends_with(".json") {
            id.to_owned()
        } else {
            format!("dialogue/{id}.dialog")
        };
        if let Some(data) = self.cache.get(&path) {
            return Ok(data.clone());
        }
        let resolved = crate::asset_paths::resolve_asset_path(&self.root, &path)
            .with_context(|| format!("resolving dialogue {path}"))?;
        let bytes = std::fs::read(self.root.join(&resolved))
            .with_context(|| format!("reading dialogue {path}"))?;
        let data = if path.ends_with(".dialog") {
            graph::load(&self.root, &path, &bytes)
                .with_context(|| format!("parsing dialogue {path}"))?
        } else {
            let data: DialogueData = serde_json::from_slice(&bytes)
                .with_context(|| format!("parsing dialogue {path}"))?;
            runtime::validate_data(&data)
                .map_err(|error| anyhow::anyhow!("{error}"))
                .with_context(|| format!("validating dialogue {path}"))?;
            data
        };
        if data.lines.is_empty() {
            bail!("dialogue {path} has no lines");
        }
        let data = Arc::new(data);
        self.cache.insert(path, data.clone());
        Ok(data)
    }

    pub fn preload(&mut self, id: &str, asset: &str) -> Result<()> {
        let data = self.load(asset)?;
        self.cache.insert(id.to_owned(), data);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        crate::test_assets_root()
    }

    #[test]
    fn every_shipped_dialogue_loads_including_redirected_case_files() {
        let mut library = DialogueLibrary::new(root());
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
        let mut library = DialogueLibrary::new(root());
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
        let mut library = DialogueLibrary::new(root());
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
