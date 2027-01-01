use std::{fs, path::PathBuf};

#[path = "fixtures/animated.rs"]
pub(crate) mod animated;
#[path = "checks/browser.rs"]
mod browser;
#[path = "checks/dataset.rs"]
mod dataset;
#[path = "checks/deletion.rs"]
mod deletion;
#[path = "checks/external_project.rs"]
pub(crate) mod external_project;
#[path = "checks/import.rs"]
mod import;
#[path = "checks/narrative.rs"]
mod narrative;
#[path = "checks/persistence.rs"]
mod persistence;
#[path = "checks/preview.rs"]
mod preview;
#[path = "checks/project_settings.rs"]
mod project_settings;
#[path = "checks/scenes.rs"]
mod scenes;
#[path = "checks/translations.rs"]
mod translations;
#[path = "checks/viewport.rs"]
mod viewport;

pub(crate) fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets");
    fs::create_dir(&assets).unwrap();
    fs::create_dir(assets.join("models")).unwrap();
    fs::write(
        assets.join("models/crate.glb"),
        include_bytes!("../../assets/crate.glb"),
    )
    .unwrap();
    (dir, assets)
}

/// Layout-only tests inspect the shapes without a GPU renderer.
pub(crate) fn ui_frame(
    ctx: &egui::Context,
    input: egui::RawInput,
    draw: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut output = ctx.run_ui(input, draw);
    output.textures_delta.clear();
    output
}
