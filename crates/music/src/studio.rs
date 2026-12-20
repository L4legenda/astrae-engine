//! Common disk format for the editor and the standalone music MCP server.
//! A staging directory exposes progress even when the two run in different processes.
use super::{Score, synth, write_wav};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{BufWriter, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const PREFIX: &str = ".astrae-render-";
const SCORE_LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Progress {
    Synth {
        track: usize,
        done: usize,
        total: usize,
    },
    Reverb,
    Master,
    Writing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub name: String,
    pub progress: Progress,
}

pub fn validate_name(name: &str) -> Result<()> {
    ensure!(
        (1..=64).contains(&name.chars().count())
            && name.trim() == name
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ')),
        "От 1 до 64 букв, цифр, пробелов, дефисов или подчёркиваний"
    );
    let lower = name.to_ascii_lowercase();
    ensure!(
        !matches!(lower.as_str(), "aux" | "prn" | "nul" | "con")
            && !["com", "lpt"]
                .iter()
                .any(|prefix| lower
                    .strip_prefix(prefix)
                    .is_some_and(|end| end.chars().count() == 1
                        && end.starts_with([
                            '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³'
                        ]))),
        "Зарезервированное имя каталога"
    );
    Ok(())
}

pub fn read_score(path: &Path) -> Result<Score> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(SCORE_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= SCORE_LIMIT, "score is too large");
    let score: Score = serde_json::from_slice(&bytes)?;
    score.validate()?;
    Ok(score)
}

/// A process crash can leave a stale staging directory. Never treat it as a song.
pub fn pending(root: &Path) -> Vec<(PathBuf, Job)> {
    let Ok(entries) = root.read_dir() else {
        return vec![];
    };
    entries
        .flatten()
        .filter_map(|entry| {
            if !entry.file_name().to_str()?.starts_with(PREFIX) || !entry.file_type().ok()?.is_dir()
            {
                return None;
            }
            let path = entry.path().join("progress.json");
            let meta = path.symlink_metadata().ok()?;
            if !meta.is_file()
                || meta.len() > 2048
                || meta.modified().ok()?.elapsed().unwrap_or_default() > Duration::from_secs(30)
            {
                return None;
            }
            let job: Job = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            validate_name(&job.name).ok()?;
            Some((entry.path(), job))
        })
        .collect()
}

pub struct Output {
    pub directory: PathBuf,
    pub peak: f32,
}

/// Reports indices in score order. Returning an error cancels before publication.
pub fn save(
    root: &Path,
    name: &str,
    score: &Score,
    mut update: impl FnMut(Progress) -> Result<()>,
) -> Result<Output> {
    validate_name(name)?;
    score.validate()?;
    let directory = root.join(name);
    ensure!(
        !directory.try_exists()?,
        "Имя уже занято. Выберите другое название"
    );
    let stage = tempfile::Builder::new().prefix(PREFIX).tempdir_in(root)?;
    fs::write(stage.path().join("score.json"), serde_json::to_vec(score)?)?;
    let mut last = None;
    let mut report = |progress: Progress| -> Result<()> {
        let now = Instant::now();
        if let Some((prev, time)) = last
            && matches!((prev,progress),(Progress::Synth{track:a,..}, Progress::Synth{track:b,..}) if a==b)
            && now.duration_since(time) < Duration::from_millis(40)
        {
            return Ok(());
        }
        last = Some((progress, now));
        update(progress)?;
        let job = Job {
            name: name.into(),
            progress,
        };
        // Failing to publish optional status must not prevent exporting the audio.
        if let Ok(mut status) = tempfile::NamedTempFile::new_in(stage.path())
            && serde_json::to_writer(status.as_file_mut(), &job).is_ok()
        {
            let _ = status.persist(stage.path().join("progress.json"));
        }
        Ok(())
    };
    let audio = synth::render_with(score, &mut report)?;
    report(Progress::Writing)?;
    write_wav(
        BufWriter::new(fs::File::create(stage.path().join("track.wav"))?),
        &audio,
        score.looping,
    )?;
    let peak = audio.iter().flatten().map(|v| v.abs()).fold(0f32, f32::max);
    update(Progress::Writing)?;
    // Reserve only after synthesis. Move the audio last so library readers always see a full score.
    fs::create_dir(&directory)?;
    if let Err(e) = fs::rename(
        stage.path().join("score.json"),
        directory.join("score.json"),
    ) {
        let _ = fs::remove_dir(&directory);
        return Err(e.into());
    }
    if let Err(e) = fs::rename(stage.path().join("track.wav"), directory.join("track.wav")) {
        let _ = fs::remove_file(directory.join("score.json"));
        let _ = fs::remove_dir(&directory);
        return Err(e.into());
    }
    Ok(Output { directory, peak })
}
