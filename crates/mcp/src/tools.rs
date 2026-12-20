use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::files;
use astrae_headless::{self as headless, Input, Kind, Script, Session, Step};
use serde_json::{Value, json};

use crate::{DEFAULT_WIDTH, Server};

impl Server {
    pub(super) fn session(&self) -> Result<&Session> {
        self.session
            .as_ref()
            .context("no scene is open; call scene_open first")
    }

    pub(super) fn session_mut(&mut self) -> Result<&mut Session> {
        self.session
            .as_mut()
            .context("no scene is open; call scene_open first")
    }

    pub(super) fn scene_open(&mut self, args: &Value) -> Result<Value> {
        let path = PathBuf::from(string_arg(args, "path")?);
        let kind = Kind::parse(args.get("kind").and_then(Value::as_str).unwrap_or("auto"))?;
        let asset_root = args
            .get("asset_root")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let width = number_arg::<u32>(args, "width")?.unwrap_or(DEFAULT_WIDTH);
        let height = number_arg::<u32>(args, "height")?
            .unwrap_or_else(|| (u64::from(width) * 9 / 16).max(1) as u32);
        let mut session = Session::new(width, height)?;
        session.load(&Input::file(kind, path), asset_root.as_deref())?;
        let state = session.state();
        self.session = Some(session);
        self.screenshots = 0;
        Ok(text_content(&state))
    }

    pub(super) fn camera_set(&mut self, args: &Value) -> Result<Value> {
        let position = position_arg(args, "position")?;
        let yaw = number_arg::<f32>(args, "yaw_degrees")?;
        let pitch = number_arg::<f32>(args, "pitch_degrees")?;
        ensure!(
            position.is_some() || yaw.is_some() || pitch.is_some(),
            "camera_set needs position, yaw_degrees or pitch_degrees"
        );
        let session = self.session_mut()?;
        session.set_camera(position, yaw, pitch)?;
        Ok(text_content(&session.state()))
    }

    pub(super) fn input(&mut self, args: &Value) -> Result<Value> {
        let mut step: Step = serde_json::from_value(args.clone())
            .context("input expects keys/ticks/turn/position fields")?;
        step.shot = None;
        let session = self.session_mut()?;
        step.apply(session, None)?;
        Ok(text_content(&session.state()))
    }

    pub(super) fn step(&mut self, args: &Value) -> Result<Value> {
        let step = Step {
            ticks: number_arg(args, "ticks")?,
            ..Step::default()
        };
        let session = self.session_mut()?;
        step.apply(session, None)?;
        Ok(text_content(&session.state()))
    }

    pub(super) fn screenshot(&mut self, args: &Value) -> Result<Value> {
        let path = match args.get("path").and_then(Value::as_str) {
            Some(path) => PathBuf::from(path),
            None => {
                self.screenshots += 1;
                let stamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_millis())
                    .unwrap_or_default();
                PathBuf::from("screenshots")
                    .join(format!("astrae-{stamp}-{:04}.png", self.screenshots))
            }
        };
        let width = number_arg::<u32>(args, "width")?;
        let height = number_arg::<u32>(args, "height")?;
        let session = self.session_mut()?;
        session.screenshot_at_size(
            &path,
            width.unwrap_or(session.width()),
            height.unwrap_or(session.height()),
        )?;
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let payload = json!({
            "path": path.display().to_string(),
            "size": [session.width(), session.height()],
            "state": session.state(),
        });
        Ok(json!([
            {"type": "image", "data": base64(&bytes), "mimeType": "image/png"},
            {"type": "text", "text": serde_json::to_string_pretty(&payload)?},
        ]))
    }

    pub(super) fn run_script(&mut self, args: &Value) -> Result<Value> {
        let path = PathBuf::from(string_arg(args, "path")?);
        let out = args
            .get("out")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("screenshots"));
        let script = Script::read(&path)?;
        let session = self.session_mut()?;
        let report = headless::run_script(session, &script, &out)?;
        Ok(text_content(&report))
    }

    pub(super) fn scene_list(&mut self, args: &Value) -> Result<Value> {
        let dir = args
            .get("dir")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let files = list_sources(&dir, 4)?;
        Ok(text_content(&json!({
            "dir": dir.display().to_string(),
            "files": files,
        })))
    }
}

pub(super) fn text_content(value: &Value) -> Value {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    json!([{"type": "text", "text": text}])
}

fn string_arg(args: &Value, name: &str) -> Result<String> {
    args.get(name)
        .and_then(Value::as_str)
        .with_context(|| format!("missing string argument {name:?}"))
        .map(str::to_owned)
}

fn number_arg<T: serde::de::DeserializeOwned>(args: &Value, name: &str) -> Result<Option<T>> {
    let Some(value) = args.get(name).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    serde_json::from_value(value.clone())
        .map(Some)
        .with_context(|| format!("argument {name:?} has the wrong type"))
}

fn position_arg(args: &Value, name: &str) -> Result<Option<[f32; 3]>> {
    let Some(value) = args.get(name).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let position: [f32; 3] = serde_json::from_value(value.clone())
        .with_context(|| format!("argument {name:?} expects [x, y, z]"))?;
    ensure!(
        position.into_iter().all(f32::is_finite),
        "argument {name:?} must be finite"
    );
    Ok(Some(position))
}

/// Recursively collect scene, room and JSON files under `dir`.
pub fn list_sources(dir: &Path, depth: usize) -> Result<Vec<String>> {
    let mut files = Vec::new();
    files::visit_project_entries(dir, depth, |path, entry, kind| {
        if kind.is_file() && files::is_scene_or_json(path) {
            files.push(entry.path().display().to_string());
        }
        Ok(())
    })?;
    files.sort();
    Ok(files)
}

/// Standard base64, used for MCP image content.
pub fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        let packed = (u32::from(chunk[0]) << 16) | (u32::from(second) << 8) | u32::from(third);
        out.push(TABLE[(packed >> 18) as usize & 63] as char);
        out.push(TABLE[(packed >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(packed >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[packed as usize & 63] as char
        } else {
            '='
        });
    }
    out
}
