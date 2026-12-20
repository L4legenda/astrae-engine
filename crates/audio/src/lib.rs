//! Small OGG and PCM WAV audio layer for Astrae games.
//!
//! Opens the default output device once and plays files relative to the
//! project's asset root. Missing or unavailable audio devices are not fatal:
//! every call simply becomes a no-op so headless environments keep working.

use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rodio::source::Source;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player};

#[cfg(feature = "preview")]
pub mod preview;

/// One playing sound. Dropping the handle stops the sound.
pub struct AudioHandle {
    player: Player,
}

impl AudioHandle {
    pub fn stop(self) {
        self.player.stop();
    }

    pub fn set_volume(&self, volume: f32) {
        self.player.set_volume(volume.clamp(0.0, 4.0));
    }

    pub fn set_paused(&self, paused: bool) {
        if paused {
            self.player.pause();
        } else {
            self.player.play();
        }
    }

    pub fn set_speed(&self, speed: f32) {
        self.player.set_speed(speed.max(0.05));
    }

    pub fn is_finished(&self) -> bool {
        self.player.empty()
    }
}

pub struct Audio {
    /// Keeps the output stream alive for as long as the game runs.
    device: Option<MixerDeviceSink>,
    mixer: Option<rodio::mixer::Mixer>,
    root: PathBuf,
    cache: Mutex<HashMap<String, Arc<[u8]>>>,
    volume_bits: AtomicU32,
    pitch_step: AtomicU64,
}

impl Audio {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let (device, mixer) = match DeviceSinkBuilder::open_default_sink() {
            Ok(device) => {
                let mixer = device.mixer().clone();
                (Some(device), Some(mixer))
            }
            Err(error) => {
                eprintln!("audio output unavailable: {error}");
                (None, None)
            }
        };
        Self {
            device,
            mixer,
            root,
            cache: Mutex::new(HashMap::new()),
            volume_bits: AtomicU32::new(1.0f32.to_bits()),
            pitch_step: AtomicU64::new(0),
        }
    }

    /// An audio context without an output device; useful for tests and tools.
    pub fn silent(root: impl Into<PathBuf>) -> Self {
        Self {
            device: None,
            mixer: None,
            root: root.into(),
            cache: Mutex::new(HashMap::new()),
            volume_bits: AtomicU32::new(1.0f32.to_bits()),
            pitch_step: AtomicU64::new(0),
        }
    }

    pub fn is_available(&self) -> bool {
        self.mixer.is_some()
    }

    /// Master volume in the range 0..=1.
    pub fn set_volume(&self, volume: f32) {
        self.volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    /// Read an OGG or WAV file from the asset root. Results are cached in memory.
    fn bytes(&self, path: &str) -> Option<Arc<[u8]>> {
        if let Ok(cache) = self.cache.lock()
            && let Some(bytes) = cache.get(path)
        {
            return Some(bytes.clone());
        }
        let full = self.root.join(path);
        let bytes = match std::fs::read(&full) {
            Ok(bytes) => Arc::<[u8]>::from(bytes),
            Err(error) => {
                eprintln!("couldn't read audio {}: {error}", full.display());
                return None;
            }
        };
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(path.to_owned(), bytes.clone());
        }
        Some(bytes)
    }

    pub fn preload(&self, path: &str) {
        let _ = self.bytes(path);
    }

    fn player(&self, path: &str, gain: f32, speed: f32, looping: bool) -> Option<AudioHandle> {
        let mixer = self.mixer.as_ref()?;
        let bytes = self.bytes(path)?;
        let volume = (self.volume() * gain).clamp(0.0, 4.0);
        // Share the cached encoded audio, including for rapid typing ticks.
        let decoder = rodio::Decoder::new(Cursor::new(bytes)).ok()?;
        let player = Player::connect_new(mixer);
        player.set_volume(volume);
        player.set_speed(speed.max(0.05));
        if looping {
            player.append(decoder.repeat_infinite());
        } else {
            player.append(decoder);
        }
        Some(AudioHandle { player })
    }

    /// Play a one-shot sound. Keep the handle to stop it early, or use
    /// [`Audio::play_detached`] to let it finish on its own.
    pub fn play(&self, path: &str, gain: f32) -> Option<AudioHandle> {
        self.player(path, gain, 1.0, false)
    }

    pub fn play_with_speed(&self, path: &str, gain: f32, speed: f32) -> Option<AudioHandle> {
        self.player(path, gain, speed, false)
    }

    pub fn play_detached(&self, path: &str, gain: f32) {
        self.play_detached_with_speed(path, gain, 1.0);
    }

    pub fn play_detached_with_speed(&self, path: &str, gain: f32, speed: f32) {
        if let Some(handle) = self.play_with_speed(path, gain, speed) {
            handle.player.detach();
        }
    }

    /// Start a looping sound. Dropping the returned handle stops the loop.
    pub fn looped(&self, path: &str, gain: f32) -> Option<AudioHandle> {
        self.player(path, gain, 1.0, true)
    }

    /// A small deterministic pitch variation used by typing sounds.
    pub fn next_pitch(&self) -> f32 {
        let step = self.pitch_step.fetch_add(1, Ordering::Relaxed) as f32;
        1.0 + (step * 2.399_963).sin() * 0.04
    }

    /// Keep at most `limit` transient sounds alive, stopping the oldest ones.
    pub fn trim_queue(queue: &mut VecDeque<AudioHandle>, limit: usize) {
        while queue.len() >= limit {
            if let Some(oldest) = queue.pop_front() {
                oldest.stop();
            }
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Keep the device alive even if the field is otherwise unused.
    pub fn has_device(&self) -> bool {
        self.device.is_some()
    }
}
