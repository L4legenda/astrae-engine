use super::{Instrument, Note, RATE, Score, Stereo, Track, studio::Progress};
use anyhow::{Result, ensure};
use std::f32::consts::{PI, TAU};

struct Noise(u32);
impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / 8388608. - 1.
    }
}
fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

fn voice(
    mix: &mut [Stereo],
    track: &Track,
    note: &Note,
    offset: usize,
    len: usize,
    looping: bool,
    seed: u32,
) {
    use Instrument::*;
    let kind = track.instrument;
    let frequency = 440. * 2.0_f64.powf((note.pitch as f64 - 69.) / 12.);
    let mut noise = Noise(seed);
    let phase = noise.next() * PI;
    let gain = track.gain * note.velocity;
    let pan = [
        gain * (1. - track.pan).sqrt(),
        gain * (1. + track.pan).sqrt(),
    ];
    let duration = len as f32 / RATE as f32;
    let (attack, release) = match kind {
        Air | Drone | Metal => (duration * 0.46, duration * 0.48),
        Pad => (duration.min(4.) * 0.39, duration * 0.40),
        Strings => (0.22, 0.42),
        Bass => (0.015, 0.07),
        Piano => (0.014, 0.51),
        Kick | Snare | Hat => (0.001, 0.026),
        _ => (0.005, 0.184),
    };
    let attack = (attack * RATE as f32).min(len as f32 * 0.49);
    let release = (release * RATE as f32).min(len as f32 * 0.49);
    let mut lp = 0.;
    let mut slow = 0.;
    let mut prev = 0.;
    let length = if looping {
        len
    } else {
        len.min(mix.len() - offset)
    };
    let dt = std::f64::consts::TAU * frequency / RATE as f64;
    let mut index = offset;
    for i in 0..length {
        if index == mix.len() {
            index = 0;
        }
        let t = i as f32 / RATE as f32;
        let env = ease(i as f32 / attack) * ease((len - 1 - i) as f32 / release);
        let w = (dt * i as f64 % std::f64::consts::TAU) as f32;
        let sample = match kind {
            Piano => {
                let detune = t * frequency as f32 * 0.0051;
                let hammer = (1. + 0.32 * note.velocity) * (-1.58 * t).exp();
                let body = 0.66 * w.sin() + 0.34 * (w + detune).sin();
                let strings = 0.47 * (2. * w + 0.35 + detune * 0.45).sin()
                    + 0.20 * (3. * w + detune * 1.2).sin()
                    + 0.11 * (4. * w + detune * 2.8).sin();
                0.78 * (body * (-t * (0.62 + frequency as f32 * 0.0016)).exp()
                    + strings * hammer
                    + 0.045 * noise.next() * (-50. * t).exp())
            }
            Pluck => {
                0.81 * (w.sin()
                    + 0.41 * (2. * w).sin()
                    + 0.22 * (3. * w).sin()
                    + 0.14 * (5. * w).sin())
                    * (-4.8 * t).exp()
            }
            Bell => {
                0.59 * ((w + 0.12 * (3.1 * t).sin()).sin()
                    + 0.36 * (2. * w + 0.88 * t).sin()
                    + 0.19 * (4. * w + 7.7 * t).sin() * (-2. * t).exp())
                    * (-0.83 * t).exp()
            }
            Strings | Pad | Drone => {
                let drift = 0.37 * (1.05 * t + phase).sin() + 0.16 * (0.61 * t).sin();
                let w = w + drift;
                let ensemble = 0.60 * w.sin()
                    + 0.25 * (w + 1.05 * t + phase).sin()
                    + 0.24 * (w - 0.73 * t).sin();
                let harmonics =
                    0.29 * (2. * w + 0.44).sin() + 0.14 * (3. * w + 0.35 * t.sin()).sin();
                match kind {
                    Strings => {
                        0.53 * (ensemble
                            + harmonics
                            + 0.13 * (4. * w + 1.2 * t).sin()
                            + 0.11 * (5. * w).sin()
                            + 0.06 * (7. * w).sin())
                    }
                    Pad => 0.46 * (ensemble + 0.63 * harmonics),
                    _ => {
                        0.65 * (ensemble + harmonics + 0.21 * (w + 0.24 * t + phase).sin())
                            * (0.88 + 0.12 * (0.57 * t).sin())
                    }
                }
            }
            Air => {
                let x = noise.next();
                lp += (x - lp) * 0.104;
                slow += (lp - slow) * 0.016;
                0.93 * (lp - slow + 0.23 * slow + 0.042 * (w + phase).sin())
                    * (0.86 + 0.14 * (t * 0.84 + phase).sin())
            }
            Metal => {
                let u = t / duration;
                let w = w + u * u * 34. + 0.41 * (0.76 * t).sin();
                0.44 * (w.sin()
                    + 0.42 * (w + t * 1.64 + phase).sin()
                    + 0.23 * (2. * w + t * 3.7).sin()
                    + 0.09 * (3. * w + t * 8.13).sin())
            }
            Bass => (1.32 * w.sin() + 0.33 * (2. * w).sin() + 0.17 * (3. * w).sin()).tanh(),
            Kick => {
                let p = TAU * (frequency as f32 * t + 4.5 * (1. - (-33. * t).exp()));
                1.43 * (2.1 * p.sin()).tanh() * (-7. * t).exp()
            }
            Hat | Snare => {
                let x = noise.next();
                let high = x - prev;
                prev = x;
                if kind == Hat {
                    high * (-38. * t).exp()
                } else {
                    (0.57 * high + 0.64 * (w * 4.).sin()) * (-18. * t).exp()
                }
            }
        };
        for (dst, scale) in mix[index].iter_mut().zip(pan) {
            *dst += sample * env * scale;
        }
        index += 1;
    }
}

// Eight coupled delays. The reflection across the mean preserves energy before damping.
fn room(mix: &mut [Stereo], amount: f32, looping: bool) {
    if amount == 0. {
        return;
    }
    let mut lines = [1223, 1433, 1613, 1789, 1999, 2141, 2371, 2671].map(|len| vec![0f32; len]);
    let mut cursor = [0; 8];
    let mut low = [0.; 8];
    let warmup = if looping { RATE * 8 } else { 0 };
    let n = mix.len();
    for i in 0..(warmup + n) {
        let k = (i + n - warmup % n) % n;
        let input = mix[k];
        let mut total = 0.;
        for j in 0..8 {
            low[j] += 0.39 * (lines[j][cursor[j]] - low[j]);
            total += low[j];
        }
        let wet = [
            low[0] - low[2] + low[4] - low[6],
            low[1] - low[3] + low[5] - low[7],
        ];
        for j in 0..8 {
            lines[j][cursor[j]] = input[j % 2] * if j < 4 { 0.22 } else { -0.22 }
                + (0.67 + 0.21 * amount) * (low[j] - total * 0.25);
            cursor[j] += 1;
            if cursor[j] == lines[j].len() {
                cursor[j] = 0;
            }
        }
        if i >= warmup {
            for (v, w) in mix[k].iter_mut().zip(wet) {
                *v += amount * w;
            }
        }
    }
}

/// Synthesize one complete period. Delayed reflections are primed using the end of the dry score.
pub fn render(score: &Score) -> Result<Vec<Stereo>> {
    render_with(score, |_| Ok(()))
}

pub(super) fn render_with(
    score: &Score,
    mut report: impl FnMut(Progress) -> Result<()>,
) -> Result<Vec<Stereo>> {
    score.validate()?;
    let mut mix = vec![[0., 0.]; score.frames()];
    let samples = RATE as f64 * 60. / score.bpm;
    let mut seed = score.seed;
    for (index, track) in score.tracks.iter().enumerate() {
        let span = track.repeat.unwrap_or(score.beats());
        let copies = (score.beats() / span).ceil() as usize;
        for copy in 0..copies {
            for (n, note) in track.notes.iter().enumerate() {
                report(Progress::Synth {
                    track: index,
                    done: copy * track.notes.len() + n,
                    total: copies * track.notes.len(),
                })?;
                let at = note.at + copy as f64 * span;
                let offset = (at * samples).round() as usize;
                if offset >= mix.len() {
                    continue;
                }
                let len = (note.beats * samples).round() as usize;
                seed = seed.wrapping_add(0x9e3779b9);
                voice(&mut mix, track, note, offset, len, score.looping, seed);
            }
        }
    }
    report(Progress::Reverb)?;
    room(&mut mix, score.reverb, score.looping);
    report(Progress::Master)?;
    let mut sum = 0f64;
    let mut peak = 0f32;
    let frames = mix.len();
    for (i, frame) in mix.iter_mut().enumerate() {
        if !score.looping {
            let fade = ease((frames - 1 - i) as f32 / (RATE as f32 * 0.1));
            for v in frame.iter_mut() {
                *v *= fade;
            }
        }
        for &v in frame.iter() {
            peak = peak.max(v.abs());
            sum += f64::from(v).powi(2);
        }
    }
    ensure!(sum.is_finite() && peak > 1e-7, "empty or invalid mix");
    let gain = (0.082 / (sum / (frames * 2) as f64).sqrt() as f32)
        .min(1.24 / peak)
        .min(4.);
    for v in mix.iter_mut().flatten() {
        *v = (*v * gain).tanh();
    }
    Ok(mix)
}
