//! F5 orchestration: cook modified assets, choose the player and track the preview.
use super::*;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
enum LaunchMode {
    Project,
    ActiveScene,
    RemoteScene,
}

struct PlayRequest {
    tab: u64,
    revision: u64,
    saved: Option<PathBuf>,
    menu: bool,
    game: Option<String>,
}

pub(super) struct AssetBuild {
    task: images::Task<astrae_assets::images::CookReport>,
    launch: Option<PlayRequest>,
    progress: Option<Arc<AtomicU8>>,
}

impl Editor {
    pub fn playing(&self) -> bool {
        self.playing_scene().is_some()
    }

    pub(crate) fn preparing_play(&self) -> bool {
        self.build
            .as_ref()
            .is_some_and(|build| build.launch.is_some())
    }

    pub(crate) fn playing_scene(&self) -> Option<(u64, u64, bool)> {
        self.play.as_ref().map(PreviewProcess::source).or_else(|| {
            let request = self.build.as_ref()?.launch.as_ref()?;
            Some((
                request.tab,
                request.revision,
                !request.menu && request.saved.is_none(),
            ))
        })
    }

    pub fn toggle_play(&mut self) -> Result<()> {
        self.toggle_preview(LaunchMode::Project)
    }

    pub(crate) fn toggle_active_scene(&mut self) -> Result<()> {
        self.toggle_preview(LaunchMode::ActiveScene)
    }

    // Remote scene inspection must not compile arbitrary project code.
    pub(crate) fn toggle_scene_preview(&mut self) -> Result<()> {
        self.toggle_preview(LaunchMode::RemoteScene)
    }

    pub(super) fn preview_progress(&self) -> Option<String> {
        let n = self
            .build
            .as_ref()?
            .progress
            .as_ref()?
            .load(Ordering::Relaxed);
        Some(format!("Подготовка игры… {n}%"))
    }

    fn toggle_preview(&mut self, mode: LaunchMode) -> Result<()> {
        if crate::mcp::inspect::synthetic() {
            crate::mcp::inspect::block("Для запуска игры используйте scene_play");
            anyhow::bail!("Для запуска игры используйте scene_play")
        }
        if self.stop_player() {
            return Ok(());
        }
        if let Some(build) = &mut self.build {
            if build.launch.take().is_some() {
                self.status = "Запуск отменён".into();
                return Ok(());
            }
            anyhow::bail!("Дождитесь сборки ресурсов");
        }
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
        let (game, menu) = if self.player.is_none() {
            let project = Manifest::read(&self.manifest_path)?;
            let menu = mode == LaunchMode::Project
                && project.game.is_some()
                && project.settings.play_from_menu
                && !tab.document.is_character_scene();
            (project.game, menu)
        } else {
            (None, false)
        };
        self.prepare_build(
            Some(PlayRequest {
                menu,
                game,
                tab: tab.id,
                revision: tab.draft_revision(),
                saved: self.play_scene_path(tab),
            }),
            mode != LaunchMode::RemoteScene,
        )
    }

    #[cfg(test)]
    pub(super) fn build_images(&mut self) -> Result<()> {
        self.prepare_build(None, false)
    }

    fn prepare_build(&mut self, launch: Option<PlayRequest>, interactive: bool) -> Result<()> {
        ensure!(
            self.build.is_none() && !self.building_game(),
            "Сборка уже выполняется"
        );
        ensure!(
            !self
                .images
                .tabs
                .iter()
                .any(|tab| tab.saving() || tab.dirty()),
            "Сохраните изменённые изображения перед сборкой"
        );
        let root = self.root.clone();
        let dir = self
            .manifest_path
            .parent()
            .context("Нет папки проекта")?
            .to_owned();
        let game = launch
            .as_ref()
            .and_then(|r| r.game.clone())
            .filter(|_| interactive && dir.join("Cargo.toml").is_file());
        let progress = game.as_ref().map(|_| Arc::new(AtomicU8::new(0)));
        let counter = progress.clone();
        let cook = move || {
            let report = {
                let _lock = transfer::Lock::idle(&root)?;
                astrae_assets::images::cook_assets(&root)?
            };
            if let (Some(id), Some(counter)) = (game, counter) {
                game_build::preview(&dir, &crate::launch::default_player()?, &id, &counter)?;
            }
            Ok(report)
        };
        if let Some(ctx) = &self.images.wake {
            self.build = Some(AssetBuild {
                task: images::Task::spawn(Some(ctx), cook),
                launch,
                progress,
            });
            self.status = "Сборка ресурсов…".into();
        } else {
            cook()?;
            if let Some(request) = launch {
                self.start_player(request)?;
            }
        }
        Ok(())
    }

    pub(super) fn poll_build(&mut self) {
        self.poll_game_build();
        let Some(result) = self.build.as_ref().and_then(|build| build.task.poll()) else {
            return;
        };
        let launch = self.build.take().and_then(|build| build.launch);
        let result = result.and_then(|report| {
            self.status = format!(
                "Собрано изображений · {}   Без изменений · {}",
                report.built, report.reused
            );
            if let Some(request) = launch {
                self.start_player(request)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            self.status = format!("{error:#}");
            self.dialog = Some(Dialog::Report(vec![self.status.clone()]));
        }
    }

    fn start_player(&mut self, request: PlayRequest) -> Result<()> {
        let process = {
            let tab = self
                .tabs
                .iter()
                .find(|tab| tab.id == request.tab && !tab.is_model)
                .context("Сцена закрыта")?;
            ensure!(
                tab.draft_revision() == request.revision
                    && (request.saved.is_none() || self.play_scene_path(tab) == request.saved),
                "Сцена изменилась во время сборки. Запустите её повторно"
            );
            let player = match &self.player {
                Some(player) => player.clone(),
                None => {
                    let player = crate::launch::default_player()?;
                    match request.game {
                        Some(id) => astrae_assets::project::game_player(&player, &id)?,
                        None => player,
                    }
                }
            };
            PreviewProcess::start(
                &player,
                &self.root,
                tab,
                request.saved.as_deref(),
                request.menu,
            )?
        };
        self.play = Some(process);
        Ok(())
    }

    /// The saved scene is the best source of truth when the tab has no
    /// unsaved changes; this keeps native scene data and avoids a temporary
    /// snapshot. Dirty or unsaved new scenes still use the snapshot preview.
    fn play_scene_path(&self, tab: &Tab) -> Option<PathBuf> {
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
