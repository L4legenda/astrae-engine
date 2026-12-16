mod app;
mod browser_ui;
mod components;
mod editor;
mod effects;
mod files;
mod launch;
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
use project_manager::{Manager, Project, Store};
use std::path::PathBuf;

use app::{Mode, Workspace};

fn main() -> Result<()> {
    let launch = launch::Launch::parse(std::env::args_os().skip(1))?;
    if launch.help {
        println!("{}", launch::USAGE);
        return Ok(());
    }
    let player = match launch.player.as_deref() {
        Some(path) => path.canonicalize()?,
        None => default_player()?,
    };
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
    app::run(mode, player, launch.zoom)
}

/// Find the player next to the editor (the normal cargo layout), falling back
/// to PATH for installed or bundled editors. The platform executable suffix is
/// applied consistently on Windows, macOS and Linux.
fn default_player() -> Result<PathBuf> {
    let name = format!("astrae{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe()?.with_file_name(&name);
    if beside.is_file() {
        return Ok(beside);
    }
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            let candidate = directory.join(&name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Ok(beside)
}

#[cfg(test)]
#[path = "../../../ai-tests/editor/checks.rs"]
mod checks;
