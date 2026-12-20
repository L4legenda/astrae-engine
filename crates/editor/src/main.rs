mod app;
mod browser_ui;
mod components;
mod editor;
mod effects;
mod files;
mod launch;
mod model_preview;
mod navigation;
mod preview;
mod project_manager;
mod project_manifest;
mod selection;
mod selection_outline;
mod sidebar;
mod theme;
mod thumbnails;
mod transform;
mod transform_panel;
mod tree_drag;
mod tree_order;
mod ui;
mod view;

use anyhow::Result;
use app::{Mode, Workspace};
use project_manager::{Manager, Project, Store};

fn main() -> Result<()> {
    let launch = launch::Launch::parse(std::env::args_os().skip(1))?;
    if launch.help {
        println!("{}", launch::USAGE);
        return Ok(());
    }
    let player = launch
        .player
        .as_deref()
        .map(|path| path.canonicalize())
        .transpose()?;
    let cwd = std::env::current_dir()?;
    let mode = if let Some(path) = launch.direct_project(&cwd) {
        let project = Project::open(&path)?;
        let mut workspace = Workspace::open(&project, player.clone(), launch.scene)?;
        if let Err(error) = Store::local().and_then(|store| store.remember(&project)) {
            workspace.editor.status = format!("Не удалось сохранить недавний проект: {error:#}");
        }
        Mode::Workspace(Box::new(workspace))
    } else {
        Mode::Manager(Box::new(Manager::new(cwd)))
    };
    app::run(mode, player, launch.zoom, launch.profile_frames.as_deref())
}

#[cfg(test)]
#[path = "../../../ai-tests/editor/checks.rs"]
mod checks;
