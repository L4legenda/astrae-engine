#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod browser_ui;
mod components;
mod documents;
mod editor;
mod effects;
mod files;
mod images;
mod launch;
mod mcp;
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
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--mcp-worker")
    {
        return mcp::worker::run();
    }
    #[cfg(windows)]
    {
        // Keep diagnostics in the invoking terminal without allocating a console on desktop launch.
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        if std::io::stderr().as_raw_handle().is_null() {
            // SAFETY: ATTACH_PARENT_PROCESS is a documented process selector.
            unsafe { AttachConsole(u32::MAX) };
        }
    }
    let result = run();
    #[cfg(windows)]
    if let Err(error) = &result {
        use std::os::windows::io::AsRawHandle;
        if std::io::stderr().as_raw_handle().is_null() {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn MessageBoxW(
                    owner: isize,
                    text: *const u16,
                    title: *const u16,
                    flags: u32,
                ) -> i32;
            }
            let text: Vec<_> = format!("{error:#}\0").encode_utf16().collect();
            let title: Vec<_> = "Astrae Editor\0".encode_utf16().collect();
            // SAFETY: Both buffers are nul-terminated and live for the entire call.
            unsafe { MessageBoxW(0, text.as_ptr(), title.as_ptr(), 0x10) };
        }
    }
    result
}

fn run() -> Result<()> {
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
    app::run(
        mode,
        player,
        launch.zoom,
        launch.profile_frames.as_deref(),
        launch.mcp,
        None,
    )
}

#[cfg(test)]
#[path = "../../../ai-tests/editor/checks.rs"]
mod checks;
