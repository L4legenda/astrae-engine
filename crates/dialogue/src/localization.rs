//! Shared keys for the editor's string list and the compiled runtime graph.
use crate::{Character, Dialogue, DialogueNode, NodeKind};
use astrae_assets::localization::{Kind, Locale, Source, asset_id};
use std::{collections::HashMap, path::Path};

pub fn character_source(root: &Path, path: &str, character: &Character) -> Source {
    Source {
        kind: Kind::Character,
        key: format!("character/{}/name", asset_id(root, path)),
        path: path.into(),
        label: "Имя персонажа".into(),
        original: character.name.clone(),
    }
}

pub fn character_name(root: &Path, path: &str, person: &Character, locale: &Locale) -> String {
    let source = character_source(root, path, person);
    locale.text(&source.key, &source.original).into()
}

/// A just-picked image need not have its UID stored in the draft yet. Resolve it
/// the same way the asset reader will after saving. Reusing the same image in
/// multiple slots must not merge those captions.
fn portrait_keys(root: &Path, id: &str, person: &Character) -> Vec<String> {
    let mut seen = HashMap::new();
    person
        .portraits
        .iter()
        .map(|portrait| {
            let image = portrait
                .uid
                .clone()
                .unwrap_or_else(|| asset_id(root, &portrait.path));
            let occurrence = seen.entry(image.clone()).or_insert(0);
            *occurrence += 1;
            let key = format!("character/{id}/portrait/{image}");
            if *occurrence == 1 {
                key
            } else {
                format!("{key}/{occurrence}")
            }
        })
        .collect()
}

pub fn character_sources(root: &Path, path: &str, person: &Character) -> Vec<Source> {
    let mut rows = vec![character_source(root, path, person)];
    let id = asset_id(root, path);
    if !person.description.trim().is_empty() {
        rows.push(Source {
            kind: Kind::Character,
            key: format!("character/{id}/description"),
            label: "Описание персонажа".into(),
            path: path.into(),
            original: person.description.clone(),
        });
    }
    let keys = portrait_keys(root, &id, person);
    for (index, (portrait, key)) in person.portraits.iter().zip(keys).enumerate() {
        if !portrait.label.trim().is_empty() {
            rows.push(Source {
                kind: Kind::Character,
                key,
                label: format!("Портрет {}", index + 1),
                path: path.into(),
                original: portrait.label.clone(),
            });
        }
    }
    rows
}

pub fn localized_character(
    root: &Path,
    path: &str,
    mut person: Character,
    locale: &Locale,
) -> Character {
    let id = asset_id(root, path);
    person.name = character_name(root, path, &person, locale);
    person.description = locale
        .text(&format!("character/{id}/description"), &person.description)
        .into();
    let keys = portrait_keys(root, &id, &person);
    for (portrait, key) in person.portraits.iter_mut().zip(keys) {
        portrait.label = locale.text(&key, &portrait.label).into();
    }
    person
}

pub(crate) fn prefix(root: &Path, path: &str) -> String {
    format!("dialogue/{}", asset_id(root, path))
}

pub fn title(root: &Path, path: &str, doc: &Dialogue, locale: &Locale) -> String {
    locale
        .text(&format!("{}/title", prefix(root, path)), &doc.title)
        .into()
}

/// Most answers have a unique destination. Preserve their translations through
/// reordering. Parallel outputs to the same destination use an occurrence index,
/// with the stored source acting as a guard against applying the wrong translation.
pub(crate) fn choice_keys(root: &Path, prefix: &str, node: &DialogueNode) -> Vec<String> {
    let mut seen = HashMap::new();
    node.choices
        .iter()
        .map(|choice| {
            let target = if let Some(other) = &choice.dialogue {
                format!("link-{}", asset_id(root, other))
            } else if let Some(id) = choice.target {
                id.to_string()
            } else {
                "end".to_owned()
            };
            let ordinal = seen.entry(target.clone()).or_insert(0);
            *ordinal += 1;
            format!("{prefix}/{}/answer/{target}/{ordinal}", node.id)
        })
        .collect()
}

pub fn dialogue_sources(root: &Path, path: &str, doc: &Dialogue, extension: &str) -> Vec<Source> {
    dialogue_sources_with_context(root, path, doc, extension, |_, _| {})
}

/// Visit the exact rows belonging to each playable node. The title is independent
/// of any node. Keep the editor and the player on the same answer keys, even
/// when several choices lead to the same destination.
pub fn dialogue_sources_with_context(
    root: &Path,
    path: &str,
    doc: &Dialogue,
    extension: &str,
    mut visit: impl FnMut(&DialogueNode, &[Source]),
) -> Vec<Source> {
    let mut rows = Vec::new();
    let prefix = prefix(root, path);
    let add = |rows: &mut Vec<Source>, kind, key, label, original: &str| {
        if !original.trim().is_empty() {
            rows.push(Source {
                kind,
                key,
                path: path.into(),
                label,
                original: original.into(),
            });
        }
    };
    add(
        &mut rows,
        Kind::Dialogue,
        format!("{prefix}/title"),
        "Название диалога".into(),
        &doc.title,
    );
    let lines = doc
        .extensions
        .get(extension)
        .or_else(|| doc.extensions.get("runtime"))
        .and_then(|data| data.get("lines"));
    for node in &doc.nodes {
        // graph::compile follows these connections without presenting a choice.
        if matches!(node.kind, NodeKind::Start | NodeKind::Jump) {
            continue;
        }
        let first = rows.len();
        let id = node.id;
        let speaker = node
            .speaker
            .as_deref()
            .and_then(|s| Path::new(s).file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("Реплика");
        add(
            &mut rows,
            Kind::Dialogue,
            format!("{prefix}/{id}/text"),
            format!("{speaker} · #{id}"),
            &node.text,
        );
        if let Some(name) = lines
            .and_then(|lines| lines.get(id.to_string()))
            .and_then(|line| line.get("appearance"))
            .and_then(|appearance| appearance.get("display_name"))
            .and_then(|name| name.as_str())
        {
            add(
                &mut rows,
                Kind::Character,
                format!("{prefix}/{id}/speaker"),
                format!("Имя · #{id}"),
                name,
            );
        }
        for (index, (choice, key)) in node
            .choices
            .iter()
            .zip(choice_keys(root, &prefix, node))
            .enumerate()
        {
            add(
                &mut rows,
                Kind::Answer,
                key,
                format!("Ответ {} · #{id}", index + 1),
                &choice.text,
            );
        }
        if rows.len() > first {
            visit(node, &rows[first..]);
        }
    }
    rows
}
