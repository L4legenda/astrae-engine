//! Project ids are logical names. Projects cannot nominate arbitrary executable paths.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::path::{Path, PathBuf};
mod window;
pub use window::{PlayerWindow, WindowMode};

pub const MANIFEST: &str = "project.astraengine";
pub fn valid_game_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

/// Search only beside the installed player, never in a project directory or on PATH.
pub fn game_player(player: &Path, id: &str) -> Result<PathBuf> {
    ensure!(valid_game_id(id), "Некорректный идентификатор игры {id}");
    let path = player.with_file_name(format!("astrae-game-{id}{}", std::env::consts::EXE_SUFFIX));
    ensure!(
        path.is_file(),
        "Игра «{id}» не установлена. Ожидается {}",
        path.display()
    );
    Ok(path)
}

#[derive(Deserialize)]
struct Project {
    asset_root: PathBuf,
    game: Option<String>,
    #[serde(default)]
    settings: Settings,
}

#[derive(Deserialize, Default)]
struct Settings {
    #[serde(default)]
    window: PlayerWindow,
}

pub struct SceneProject {
    pub assets: PathBuf,
    pub game: Option<String>,
    pub window: PlayerWindow,
}

pub fn scene_game(scene: &Path, root: Option<&Path>) -> Result<Option<(PathBuf, String)>> {
    Ok(scene_project(scene, root)?.and_then(|p| p.game.map(|id| (p.assets, id))))
}

/// Match the actual asset directory, including custom or nested asset roots.
/// An explicit asset root also covers a temporary scene passed by the editor.
pub fn scene_project(scene: &Path, root: Option<&Path>) -> Result<Option<SceneProject>> {
    let input = root.unwrap_or(scene);
    let path = input
        .canonicalize()
        .with_context(|| format!("opening {}", input.display()))?;
    for dir in path.ancestors().skip(1) {
        let manifest = dir.join(MANIFEST);
        if !manifest.is_file() {
            continue;
        }
        let project: Project = serde_json::from_slice(&std::fs::read(&manifest)?)
            .with_context(|| format!("reading {}", manifest.display()))?;
        ensure!(
            project
                .asset_root
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
            "Invalid project asset root"
        );
        let assets = dir.join(project.asset_root).canonicalize()?;
        if assets.starts_with(dir)
            && if root.is_some() {
                assets == path
            } else {
                path.starts_with(&assets)
            }
        {
            project.settings.window.validate()?;
            return Ok(Some(SceneProject {
                assets,
                game: project.game,
                window: project.settings.window,
            }));
        }
        break;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_window_uses_the_same_project_for_scenes_and_f5_snapshots() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path().join("data/art");
        std::fs::create_dir_all(&assets).unwrap();
        let scene = assets.join("test.scene");
        std::fs::write(&scene, []).unwrap();
        let path = tmp.path().join(MANIFEST);
        std::fs::write(&path, r#"{"asset_root":"data/art"}"#).unwrap();
        let original = scene_project(&scene, None).unwrap().unwrap();
        assert_eq!(original.window, PlayerWindow::default());
        assert!(original.game.is_none());
        std::fs::write(&path, r#"{
            "asset_root":"data/art",
            "settings":{"viewport":{"grid":false},"window":{"width":960,"height":540,"vsync":false,"mode":"fullscreen"}}
        }"#).unwrap();
        let snapshot = scene_project(Path::new("temp.scene"), Some(&assets))
            .unwrap()
            .unwrap();
        let direct = scene_project(&scene, None).unwrap().unwrap();
        assert_eq!(snapshot.window, direct.window);
        assert_eq!(
            snapshot.window,
            PlayerWindow {
                width: 960,
                height: 540,
                vsync: false,
                mode: WindowMode::Fullscreen,
                resizable: true
            }
        );
        assert!(scene_project(&path, None).unwrap().is_none());
        std::fs::write(
            &path,
            r#"{"asset_root":"data/art","settings":{"window":{"width":0}}}"#,
        )
        .unwrap();
        assert!(scene_project(&scene, None).is_err());
    }

    #[test]
    fn launch_is_explicit_and_only_from_the_player_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let assets = dir.join("data/art");
        std::fs::create_dir_all(&assets).unwrap();
        let scene = assets.join("a.scene");
        std::fs::write(&scene, []).unwrap();
        assert!(scene_game(&scene, None).unwrap().is_none());
        std::fs::write(
            dir.join(MANIFEST),
            r#"{"asset_root":"data/art","game":"demo"}"#,
        )
        .unwrap();
        let expected = Some((assets.canonicalize().unwrap(), "demo".to_owned()));
        assert_eq!(scene_game(&scene, None).unwrap(), expected);
        assert_eq!(
            scene_game(Path::new("snapshot"), Some(&assets)).unwrap(),
            expected
        );
        let player = dir.join("astrae");
        for id in ["../demo", "", ".", "a/b", "C:demo", "a b"] {
            assert!(!valid_game_id(id));
        }
        assert!(game_player(&player, "demo").is_err());
        let binary = dir.join(format!("astrae-game-demo{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&binary, []).unwrap();
        assert_eq!(game_player(&player, "demo").unwrap(), binary);
    }
}
