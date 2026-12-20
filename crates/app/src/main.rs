use std::path::{Path, PathBuf};

use anyhow::{Result, bail, ensure};
use astrae::{benchmark, headless, scenes, scenes::Input, window};
use astrae_assets::Assets;

const USAGE: &str = "Usage: astrae [--scene PATH [--asset-root PATH] | --cook-assets PROJECT.astraengine | --cook-scene SOURCE.scene OUTPUT.sceneb | --play PATH | --triangle | --benchmark | --headless [OPTIONS]]";

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    let mut assets = Assets::default();
    let path = Path::new(scenes::DEFAULT_SCENE);
    match command.as_deref().and_then(std::ffi::OsStr::to_str) {
        None if command.is_none() => {
            window::run(scenes::load(path, None, &mut assets)?, &mut assets)
        }
        Some("--benchmark") => {
            ensure!(args.next().is_none(), "{USAGE}");
            benchmark::run(scenes::load(path, None, &mut assets)?, &assets)
        }
        Some("--scene") => {
            let scene = PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?);
            let root = match args.next() {
                None => None,
                Some(flag) if flag == "--asset-root" => {
                    let root =
                        PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?);
                    ensure!(args.next().is_none(), "{USAGE}");
                    Some(root)
                }
                _ => bail!("{USAGE}"),
            };
            let project = astrae_assets::project::scene_project(&scene, root.as_deref())?;
            if let Some(project) = &project
                && let Some(id) = &project.game
            {
                let game = astrae_assets::project::game_player(&std::env::current_exe()?, id)?;
                let status = std::process::Command::new(game)
                    .arg("--scene")
                    .arg(scene)
                    .arg("--asset-root")
                    .arg(&project.assets)
                    .status()?;
                ensure!(status.success(), "Game {id} exited with {status}");
                return Ok(());
            }
            let runtime = Input::Scene(scene).load_runtime(root.as_deref(), &mut assets)?;
            window::run_configured(
                runtime,
                &mut assets,
                project.map(|p| p.window).unwrap_or_default(),
            )
        }
        Some("--play") => {
            let path = PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?);
            ensure!(args.next().is_none(), "{USAGE}");
            window::run_runtime(
                Input::Room(path).load_runtime(None, &mut assets)?,
                &mut assets,
            )
        }
        Some("--cook-assets") => {
            let project = args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?;
            ensure!(args.next().is_none(), "{USAGE}");
            let report = astrae_assets::images::cook_project(Path::new(&project))?;
            println!(
                "Изображения. Собрано {}. Без изменений {}. Удалено {}.",
                report.built, report.reused, report.removed
            );
            Ok(())
        }
        Some("--cook-scene") => {
            let path = args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?;
            let output = args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?;
            ensure!(args.next().is_none(), "{USAGE}");
            scenes::cook(Path::new(&path), Path::new(&output))
        }
        Some("--triangle") => {
            ensure!(args.next().is_none(), "{USAGE}");
            window::run_runtime(
                Input::Triangle.load_runtime(None, &mut assets)?,
                &mut assets,
            )
        }
        Some("--headless") => headless::run_cli(args),
        Some("--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}
