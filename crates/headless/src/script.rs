use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use astrae_assets::authoring::relative_asset;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Keys, Session};

pub(super) const MAX_TICKS: usize = 1_000_000;

/// One scripted action shared by `--script` and the MCP `input` tool.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub ticks: Option<usize>,
    /// Absolute camera position applied before stepping.
    #[serde(default)]
    pub position: Option<[f32; 3]>,
    /// Absolute camera angles applied before stepping.
    #[serde(default)]
    pub yaw_degrees: Option<f32>,
    #[serde(default)]
    pub pitch_degrees: Option<f32>,
    /// Look rotation applied on every tick, in degrees.
    #[serde(default)]
    pub turn: Option<[f32; 2]>,
    /// PNG file, relative to the output directory, saved after stepping.
    #[serde(default)]
    pub shot: Option<String>,
}

impl Step {
    pub fn ticks(&self) -> usize {
        self.ticks.unwrap_or(1)
    }

    pub fn keys(&self) -> Result<Keys> {
        let mut keys = Keys::parse(&self.keys)?;
        if let Some([yaw, pitch]) = self.turn {
            ensure!(
                yaw.is_finite() && pitch.is_finite(),
                "turn values must be finite"
            );
            keys.yaw_degrees = yaw;
            keys.pitch_degrees = pitch;
        }
        Ok(keys)
    }

    pub fn validate(&self) -> Result<()> {
        self.validated_keys().map(|_| ())
    }

    fn validated_keys(&self) -> Result<Keys> {
        ensure!(self.ticks() <= MAX_TICKS, "too many ticks");
        if let Some(position) = self.position {
            ensure!(
                position.into_iter().all(f32::is_finite),
                "position must be finite"
            );
        }
        if let Some(yaw) = self.yaw_degrees {
            ensure!(yaw.is_finite(), "yaw_degrees must be finite");
        }
        if let Some(pitch) = self.pitch_degrees {
            ensure!(pitch.is_finite(), "pitch_degrees must be finite");
        }
        if let Some(shot) = &self.shot {
            ensure!(
                relative_asset(Path::new(shot)),
                "invalid screenshot path {shot:?}"
            );
        }
        self.keys()
    }

    /// Apply the step to a session and save its screenshot, if any.
    pub fn apply(&self, session: &mut Session, out: Option<&Path>) -> Result<Option<PathBuf>> {
        let keys = self.validated_keys()?;
        let shot = match &self.shot {
            Some(shot) => Some(
                out.context("a scripted screenshot needs an output directory")?
                    .join(shot),
            ),
            None => None,
        };
        session.set_camera(self.position, self.yaw_degrees, self.pitch_degrees)?;
        session.step(keys, self.ticks());
        if let Some(path) = &shot {
            session.screenshot(path)?;
        }
        Ok(shot)
    }
}

/// A script file: either a bare JSON array of steps or `{"steps": [...]}`.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Script {
    Steps(Vec<Step>),
    Document { steps: Vec<Step> },
}

impl Script {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = astrae_io::read(path).with_context(|| format!("reading {}", path.display()))?;
        let script: Self = serde_json::from_slice(&bytes)
            .with_context(|| format!("parsing {}", path.display()))?;
        for (index, step) in script.steps().iter().enumerate() {
            step.validate()
                .with_context(|| format!("step {index} in {}", path.display()))?;
        }
        Ok(script)
    }

    pub fn steps(&self) -> &[Step] {
        match self {
            Self::Steps(steps) | Self::Document { steps } => steps,
        }
    }

    pub(super) fn execute(&self, session: &mut Session, out: &Path) -> Result<ScriptReport> {
        let mut files = Vec::new();
        for step in self.steps() {
            if let Some(path) = step.apply(session, Some(out))? {
                files.push(path.display().to_string());
            }
        }
        Ok(ScriptReport {
            steps: self.steps().len(),
            files,
        })
    }
}

pub(super) struct ScriptReport {
    pub(super) steps: usize,
    pub(super) files: Vec<String>,
}

/// Run a script against an open session.
pub fn run_script(session: &mut Session, script: &Script, out: &Path) -> Result<Value> {
    let report = script.execute(session, out)?;
    Ok(json!({
        "steps": report.steps,
        "files": report.files,
        "state": session.state(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_accepts_list_and_document_forms() {
        let list: Script = serde_json::from_str(
            r#"[{"keys":["W"],"ticks":30,"turn":[5.0,0.0]},{"shot":"a.png"}]"#,
        )
        .unwrap();
        assert_eq!(list.steps().len(), 2);
        let document: Script = serde_json::from_str(r#"{"steps":[{"ticks":2}]}"#).unwrap();
        assert_eq!(document.steps().len(), 1);
        assert!(serde_json::from_str::<Script>(r#"[{"unknown":1}]"#).is_err());
    }

    #[test]
    fn scripted_screenshots_must_stay_inside_the_output_folder() {
        let ok = Step {
            shot: Some("frames/door.png".to_owned()),
            ..Default::default()
        };
        ok.validate().unwrap();
        for bad in ["../escape.png", "C:/tmp/door.png", "/root.png"] {
            let step = Step {
                shot: Some(bad.to_owned()),
                ..Default::default()
            };
            assert!(step.validate().is_err(), "{bad} must be rejected");
        }
    }

    #[test]
    fn invalid_steps_leave_the_session_untouched() {
        let mut session = Session::new(320, 180).unwrap();
        let before = session.state();
        let mut step = Step {
            position: Some([2., 3., 4.]),
            ticks: Some(MAX_TICKS + 1),
            ..Step::default()
        };
        assert!(step.validate().is_err());
        step.ticks = Some(0);
        step.shot = Some("frame.png".into());
        assert!(step.apply(&mut session, None).is_err());
        assert_eq!(session.state(), before);
    }
}
