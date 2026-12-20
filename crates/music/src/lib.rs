//! Deterministic offline instrumental synthesis. No audio device or sample files required.
mod compose;
pub mod studio;
mod synth;
mod wav;
pub use compose::{Draft, Style};
pub use synth::render;
pub use wav::write_wav;

use anyhow::{Result, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const RATE: usize = 44100;
pub type Stereo = [f32; 2];

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Instrument {
    Piano,
    Pluck,
    Bell,
    Strings,
    Pad,
    Drone,
    Air,
    Metal,
    Bass,
    Kick,
    Snare,
    Hat,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Note {
    /// Start in beats from zero, including fractional beats.
    pub at: f64,
    /// Duration in beats. Tails may cross the loop boundary.
    pub beats: f64,
    /// MIDI note number, 24..=96. Middle C is 60.
    pub pitch: u8,
    /// 0..=1. Defaults to 1.
    #[serde(default = "one")]
    pub velocity: f32,
}

fn one() -> f32 {
    1.
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub instrument: Instrument,
    /// Linear level from 0 to 2.
    #[serde(default = "one")]
    pub gain: f32,
    /// -1 left to +1 right.
    #[serde(default)]
    pub pan: f32,
    /// Set to the length of a pattern in beats to repeat it across the score.
    pub repeat: Option<f64>,
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Score {
    /// Quarter notes per minute, 30..=200.
    pub bpm: f64,
    /// Number of 4/4 bars. Maximum duration 300 seconds.
    pub bars: u16,
    /// Controls noise and detuning.
    #[serde(default)]
    pub seed: u32,
    /// Amount of stereo room reverb, 0..=1.
    #[serde(default)]
    pub reverb: f32,
    /// Wrap notes and reverb at the end. Defaults to true.
    #[serde(default = "yes")]
    pub looping: bool,
    pub tracks: Vec<Track>,
}
fn yes() -> bool {
    true
}

impl Score {
    pub fn beats(&self) -> f64 {
        f64::from(self.bars) * 4.
    }
    pub fn seconds(&self) -> f64 {
        self.beats() * 60. / self.bpm
    }
    pub fn frames(&self) -> usize {
        (self.seconds() * RATE as f64).round() as usize
    }

    pub fn validate(&self) -> Result<()> {
        ensure!((30.0..=200.0).contains(&self.bpm), "bpm must be 30..200");
        ensure!(
            (1..=128).contains(&self.bars) && self.seconds() <= 300.,
            "use 1..128 bars and at most 300 seconds"
        );
        ensure!((0.0..=1.0).contains(&self.reverb), "reverb must be 0..1");
        ensure!((1..=24).contains(&self.tracks.len()), "use 1..24 tracks");
        let mut count = 0;
        let mut work = 0.;
        for (i, t) in self.tracks.iter().enumerate() {
            ensure!(
                (0.0..=2.0).contains(&t.gain) && (-1.0..=1.0).contains(&t.pan),
                "track {i}: invalid gain or pan"
            );
            let span = t.repeat.unwrap_or(self.beats());
            ensure!(
                (0.25..=self.beats()).contains(&span),
                "track {i}: repeat must be between 0.25 and the score length"
            );
            ensure!(!t.notes.is_empty(), "track {i}: add notes");
            let copies = (self.beats() / span).ceil() as usize;
            for (j, n) in t.notes.iter().enumerate() {
                ensure!(
                    (0.0..span).contains(&n.at)
                        && (0.03125..=self.beats()).contains(&n.beats)
                        && (24..=96).contains(&n.pitch)
                        && (0.0..=1.0).contains(&n.velocity),
                    "track {i} note {j}: expected 0 <= at < {span}, 1/32..{} beats, MIDI 24..96 and velocity 0..1",
                    self.beats()
                );
                count += copies;
                work += n.beats * copies as f64;
                ensure!(
                    count <= 16384 && work <= self.beats() * 16.,
                    "too many repeated notes or overlapping voices"
                );
            }
        }
        Ok(())
    }
}
