use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use serde_json::json;

use super::{Input, Keys, Script, Session, save_png, script::MAX_TICKS, session::validate_size};

const HEADLESS_USAGE: &str =
    "Usage: astrae --headless [--scene PATH [--asset-root PATH] | --play PATH | --triangle]
       [--out DIR] [--width N] [--height N] [--frames N] [--ticks N]
       [--keys W,A,S,D,SPACE,CTRL,SHIFT,E] [--turn YAW[,PITCH]]
       [--camera X,Y,Z[,YAW[,PITCH]]] [--script FILE]

Renders frames without a window. With --out every rendered frame is saved as
DIR/frame-0000.png and the final state as DIR/state.json. --script replaces
--frames/--keys with a JSON list of steps.";

/// Command-line options for `astrae --headless`.
#[derive(Debug)]
pub struct Options {
    pub input: Input,
    pub asset_root: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub frames: usize,
    pub ticks: usize,
    pub keys: Keys,
    pub turn: [f32; 2],
    pub camera: Option<CameraOverride>,
    pub script: Option<PathBuf>,
    pub help: bool,
}

#[derive(Debug)]
pub struct CameraOverride {
    pub position: [f32; 3],
    pub yaw_degrees: Option<f32>,
    pub pitch_degrees: Option<f32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            input: Input::Scene(PathBuf::from(crate::scenes::DEFAULT_SCENE)),
            asset_root: None,
            out: None,
            width: 1280,
            height: 720,
            frames: 1,
            ticks: 1,
            keys: Keys::default(),
            turn: [0.0, 0.0],
            camera: None,
            script: None,
            help: false,
        }
    }
}

impl Options {
    pub fn parse<Args: Iterator<Item = OsString>>(mut args: Args) -> Result<Self> {
        let mut options = Self::default();
        let mut source_seen = false;
        while let Some(arg) = args.next() {
            let flag = arg
                .to_str()
                .context("arguments must be valid UTF-8")?
                .to_owned();
            match flag.as_str() {
                "--scene" => {
                    options
                        .set_source(Input::Scene(take_path(&mut args, &flag)?), &mut source_seen)?;
                }
                "--play" => {
                    options
                        .set_source(Input::Room(take_path(&mut args, &flag)?), &mut source_seen)?;
                }
                "--triangle" => options.set_source(Input::Triangle, &mut source_seen)?,
                "--asset-root" => options.asset_root = Some(take_path(&mut args, &flag)?),
                "--out" => options.out = Some(take_path(&mut args, &flag)?),
                "--script" => options.script = Some(take_path(&mut args, &flag)?),
                "--width" => options.width = take_number(&mut args, &flag)?,
                "--height" => options.height = take_number(&mut args, &flag)?,
                "--frames" => options.frames = take_number(&mut args, &flag)?,
                "--ticks" => options.ticks = take_number(&mut args, &flag)?,
                "--keys" => options.keys = Keys::parse_list(&take_string(&mut args, &flag)?)?,
                "--turn" => options.turn = parse_turn(&take_string(&mut args, &flag)?)?,
                "--camera" => options.camera = Some(parse_camera(&take_string(&mut args, &flag)?)?),
                "--help" | "-h" => options.help = true,
                other => bail!("unknown --headless option {other:?}\n\n{HEADLESS_USAGE}"),
            }
        }
        options.validate()?;
        Ok(options)
    }

    fn set_source(&mut self, input: Input, seen: &mut bool) -> Result<()> {
        ensure!(
            !*seen,
            "choose only one source: --scene, --play or --triangle"
        );
        *seen = true;
        self.input = input;
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        validate_size(self.width, self.height)?;
        ensure!(self.frames <= 1_000_000, "too many frames");
        ensure!(self.ticks <= MAX_TICKS, "too many ticks");
        ensure!(
            self.asset_root.is_none() || matches!(self.input, Input::Auto(_) | Input::Scene(_)),
            "--asset-root applies to scene sources only"
        );
        if self.script.is_some() {
            ensure!(
                self.keys == Keys::default() && self.turn == [0.0, 0.0] && self.frames == 1,
                "--script replaces --frames, --keys and --turn"
            );
        }
        Ok(())
    }
}

fn take_value<Args: Iterator<Item = OsString>>(args: &mut Args, flag: &str) -> Result<OsString> {
    args.next()
        .with_context(|| format!("{flag} expects a value\n\n{HEADLESS_USAGE}"))
}

fn take_path<Args: Iterator<Item = OsString>>(args: &mut Args, flag: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(take_value(args, flag)?))
}

fn take_string<Args: Iterator<Item = OsString>>(args: &mut Args, flag: &str) -> Result<String> {
    take_value(args, flag)?
        .into_string()
        .map_err(|_| anyhow::anyhow!("{flag} expects a UTF-8 value"))
}

fn take_number<Args, T>(args: &mut Args, flag: &str) -> Result<T>
where
    Args: Iterator<Item = OsString>,
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let text = take_string(args, flag)?;
    text.parse()
        .map_err(|error| anyhow::anyhow!("{flag} expects a number: {error}"))
}

fn parse_turn(text: &str) -> Result<[f32; 2]> {
    let values = numbers(text)?;
    ensure!(
        (1..=2).contains(&values.len()),
        "--turn expects YAW[,PITCH]"
    );
    let yaw = values[0];
    let pitch = values.get(1).copied().unwrap_or(0.0);
    Ok([yaw, pitch])
}

fn parse_camera(text: &str) -> Result<CameraOverride> {
    let values = numbers(text)?;
    ensure!(
        (3..=5).contains(&values.len()),
        "--camera expects X,Y,Z[,YAW[,PITCH]]"
    );
    ensure!(
        values.iter().all(|value| value.is_finite()),
        "--camera values must be finite"
    );
    Ok(CameraOverride {
        position: [values[0], values[1], values[2]],
        yaw_degrees: values.get(3).copied(),
        pitch_degrees: values.get(4).copied(),
    })
}

fn numbers(text: &str) -> Result<Vec<f32>> {
    text.split(',')
        .map(|value| {
            value
                .trim()
                .parse::<f32>()
                .with_context(|| format!("{value:?} is not a number"))
        })
        .collect()
}

/// Run `astrae --headless ...` from the remaining command-line arguments.
pub fn run_cli<Args: Iterator<Item = OsString>>(args: Args) -> Result<()> {
    let options = Options::parse(args)?;
    if options.help {
        println!("{HEADLESS_USAGE}");
        return Ok(());
    }
    run(options)
}

/// Execute parsed headless options.
pub fn run(options: Options) -> Result<()> {
    options.validate()?;
    let mut session = Session::new(options.width, options.height)?;
    session.load(&options.input, options.asset_root.as_deref())?;
    if let Some(camera) = &options.camera {
        session.set_camera(
            Some(camera.position),
            camera.yaw_degrees,
            camera.pitch_degrees,
        )?;
    }
    let mut files = Vec::new();
    let mut scripted = None;
    match &options.script {
        Some(path) => {
            let out = options
                .out
                .clone()
                .unwrap_or_else(|| PathBuf::from("headless"));
            let script = Script::read(path)?;
            let report = script.execute(&mut session, &out)?;
            scripted = Some(report.steps);
            files = report.files;
        }
        None => {
            let keys = Keys {
                yaw_degrees: options.turn[0],
                pitch_degrees: options.turn[1],
                ..options.keys
            };
            for frame in 0..options.frames {
                session.step(keys, options.ticks);
                let pixels = session.render()?;
                if let Some(out) = &options.out {
                    let path = out.join(format!("frame-{frame:04}.png"));
                    save_png(&path, &pixels, options.width, options.height)?;
                    files.push(path.display().to_string());
                }
            }
        }
    }
    let state = session.state();
    if let Some(out) = &options.out {
        std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
        let path = out.join("state.json");
        std::fs::write(&path, serde_json::to_vec_pretty(&state)?)
            .with_context(|| format!("writing {}", path.display()))?;
        files.push(path.display().to_string());
    }
    let mut summary = json!({
        "source": session.source(),
        "mode": session.mode(),
        "size": [session.width(), session.height()],
        "rendered": session.frames(),
        "files": files,
        "state": state,
    });
    if let Some(steps) = scripted {
        summary["scripted_steps"] = json!(steps);
    }
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_and_turn_parsing() {
        let camera = parse_camera("1, 2, 3").unwrap();
        assert_eq!(camera.position, [1.0, 2.0, 3.0]);
        assert!(camera.yaw_degrees.is_none());
        let camera = parse_camera("1,2,3,90,-10").unwrap();
        assert_eq!(camera.yaw_degrees, Some(90.0));
        assert_eq!(camera.pitch_degrees, Some(-10.0));
        assert!(parse_camera("1,2").is_err());
        assert_eq!(parse_turn("12.5").unwrap(), [12.5, 0.0]);
    }

    #[test]
    fn options_parse_sources_and_reject_conflicts() {
        let options = Options::parse(
            [
                "--scene",
                "assets/main.scene",
                "--width",
                "640",
                "--height",
                "360",
                "--frames",
                "2",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .unwrap();
        assert!(matches!(options.input, Input::Scene(_)));
        assert_eq!(
            (options.width, options.height, options.frames),
            (640, 360, 2)
        );
        assert!(options.out.is_none());
        assert!(
            matches!(Options::default().input, Input::Scene(path) if path == std::path::Path::new("assets/main.scene"))
        );

        let conflict = Options::parse(
            ["--scene", "a.scene", "--play", "b.json"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap_err();
        assert!(conflict.to_string().contains("choose only one source"));
        for bad in [
            vec!["--bogus"],
            vec!["--width", "0"],
            vec!["--scene", "a.scene", "--keys", "Q"],
        ] {
            let outcome = Options::parse(bad.clone().into_iter().map(OsString::from));
            assert!(outcome.is_err(), "{bad:?} must be rejected");
        }
    }
}
