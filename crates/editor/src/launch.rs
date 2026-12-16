use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};

pub const USAGE: &str = "Usage: astrae-editor [--manager | [--project] PROJECT] [--open ASSET_RELATIVE_SCENE] [--player EXE] [--ui-scale FACTOR]";

#[derive(Debug, Default)]
pub struct Launch {
    pub project: Option<PathBuf>,
    pub scene: Option<PathBuf>,
    pub player: Option<PathBuf>,
    pub zoom: Option<f32>,
    pub help: bool,
}

impl Launch {
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self> {
        let mut launch = Self::default();
        let mut manager = false;
        while let Some(flag) = args.next() {
            let value = || format!("missing value after {}", flag.to_string_lossy());
            match flag.to_str() {
                Some("--manager") => manager = true,
                Some("--project") => {
                    ensure!(launch.project.is_none(), "specify one project");
                    launch.project = Some(args.next().with_context(value)?.into());
                }
                Some("--open") => launch.scene = Some(args.next().with_context(value)?.into()),
                Some("--player") => launch.player = Some(args.next().with_context(value)?.into()),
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
