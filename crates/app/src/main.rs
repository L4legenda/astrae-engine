use std::path::{Path, PathBuf};

use anyhow::{Result, bail, ensure};
use astrae::{benchmark, headless, room, scenes, window};
use astrae_assets::Assets;

const USAGE: &str = "Usage: astrae [--scene PATH [--asset-root PATH] | --cook-scene SOURCE.scene OUTPUT.sceneb | --play PATH | --triangle | --benchmark | --headless [OPTIONS]]";

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    let mut assets = Assets::default();
    let path = Path::new("assets/scene.json");
    match command.as_deref().and_then(std::ffi::OsStr::to_str) {
        None if command.is_none() => window::run(assets.load_scene(path)?, &assets),
        Some("--benchmark") => {
            ensure!(args.next().is_none(), "{USAGE}");
            benchmark::run(assets.load_scene(path)?, &assets)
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
            window::run(scenes::load(&scene, root.as_deref(), &mut assets)?, &assets)
        }
        Some("--play") => {
            let path = PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?);
            ensure!(args.next().is_none(), "{USAGE}");
            window::run_runtime(room::load(&path, &mut assets)?, &assets)
        }
        Some("--cook-scene") => {
            let path = args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?;
            let output = args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?;
            ensure!(args.next().is_none(), "{USAGE}");
            scenes::cook(Path::new(&path), Path::new(&output))
        }
        Some("--triangle") => {
            ensure!(args.next().is_none(), "{USAGE}");
            window::run(scenes::triangle(&mut assets), &assets)
        }
        Some("--headless") => headless::run_cli(args),
        Some("--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}
