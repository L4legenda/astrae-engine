//! Headless music authoring. Only music_render writes to disk.
use super::{Failure, Outcome, Server, base64, text_content};
use anyhow::{Context, Result, ensure};
use astrae_music::{Draft, RATE, Score, render, studio, write_wav};
use schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(super) struct Studio(PathBuf);

impl Server {
    pub fn music(root: &Path) -> Result<Self> {
        let root = root
            .canonicalize()
            .context("music output directory not found")?;
        ensure!(root.is_dir(), "music root must be a directory");
        Ok(Self {
            music: Some(Studio(root)),
            ..Self::default()
        })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Catalog {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadScore {
    /// Name previously passed to music_render.
    name: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Source {
    /// A complete score with editable notes.
    Score(Score),
    /// Generate a score directly from style and seed.
    Draft(Draft),
    /// Reuse the score in a named output directory.
    Saved(String),
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Preview {
    source: Source,
    /// Start in seconds. A looping preview can cross the seam.
    start: Option<f64>,
    /// Between 0.1 and 12 seconds. Default 8.
    seconds: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Render {
    /// New directory name, 1..64 letters, digits, spaces, hyphens and underscores.
    name: String,
    source: Source,
}

fn tool<T: JsonSchema>(name: &str, description: &str, write: bool) -> Value {
    let mut schema = serde_json::to_value(schema_for!(T)).unwrap();
    schema.as_object_mut().unwrap().remove("$schema");
    json!({"name":name,"description":description,"inputSchema":schema,
        "annotations":{"readOnlyHint":!write,"destructiveHint":false,"openWorldHint":false}})
}

pub(super) fn tools() -> Vec<Value> {
    vec![
        tool::<Catalog>(
            "music_catalog",
            "List instruments, conventions, styles and an editable example.",
            false,
        ),
        tool::<Draft>(
            "music_compose",
            "Compose a deterministic instrumental draft. Returns a score with tracks and MIDI notes, ready to edit. Does not write files.",
            false,
        ),
        tool::<Preview>(
            "music_preview",
            "Audition a draft, custom score or saved track as inline stereo WAV. Example source: {\"draft\":{\"style\":\"night_room\"}}.",
            false,
        ),
        tool::<Render>(
            "music_render",
            "Render a new track.wav and score.json in a fresh directory under the music root. Pass source as {score: ...}, {draft: ...} or {saved: name}. Never overwrites.",
            true,
        ),
        tool::<ReadScore>(
            "music_read",
            "Read a saved score by directory name. Edit the returned score and render it under a new name.",
            false,
        ),
    ]
}

fn catalog() -> Value {
    json!({
        "styles":["quiet_piano","suspense","night_room","pulse"],
        "instruments":{
            "piano":"soft synthetic keys","pluck":"short bright strings","bell":"metallic chime",
            "strings":"bowed ensemble","pad":"warm sustained chord","drone":"low beating tones",
            "air":"filtered ventilation noise","metal":"slowly bending resonances",
            "bass":"saturated bass","kick":"pitched drum","snare":"noisy drum","hat":"bright tick"
        },
        "timing":"4/4. at and beats are quarter notes, starting at 0. MIDI 60 = middle C. Overlap for chords. Set repeat on a track to repeat a pattern every N beats.",
        "limits":"30..200 bpm, 1..128 bars, up to 300s, 24 tracks, 16384 expanded notes, average 16 voices. Minimum note 1/32 beat.",
        "example":{"score":{"bpm":60,"bars":2,"looping":true,"reverb":0.6,"tracks":[
            {"instrument":"drone","repeat":4,"notes":[{"at":0,"beats":6,"pitch":38}]},
            {"instrument":"piano","gain":0.65,"notes":[{"at":0.5,"pitch":65,"beats":3},{"at":3,"pitch":64,"beats":3},{"at":5.5,"pitch":57,"beats":3.5}]}
        ]}}
    })
}

fn summary(score: &Score) -> Value {
    json!({"seconds":score.seconds(),"frames":score.frames(),"sample_rate":RATE,"channels":2,"looping":score.looping})
}

impl Studio {
    fn read(&self, name: &str) -> Result<Score> {
        studio::validate_name(name)?;
        let path = self.0.join(name).join("score.json").canonicalize()?;
        ensure!(
            path.starts_with(&self.0) && path.is_file(),
            "expected a score inside the music root"
        );
        studio::read_score(&path)
    }

    fn resolve(&self, source: Source) -> Result<Score> {
        match source {
            Source::Draft(d) => d.compose(),
            Source::Saved(name) => self.read(&name),
            Source::Score(s) => {
                s.validate()?;
                Ok(s)
            }
        }
    }

    fn preview(&self, p: Preview) -> Result<Value> {
        let score = self.resolve(p.source)?;
        let start = p.start.unwrap_or(0.);
        let duration = p.seconds.unwrap_or(8.);
        ensure!(
            (0.1..=12.).contains(&duration),
            "preview seconds must be 0.1..12"
        );
        ensure!(
            (0.0..score.seconds()).contains(&start),
            "preview start outside track"
        );
        let audio = render(&score)?;
        let first = ((start * RATE as f64) as usize).min(audio.len() - 1);
        let count = (duration * RATE as f64).round() as usize;
        let count = if score.looping {
            count
        } else {
            count.min(audio.len() - first)
        };
        let clip: Vec<_> = audio
            .iter()
            .cycle()
            .skip(first)
            .take(count)
            .copied()
            .collect();
        let mut wav = vec![];
        write_wav(&mut wav, &clip, false)?;
        let mut info = summary(&score);
        info["preview_seconds"] = json!(count as f64 / RATE as f64);
        let mut content = text_content(&info);
        content
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"audio","mimeType":"audio/wav","data":base64(&wav)}));
        Ok(content)
    }

    fn save(&self, args: Render) -> Result<Value> {
        let score = self.resolve(args.source)?;
        let result = studio::save(&self.0, &args.name, &score, |_| Ok(()))?;
        let dest = result.directory;
        let mut info = summary(&score);
        info["name"] = json!(args.name);
        info["wav"] = json!(dest.join("track.wav"));
        info["score_path"] = json!(dest.join("score.json"));
        info["peak"] = json!(result.peak);
        Ok(text_content(&info))
    }

    pub(super) fn call(&self, name: &str, arguments: Value) -> Outcome {
        fn parse<T: serde::de::DeserializeOwned>(v: Value) -> std::result::Result<T, Failure> {
            serde_json::from_value(v).map_err(|e| Failure::invalid_params(e.to_string()))
        }
        let score_content = |s: Score| text_content(&json!({"score":s,"audio":summary(&s)}));
        let result = match name {
            "music_catalog" => {
                let _: Catalog = parse(arguments)?;
                Ok(text_content(&catalog()))
            }
            "music_compose" => parse::<Draft>(arguments)?.compose().map(score_content),
            "music_preview" => self.preview(parse(arguments)?),
            "music_render" => self.save(parse(arguments)?),
            "music_read" => self
                .read(&parse::<ReadScore>(arguments)?.name)
                .map(score_content),
            _ => {
                return Err(Failure::invalid_params(format!(
                    "unknown music tool {name:?}"
                )));
            }
        };
        Ok(match result {
            Ok(content) => json!({"content":content,"isError":false}),
            Err(e) => json!({"content":[{"type":"text","text":format!("{e:#}")}],"isError":true}),
        })
    }
}
