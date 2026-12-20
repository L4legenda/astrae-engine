use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};

pub const USAGE: &str = "Usage: astrae-editor [--manager | [--project] PROJECT] [--mcp] [--open ASSET_RELATIVE_PATH] [--player EXE] [--ui-scale FACTOR] [--profile-frames FILE]";

pub fn default_player() -> Result<PathBuf> {
    Ok(find_player(
        &std::env::current_exe()?,
        std::env::var_os("PATH"),
    ))
}

fn find_player(editor: &Path, path: Option<OsString>) -> PathBuf {
    let name = format!("astrae{}", std::env::consts::EXE_SUFFIX);
    let beside = editor.with_file_name(&name);
    if let Some(profile) = editor.parent()
        && matches!(
            profile.file_name().and_then(OsStr::to_str),
            Some("debug" | "release")
        )
        && let Some(target) = profile.parent()
    {
        for profile in ["release", "debug"] {
            let candidate = target.join(profile).join(&name);
            if candidate.is_file() {
                return candidate;
            }
        }
    } else if beside.is_file() {
        return beside;
    }
    if let Some(path) = path {
        for directory in std::env::split_paths(&path) {
            let candidate = directory.join(&name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    beside
}

#[derive(Debug, Default)]
pub struct Launch {
    pub project: Option<PathBuf>,
    pub scene: Option<PathBuf>,
    pub player: Option<PathBuf>,
    pub zoom: Option<f32>,
    pub help: bool,
    pub mcp: bool,
    pub profile_frames: Option<PathBuf>,
}

impl Launch {
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self> {
        let mut launch = Self::default();
        let mut manager = false;
        while let Some(flag) = args.next() {
            let value = || format!("missing value after {}", flag.to_string_lossy());
            match flag.to_str() {
                Some("--manager") => manager = true,
                Some("--mcp") => launch.mcp = true,
                Some("--project") => {
                    ensure!(launch.project.is_none(), "specify one project");
                    launch.project = Some(args.next().with_context(value)?.into());
                }
                Some("--open") => launch.scene = Some(args.next().with_context(value)?.into()),
                Some("--player") => launch.player = Some(args.next().with_context(value)?.into()),
                Some("--profile-frames") => {
                    ensure!(
                        launch.profile_frames.is_none(),
                        "specify one frame profile file"
                    );
                    launch.profile_frames = Some(args.next().with_context(value)?.into());
                }
                Some("--ui-scale") => {
                    let factor = args.next().with_context(value)?.to_string_lossy().parse()?;
                    ensure!(
                        (0.75..=2.0).contains(&factor),
                        "UI scale must be in 0.75..=2"
                    );
                    launch.zoom = Some(factor);
                }
                Some("--help" | "-h") => {
                    launch.help = true;
                    return Ok(launch);
                }
                Some(path) if !path.starts_with('-') && launch.project.is_none() => {
                    launch.project = Some(flag.into());
                }
                None if launch.project.is_none() => launch.project = Some(flag.into()),
                _ => bail!("unknown option {}", flag.to_string_lossy()),
            }
        }
        ensure!(
            !manager || (launch.project.is_none() && launch.scene.is_none()),
            "--manager cannot be combined with --project or --open"
        );
        Ok(launch)
    }

    pub fn direct_project(&self, current_dir: &Path) -> Option<PathBuf> {
        self.project
            .clone()
            .or_else(|| self.scene.as_ref().map(|_| current_dir.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn prefers_the_release_player_and_falls_back_to_debug_then_path() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("custom-target");
        let debug = target.join("debug");
        let release = target.join("release");
        let installed = root.path().join("bin");
        for directory in [&debug, &release, &installed] {
            fs::create_dir_all(directory).unwrap();
        }
        let path = std::env::join_paths([&installed]).unwrap();
        let name = format!("astrae{}", std::env::consts::EXE_SUFFIX);
        let debug_player = debug.join(&name);
        let release_player = release.join(&name);
        let installed_player = installed.join(&name);
        let debug_editor = debug.join("astrae-editor");
        let release_editor = release.join("astrae-editor");
        let installed_editor = installed.join("astrae-editor");
        assert_eq!(find_player(&debug_editor, None), debug_player);
        fs::write(&installed_player, []).unwrap();
        assert_eq!(
            find_player(&debug_editor, Some(path.clone())),
            installed_player
        );
        fs::write(&debug_player, []).unwrap();
        assert_eq!(find_player(&debug_editor, Some(path.clone())), debug_player);
        assert_eq!(
            find_player(&release_editor, Some(path.clone())),
            debug_player
        );
        fs::write(&release_player, []).unwrap();
        assert_eq!(
            find_player(&debug_editor, Some(path.clone())),
            release_player
        );
        assert_eq!(find_player(&release_editor, Some(path)), release_player);
        assert_eq!(find_player(&installed_editor, None), installed_player);
    }

    #[test]
    fn routes_manager_and_direct_editor_launches() {
        let parse = |args: &[&str]| Launch::parse(args.iter().map(OsString::from));
        let cwd = Path::new("cwd");
        assert!(parse(&[]).unwrap().direct_project(cwd).is_none());
        let manager = parse(&["--manager", "--ui-scale", "1.25", "--player", "player"]).unwrap();
        assert!(manager.direct_project(cwd).is_none());
        assert_eq!(manager.zoom, Some(1.25));
        assert_eq!(manager.player, Some("player".into()));
        assert_eq!(
            parse(&["--open", "main.scene"])
                .unwrap()
                .direct_project(cwd),
            Some(cwd.into())
        );
        assert_eq!(
            parse(&["--project", "project"])
                .unwrap()
                .direct_project(cwd),
            Some("project".into())
        );
        for args in [
            vec!["project.astraengine"],
            vec!["--project", "project.astraengine"],
        ] {
            assert_eq!(
                parse(&args).unwrap().direct_project(cwd),
                Some("project.astraengine".into())
            );
        }
        assert!(parse(&["--manager", "--open", "main.scene"]).is_err());
        assert!(parse(&["--manager", "--project", "project"]).is_err());
    }
}
