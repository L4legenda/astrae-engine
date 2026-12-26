//! F5 proposals always belong to the character tab that launched the player.
//! A wardrobe edit can be kept. Two conflicting edits to hair require a choice.
use super::{Editor, Tab};
use anyhow::{Context, Result, ensure};
use astrae_assets::authoring::{Node, hair::Profile, resolve_asset_ref};
use astrae_hair_ui::transfer::{Inbox, Proposal};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

pub(super) struct Session {
    inbox: Inbox,
    source: Source,
    base: Profile,
    manual: Option<Profile>,
}

#[derive(Clone)]
struct Source {
    tab: u64,
    path: Option<PathBuf>,
    node: u64,
    model: PathBuf,
    uid: Option<String>,
    scene: usize,
    stamp: (PathBuf, SystemTime, u64),
    // Manual recovery of a conflict may happen after the original player quit.
    // Never acknowledge it in a later preview of the same tab.
    launch: std::sync::Arc<()>,
}

pub(super) struct Draft {
    source: Source,
    profile: Profile,
    reason: String,
}

fn model_stamp(root: &Path, node: &Node) -> Result<(PathBuf, SystemTime, u64)> {
    let path = resolve_asset_ref(
        root,
        node.mesh.as_deref().context("Модель отсутствует")?,
        node.mesh_uid.as_deref(),
    )?;
    let info = std::fs::metadata(&path)?;
    Ok((path, info.modified()?, info.len()))
}

fn character(tab: &Tab) -> Option<&Node> {
    if !tab.document.is_character_scene() {
        return None;
    }
    tab.document.nodes.iter().find(|n| n.parent.is_none())
}

impl Source {
    fn matches(&self, tab: &Tab) -> bool {
        let Some(node) = character(tab) else {
            return false;
        };
        let actor = node.character.as_ref().unwrap();
        node.mesh.as_ref() == Some(&self.model)
            && (node.mesh_uid == self.uid || self.uid.is_none())
            && actor.model_scene == self.scene
    }
}

impl Session {
    pub(super) fn open(player: &mut Command, root: &Path, tab: &Tab) -> Result<Option<Self>> {
        let Some(node) = character(tab) else {
            return Ok(None);
        };
        let actor = node.character.as_ref().unwrap();
        if actor.hair.is_empty() {
            return Ok(None);
        }
        let inbox = Inbox::new(player)?;
        if let Some((id, highlight)) = tab.hair_highlight()
            && id == node.id
        {
            inbox.set_initial_selection(&highlight.selection)?;
        }
        Ok(Some(Self {
            inbox,
            source: Source {
                tab: tab.id,
                path: tab.path.clone(),
                node: node.id,
                model: node.mesh.clone().context("Нужна модель персонажа")?,
                uid: node.mesh_uid.clone(),
                scene: actor.model_scene,
                stamp: model_stamp(root, node)?,
                launch: Default::default(),
            },
            base: actor.hair.clone(),
            manual: None,
        }))
    }

    pub(super) fn poll(&mut self, editor: &mut Editor) -> bool {
        let result = self.inbox.poll(|proposal| {
            receive(
                editor,
                &self.source,
                &mut self.base,
                &mut self.manual,
                proposal,
            )
        });
        match result {
            Ok(false) => false,
            Ok(true) => {
                editor.status = "Настройки волос из F5 приняты. Ctrl+S сохранит сцену.".into();
                true
            }
            Err(error) => {
                editor.status = format!("Волосы из F5 · {error:#}");
                true
            }
        }
    }
}

fn apply(tab: &mut Tab, profile: Profile) {
    let before = tab.document.clone();
    let node = tab
        .document
        .nodes
        .iter_mut()
        .find(|n| n.parent.is_none())
        .unwrap();
    node.character.as_mut().unwrap().hair = profile;
    tab.checkpoint(before);
}

fn receive(
    editor: &mut Editor,
    source: &Source,
    base: &mut Profile,
    manual: &mut Option<Profile>,
    proposal: Proposal,
) -> Result<()> {
    ensure!(base.same_rig(&proposal.edited), "Набор прядей не совпадает");
    let check = || -> Result<usize> {
        let index = editor
            .tabs
            .iter()
            .position(|t| t.id == source.tab)
            .context("Исходная вкладка закрыта")?;
        let tab = &editor.tabs[index];
        tab.check_disk(&editor.root)?;
        ensure!(source.matches(tab), "Модель персонажа изменилась");
        let node = character(tab).unwrap();
        ensure!(
            node.id == source.node && source.stamp == model_stamp(&editor.root, node)?,
            "Модель изменилась после запуска"
        );
        let current = &node.character.as_ref().unwrap().hair;
        ensure!(
            current == &proposal.edited
                || ((current == base || manual.as_ref() == Some(current))
                    && &proposal.base == base),
            "Волосы уже изменены в редакторе"
        );
        Ok(index)
    };
    match check() {
        Ok(index) => {
            *manual = None;
            *base = proposal.edited.clone();
            apply(&mut editor.tabs[index], proposal.edited);
            Ok(())
        }
        Err(reason) => {
            // Keep a copy independent of the player's temporary directory.
            if !editor.hair_drafts.iter().any(|d| {
                std::sync::Arc::ptr_eq(&d.source.launch, &source.launch)
                    && d.profile == proposal.edited
            }) {
                editor.hair_drafts.push(Draft {
                    source: source.clone(),
                    profile: proposal.edited,
                    reason: format!("{reason:#}"),
                });
            }
            anyhow::bail!(
                "{reason}. Вариант доступен в инспекторе исходной сцены до закрытия редактора."
            )
        }
    }
}

impl Editor {
    pub(crate) fn hair_draft(&self) -> Option<usize> {
        let tab = self.active_scene()?;
        let node = character(tab)?;
        if tab.selected_node() != Some(node.id) {
            return None;
        }
        let profile = &node.character.as_ref()?.hair;
        self.hair_drafts.iter().rposition(|d| {
            let original =
                d.source.tab == tab.id || (d.source.path.is_some() && d.source.path == tab.path);
            // A never-saved source has no path to reopen. Only offer an
            // explicit recovery on a matching rig after it was closed.
            let orphan = d.source.path.is_none() && !self.tabs.iter().any(|t| t.id == d.source.tab);
            (original || orphan) && d.source.matches(tab) && profile.same_rig(&d.profile)
        })
    }

    pub(crate) fn hair_draft_reason(&self, index: usize) -> &str {
        &self.hair_drafts[index].reason
    }

    pub(crate) fn resolve_hair_draft(&mut self, index: usize, accept: bool) -> Result<()> {
        ensure!(self.hair_draft() == Some(index), "Сцена изменилась");
        if accept {
            self.tabs[self.active].check_disk(&self.root)?;
        }
        let draft = self.hair_drafts.remove(index);
        if accept {
            if let Some(session) = self.play.as_mut().and_then(|p| p.hair.as_mut())
                && std::sync::Arc::ptr_eq(&draft.source.launch, &session.source.launch)
            {
                session.manual = Some(draft.profile.clone());
            }
            apply(&mut self.tabs[self.active], draft.profile);
            self.status = "Применён вариант волос из F5. Ctrl+Z отменит правку.".into();
        } else {
            self.status = "Текущие настройки волос сохранены в инспекторе.".into();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
