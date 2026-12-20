//! Seekable editor preview. One decoded clip, no sound cache entries or player restarts on scrub.
use super::{Audio, AudioHandle};
use anyhow::{Context, Result, ensure};
use rodio::{ChannelCount, Decoder, Player, SampleRate, Source};
use std::{
    fs::File,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

#[derive(Clone)]
pub struct Clip {
    samples: Arc<Vec<[i16; 2]>>,
    rate: SampleRate,
}

impl Clip {
    /// Decode off the UI thread. Only the selected track needs to be resident.
    pub fn read(path: &Path) -> Result<Self> {
        let mut decoder = Decoder::try_from(File::open(path)?)?;
        let rate = decoder.sample_rate();
        let channels = decoder.channels().get();
        ensure!(matches!(channels, 1 | 2), "Нужна моно- или стереозапись");
        let frames = decoder
            .total_duration()
            .map(|d| (d.as_secs_f64() * rate.get() as f64) as usize);
        let max = 64 * 1024 * 1024;
        ensure!(
            frames.unwrap_or_default() <= max,
            "Слишком длинный файл для предпрослушивания"
        );
        let mut data = Vec::with_capacity(frames.unwrap_or_default().min(16 * 1024 * 1024));
        let pcm = |x: f32| (x.clamp(-1., 1.) * 32767.).round() as i16;
        while let Some(l) = decoder.next() {
            ensure!(
                data.len() < max,
                "Слишком длинный файл для предпрослушивания"
            );
            let r = if channels == 1 {
                l
            } else {
                decoder.next().context("Неполная стереопара")?
            };
            data.push([pcm(l), pcm(r)]);
        }
        ensure!(!data.is_empty(), "В записи нет звука");
        Ok(Self {
            samples: Arc::new(data),
            rate,
        })
    }

    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / self.rate.get() as f64
    }
    pub fn rate(&self) -> u32 {
        self.rate.get()
    }
    pub fn samples(&self) -> &[[i16; 2]] {
        &self.samples
    }
}

pub fn duration(path: &Path) -> Option<f64> {
    Decoder::try_from(File::open(path).ok()?)
        .ok()?
        .total_duration()
        .map(|d| d.as_secs_f64())
}

struct Cursor {
    frame: AtomicUsize,
    repeat: AtomicBool,
}

struct Stream {
    clip: Clip,
    cursor: Arc<Cursor>,
    right: Option<i16>,
}

impl Iterator for Stream {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.right.take() {
            return Some(r as f32 / 32768.);
        }
        let len = self.clip.samples.len();
        let i = self
            .cursor
            .frame
            .fetch_update(Relaxed, Relaxed, |i| {
                if i < len {
                    Some(i + 1)
                } else {
                    self.cursor.repeat.load(Relaxed).then_some(1)
                }
            })
            .ok()?;
        let [l, r] = self.clip.samples[if i < len { i } else { 0 }];
        self.right = Some(r);
        Some(l as f32 / 32768.)
    }
}

impl Source for Stream {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        self.clip.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

pub struct Preview {
    pub handle: AudioHandle,
    cursor: Arc<Cursor>,
    frames: usize,
}

impl Preview {
    pub fn position(&self) -> f32 {
        self.cursor.frame.load(Relaxed) as f32 / self.frames as f32
    }
    pub fn seek(&self, fraction: f32) {
        self.cursor.frame.store(
            ((fraction.clamp(0., 1.) * self.frames as f32) as usize).min(self.frames - 1),
            Relaxed,
        );
    }
    pub fn repeat(&self, repeat: bool) {
        self.cursor.repeat.store(repeat, Relaxed)
    }
}

impl Audio {
    pub fn preview(&self, clip: &Clip, position: f32, gain: f32, repeat: bool) -> Option<Preview> {
        let mixer = self.mixer.as_ref()?;
        // The mixer reads rate and channel count immediately on connection.
        // A fresh empty queue reports mono/48 kHz, even for stereo/44.1 kHz.
        let (player, output) = Player::new();
        player.set_volume(gain.clamp(0., 1.));
        let cursor = Arc::new(Cursor {
            frame: AtomicUsize::new(0),
            repeat: AtomicBool::new(repeat),
        });
        let preview = Preview {
            handle: AudioHandle { player },
            cursor: cursor.clone(),
            frames: clip.samples.len(),
        };
        preview.seek(position);
        preview.handle.player.append(Stream {
            clip: clip.clone(),
            cursor,
            right: None,
        });
        mixer.add(output);
        Some(preview)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport_controls_drive_an_offline_stereo_mixer() {
        let rate = SampleRate::new(44100).unwrap();
        let (mixer, mut output) = rodio::mixer::mixer(ChannelCount::new(2).unwrap(), rate);
        let mut audio = Audio::silent("");
        audio.mixer = Some(mixer);
        let clip = Clip {
            samples: Arc::new(vec![[16384, -8192]; 44100]),
            rate,
        };
        let preview = audio.preview(&clip, 0., 0.5, true).unwrap();
        let mut pump = || output.by_ref().take(4096).collect::<Vec<_>>();
        let frames = pump()
            .chunks_exact(2)
            .filter(|p| *p == [0.25, -0.125])
            .count();
        let consumed = preview.position() * 44100.;
        assert_eq!(frames, 2048);
        assert!(
            (consumed - frames as f32).abs() < 0.01,
            "{frames} frames heard, {consumed} consumed"
        );
        preview.handle.set_paused(true);
        pump();
        let position = preview.position();
        assert!(pump().iter().all(|&x| x == 0.));
        assert_eq!(preview.position(), position);
        preview.seek(0.99);
        preview.handle.set_volume(0.25);
        preview.handle.set_paused(false);
        assert!(pump().chunks_exact(2).any(|p| p == [0.125, -0.0625]));
        assert!(preview.position() < 0.06);
        preview.repeat(false);
        preview.seek(0.99);
        pump();
        assert!(preview.handle.is_finished());
    }

    #[test]
    fn seek_is_aligned_and_loop_can_be_disabled() {
        let cursor = Arc::new(Cursor {
            frame: AtomicUsize::new(0),
            repeat: AtomicBool::new(true),
        });
        let clip = Clip {
            samples: Arc::new(vec![[1, 2], [3, 4]]),
            rate: SampleRate::new(44100).unwrap(),
        };
        let mut stream = Stream {
            clip,
            cursor: cursor.clone(),
            right: None,
        };
        assert_eq!(stream.next(), Some(1. / 32768.));
        cursor.frame.store(0, Relaxed);
        for value in [2, 1, 2, 3, 4, 1, 2] {
            assert_eq!(stream.next(), Some(value as f32 / 32768.));
        }
        cursor.repeat.store(false, Relaxed);
        assert_eq!(stream.count(), 2);
    }
}
