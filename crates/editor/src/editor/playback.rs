//! Launch the installed player with a saved scene, a draft snapshot or the game menu.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LaunchMode {
    Project,
    ActiveScene,
    RemoteScene,
}

impl Editor {
    pub fn playing(&self) -> bool {
        self.playing_scene().is_some()
    }

    pub(crate) fn playing_scene(&self) -> Option<(u64, u64, bool)> {
        self.play.as_ref().map(PreviewProcess::source)
    }

    pub fn toggle_play(&mut self) -> Result<()> {
        self.toggle_preview(LaunchMode::Project)
    }

    pub(crate) fn toggle_active_scene(&mut self) -> Result<()> {
        self.toggle_preview(LaunchMode::ActiveScene)
    }

    pub(crate) fn toggle_scene_preview(&mut self) -> Result<()> {
        self.toggle_preview(LaunchMode::RemoteScene)
    }

    fn toggle_preview(&mut self, mode: LaunchMode) -> Result<()> {
        if crate::mcp::inspect::synthetic() {
            crate::mcp::inspect::block("Для запуска игры используйте scene_play");
            anyhow::bail!("Для запуска игры используйте scene_play")
        }
        if self.stop_player() {
            return Ok(());
        }
        ensure!(!self.building_game(), "Дождитесь завершения сборки игры");
        let (tab, game, menu) = self.launch_target(mode)?;
        let player = match &self.player {
            Some(player) => player.clone(),
            None => {
                let player = crate::launch::default_player()?;
                match game {
                    Some(id) => astrae_assets::project::game_player(&player, &id)
                        .context("Игровой плеер не найден. Нажмите «Собрать игру»")?,
                    None => player,
                }
            }
        };
        let saved = self.play_scene_path(tab);
        self.play = Some(PreviewProcess::start(
            &player,
            &self.root,
            tab,
            saved.as_deref(),
            menu,
        )?);
        Ok(())
    }

    pub(super) fn launch_target(&self, mode: LaunchMode) -> Result<(&Tab, Option<String>, bool)> {
        let tab = self
            .active_scene()
            .or_else(|| {
                if mode == LaunchMode::ActiveScene {
                    return None;
                }
                self.images.active?;
                self.tabs
                    .get(self.active)
                    .filter(|t| !t.is_model)
                    .or_else(|| self.tabs.get(self.model_return?).filter(|t| !t.is_model))
            })
            .context("Сцена не открыта")?;
        if self.player.is_some() {
            return Ok((tab, None, false));
        }
        let project = Manifest::read(&self.manifest_path)?;
        let menu = mode == LaunchMode::Project
            && project.game.is_some()
            && project.settings.play_from_menu
            && !tab.document.is_character_scene();
        Ok((tab, project.game, menu))
    }

    /// The saved scene is the best source of truth when the tab has no
    /// unsaved changes; this keeps native scene data and avoids a temporary
    /// snapshot. Dirty or unsaved new scenes still use the snapshot preview.
    pub(super) fn play_scene_path(&self, tab: &Tab) -> Option<PathBuf> {
        if tab.dirty() {
            return None;
        }
        let path = tab.path.as_ref()?;
        let absolute = resolve_asset(&self.root, path).ok()?;
        absolute.is_file().then_some(absolute)
    }

    #[cfg(test)]
    pub(crate) fn preview_snapshot(&self) -> Result<(tempfile::TempDir, PathBuf)> {
        let tab = self.active_scene().context("Сцена не открыта")?;
        player::snapshot(&self.root, &tab.document)
    }

    pub(super) fn stop_player(&mut self) -> bool {
        let Some(mut player) = self.play.take() else {
            return false;
        };
        player.stop();
        // Consume an atomic send even if F5 closed before the next timer tick.
        if let Some(hair) = &mut player.hair {
            hair.poll(self);
        }
        true
    }

    pub fn check_player(&mut self) -> bool {
        let Some(mut player) = self.play.take() else {
            return false;
        };
        let exited = player.exited();
        let received = player
            .hair
            .as_mut()
            .is_some_and(|session| session.poll(self));
        if !exited {
            self.play = Some(player);
        }
        exited || received
    }
}
