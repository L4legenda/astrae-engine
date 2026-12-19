use std::path::{Path, PathBuf};

use anyhow::{Result, bail, ensure};
use astrae::{benchmark, headless, scenes, scenes::Input, window};
use astrae_assets::Assets;

const USAGE: &str = "Usage: astrae [--scene PATH [--asset-root PATH] | --cook-scene SOURCE.scene OUTPUT.sceneb | --play PATH | --triangle | --benchmark | --headless [OPTIONS]]";

/// Projects with game logic (currently Clinic of Desires) open through the
/// game's own player instead of the generic static scene viewer. The project
/// manifest declares `"game": "clinic"`; asset layout is used as a fallback.
fn clinic_asset_root(root: Option<&Path>, scene: &Path) -> Option<PathBuf> {
    let root = match root {
        Some(root) => root.to_path_buf(),
        None => scene
            .ancestors()
            .find(|ancestor| ancestor.file_name().is_some_and(|name| name == "assets"))?
            .to_path_buf(),
    };
    let root = root.canonicalize().unwrap_or(root);
    let declared = root
        .parent()
        .map(|project| project.join("project.astraengine"))
        .and_then(|manifest| std::fs::read(manifest).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| {
            value
                .get("game")
                .and_then(|game| game.as_str())
                .map(str::to_owned)
        });
    let clinic = match declared.as_deref() {
        Some("clinic" | "clinic-of-desires") => true,
        Some(_) => false,
        None => {
            root.join("levels/doctor_office.scene").is_file()
                && root.join("scenes/character/assembled.glb").is_file()
                && root.join("models/clinic_rooms/materials.json").is_file()
        }
    };
    clinic.then_some(root)
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    let mut assets = Assets::default();
    let path = Path::new("assets/scene.json");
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
            if let Some(asset_root) = clinic_asset_root(root.as_deref(), &scene) {
                return astrae_clinic::run_window(asset_root, Some(scene.clone()), true);
            }
            let runtime = Input::Scene(scene).load_runtime(root.as_deref(), &mut assets)?;
            window::run_runtime(runtime, &mut assets)
        }
        Some("--play") => {
            let path = PathBuf::from(args.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?);
            ensure!(args.next().is_none(), "{USAGE}");
            window::run_runtime(
                Input::Room(path).load_runtime(None, &mut assets)?,
                &mut assets,
            )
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "astrae-clinic-detect-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(directory.join("assets/levels")).unwrap();
        directory
    }

    #[test]
    fn clinic_projects_are_detected_from_manifest_or_asset_layout() {
        let project = scratch("manifest");
        let assets = project.join("assets");
        let scene = assets.join("levels/doctor_office.scene");
        fs::write(&scene, "{}").unwrap();
        fs::write(
            project.join("project.astraengine"),
            r#"{"version":1,"title":"T","asset_root":"assets","game":"clinic"}"#,
        )
        .unwrap();
        assert_eq!(
            clinic_asset_root(Some(&assets), &scene),
            Some(assets.canonicalize().unwrap())
        );
        // Root can also be derived from the scene path under assets/.
        assert_eq!(
            clinic_asset_root(None, &scene),
            Some(assets.canonicalize().unwrap())
        );

        // A different game does not delegate to the clinic player.
        fs::write(
            project.join("project.astraengine"),
            r#"{"version":1,"title":"T","asset_root":"assets","game":"other"}"#,
        )
        .unwrap();
        assert_eq!(clinic_asset_root(Some(&assets), &scene), None);

        // Without a manifest, the clinic asset layout is recognized.
        fs::remove_file(project.join("project.astraengine")).unwrap();
        assert_eq!(clinic_asset_root(Some(&assets), &scene), None);
        fs::create_dir_all(assets.join("scenes/character")).unwrap();
        fs::write(assets.join("scenes/character/assembled.glb"), b"glb").unwrap();
        fs::create_dir_all(assets.join("models/clinic_rooms")).unwrap();
        fs::write(assets.join("models/clinic_rooms/materials.json"), "{}").unwrap();
        assert_eq!(
            clinic_asset_root(Some(&assets), &scene),
            Some(assets.canonicalize().unwrap())
        );

        // An unrelated scene folder stays on the generic player.
        let other = scratch("other");
        let other_assets = other.join("assets");
        let other_scene = other_assets.join("levels/room.scene");
        fs::write(&other_scene, "{}").unwrap();
        assert_eq!(clinic_asset_root(Some(&other_assets), &other_scene), None);

        let _ = fs::remove_dir_all(&project);
        let _ = fs::remove_dir_all(&other);
    }
}
