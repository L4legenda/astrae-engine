use super::{Instrument::*, *};

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    QuietPiano,
    Suspense,
    NightRoom,
    Pulse,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub style: Style,
    /// Number of 4/4 bars. Default 8, maximum 128 and 300 seconds.
    pub bars: Option<u16>,
    /// Defaults to the style's tempo.
    pub bpm: Option<f64>,
    /// MIDI root, 36..=48. Default D2 (38).
    pub root: Option<u8>,
    /// Change for different voicings, velocities and timing.
    #[serde(default)]
    pub seed: u32,
}

impl Track {
    fn new(instrument: Instrument, gain: f32, pan: f32) -> Self {
        Self {
            instrument,
            gain,
            pan,
            notes: vec![],
            repeat: None,
        }
    }
    fn push(&mut self, at: f64, beats: f64, pitch: u8, velocity: f32) {
        self.notes.push(Note {
            at,
            beats,
            pitch,
            velocity,
        });
    }
}

impl Draft {
    pub fn compose(&self) -> Result<Score> {
        use Style::*;
        let root = self.root.unwrap_or(38);
        ensure!((36..=48).contains(&root), "root must be 36..48");
        let bars = self.bars.unwrap_or(8);
        ensure!((1..=128).contains(&bars), "bars must be 1..128");
        let (tempo, reverb) = match self.style {
            QuietPiano => (60., 0.42),
            Suspense => (52., 0.62),
            NightRoom => (48., 0.83),
            Pulse => (90., 0.22),
        };
        let mut score = Score {
            bpm: self.bpm.unwrap_or(tempo),
            bars,
            seed: self.seed,
            reverb,
            looping: true,
            tracks: vec![],
        };
        let mut state = self.seed;
        let mut rand = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) as f32 / 16777216.
        };
        let mut harmony = Track::new(Pad, 0.48, -0.14);
        let mut lead = Track::new(Piano, 0.78, 0.13);
        let mut low = Track::new(Drone, 0.54, -0.09);
        let mut detail = Track::new(Metal, 0.19, 0.46);
        let mut air = Track::new(Air, 0.34, 0.13);
        // Root relative to the tonic, then the third, fifth and colour above that root.
        let major = [
            (0, 4, 7, 14),
            (7, 4, 7, 11),
            (4, 3, 7, 10),
            (9, 3, 7, 10),
            (5, 4, 7, 11),
            (0, 4, 7, 9),
            (4, 3, 7, 10),
            (7, 4, 7, 14),
        ];
        let minor = [
            (0, 3, 7, 14),
            (8, 4, 7, 11),
            (5, 3, 7, 14),
            (7, 3, 7, 10),
            (0, 3, 7, 10),
            (3, 4, 7, 14),
            (8, 4, 7, 11),
            (7, 4, 7, 10),
        ];
        if self.style == Pulse {
            lead.instrument = Pluck;
            harmony.instrument = Strings;
            low.instrument = Bass;
        }
        for i in 0..bars {
            let start = f64::from(i) * 4.;
            let index = usize::from(i) % 8;
            let (step, third, fifth, colour) = if self.style == QuietPiano {
                major[index]
            } else {
                minor[index]
            };
            let base = root + step;
            let tones = [
                base + 12,
                base + 12 + third,
                base + 12 + fifth,
                base + 12 + colour,
            ];
            match self.style {
                NightRoom => {
                    let len = score.beats().min(6.8);
                    low.push(start, len, root, 0.73);
                    low.push(
                        start + 1.5,
                        len,
                        root + [7, 7, 8, 7, 5, 3, 2, 7][index],
                        0.48,
                    );
                    harmony.push(start + 0.4, len, base + 12, 0.52);
                    harmony.push(start + 1.2, len, tones[2], 0.29);
                    air.push(start, score.beats().min(8.), root, 0.67 + rand() * 0.25);
                    if index % 2 == 0 {
                        detail.push(
                            start + f64::from(rand()) * 3.,
                            score.beats().min(6.),
                            tones[1] + 12,
                            0.52 + rand() * 0.34,
                        );
                    }
                }
                QuietPiano | Suspense => {
                    let quiet = self.style == QuietPiano;
                    for (j, pitch) in tones[..3].iter().enumerate() {
                        harmony.push(
                            start + j as f64 * 0.09,
                            score.beats().min(4.85),
                            *pitch,
                            0.44 - j as f32 * 0.06,
                        );
                    }
                    lead.push(start, 3.8, base, 0.42);
                    if !quiet {
                        low.push(start, score.beats().min(5.5), root, 0.40);
                    }
                    let phrase = if quiet {
                        [2, 3, 1, 0, 1, 2, 3, 2]
                    } else {
                        [1, 3, 2, 1, 3, 0, 1, 2]
                    };
                    let a = phrase[index];
                    let b = if rand() > 0.49 {
                        (a + 1) % 4
                    } else {
                        (a + 3) % 4
                    };
                    lead.push(
                        start + 0.72 + f64::from(rand()) * 0.13,
                        2.75,
                        tones[a] + if a < 2 { 12 } else { 0 },
                        0.60 + rand() * 0.19,
                    );
                    if quiet || i % 2 == 1 {
                        lead.push(start + 2.48, 2.23, tones[b], 0.48 + rand() * 0.11);
                    }
                    if i % 4 == 0 {
                        detail.push(
                            start + 1.9,
                            score.beats().min(6.),
                            tones[2] + 12,
                            if quiet { 0.30 } else { 0.48 },
                        );
                    }
                }
                Pulse => {
                    for pitch in &tones[..3] {
                        harmony.push(start, 3.85, *pitch, 0.58);
                    }
                    for (k, off) in [0., 0.75, 1.5, 2.75, 3.5].into_iter().enumerate() {
                        low.push(start + off, 0.63, base, 0.91);
                        lead.push(
                            start + off,
                            0.69,
                            tones[([2, 1, 3, 2, 0][k] + index) % 4] + 12,
                            0.72 + rand() * 0.23,
                        );
                    }
                }
            }
        }
        score.tracks = vec![harmony, lead, low, detail, air];
        score.tracks.retain(|t| !t.notes.is_empty());
        if self.style == Pulse {
            for (inst, level, times) in [
                (Kick, 1.1, &[0., 0.75, 1.5, 2.75, 3.5][..]),
                (Snare, 0.52, &[1., 3.][..]),
                (Hat, 0.24, &[0.5, 1.25, 1.75, 2.5, 3.25, 3.75][..]),
            ] {
                let mut t = Track::new(inst, level, 0.);
                t.repeat = Some(4.);
                for &at in times {
                    t.push(at, 0.55, root, 0.77 + rand() * 0.2);
                }
                score.tracks.push(t);
            }
        }
        score.validate()?;
        Ok(score)
    }
}
