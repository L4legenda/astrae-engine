//! The player worker forwards commands to the page's Web Audio context.
//! Handles have the same stop-on-drop behaviour as the desktop mixer.
use std::{
    cell::Cell,
    collections::VecDeque,
    path::{Path, PathBuf},
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = astraeSound)]
    fn sound(command: &str, id: u32, path: &str, value: f32, speed: f32, looping: bool) -> u32;
}

pub struct AudioHandle(u32);
impl Drop for AudioHandle {
    fn drop(&mut self) {
        if self.0 != 0 {
            sound("stop", self.0, "", 0., 0., false);
        }
    }
}
impl AudioHandle {
    pub fn stop(self) {
        drop(self);
    }
    pub fn set_volume(&self, value: f32) {
        sound("gain", self.0, "", value.clamp(0., 4.), 0., false);
    }
    pub fn set_speed(&self, value: f32) {
        sound("speed", self.0, "", value.max(0.05), 0., false);
    }
    pub fn set_paused(&self, pause: bool) {
        sound(
            if pause { "pause" } else { "resume" },
            self.0,
            "",
            0.,
            0.,
            false,
        );
    }
    pub fn is_finished(&self) -> bool {
        sound("finished", self.0, "", 0., 0., false) != 0
    }
}
pub struct Audio {
    root: PathBuf,
    enabled: bool,
    volume: Cell<f32>,
    pitch: Cell<u32>,
}
impl Audio {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            enabled: true,
            volume: Cell::new(1.),
            pitch: Cell::new(0),
        }
    }
    pub fn silent(root: impl Into<PathBuf>) -> Self {
        Self {
            enabled: false,
            ..Self::new(root)
        }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn has_device(&self) -> bool {
        self.enabled
    }
    pub fn is_available(&self) -> bool {
        self.enabled
    }
    pub fn set_volume(&self, value: f32) {
        self.volume.set(value.clamp(0., 1.));
    }
    pub fn volume(&self) -> f32 {
        self.volume.get()
    }
    pub fn next_pitch(&self) -> f32 {
        let n = self.pitch.get();
        self.pitch.set(n.wrapping_add(1));
        1. + (n as f32 * 2.399_963).sin() * 0.04
    }
    pub fn preload(&self, path: &str) {
        if self.enabled {
            sound("preload", 0, path, 0., 1., false);
        }
    }
    fn player(&self, path: &str, gain: f32, speed: f32, looping: bool) -> Option<AudioHandle> {
        if !self.enabled {
            return None;
        }
        let id = sound(
            "play",
            0,
            path,
            (self.volume() * gain).clamp(0., 4.),
            speed.max(0.05),
            looping,
        );
        (id != 0).then_some(AudioHandle(id))
    }
    pub fn play(&self, path: &str, gain: f32) -> Option<AudioHandle> {
        self.player(path, gain, 1., false)
    }
    pub fn play_with_speed(&self, path: &str, gain: f32, speed: f32) -> Option<AudioHandle> {
        self.player(path, gain, speed, false)
    }
    pub fn looped(&self, path: &str, gain: f32) -> Option<AudioHandle> {
        self.player(path, gain, 1., true)
    }
    pub fn play_detached(&self, path: &str, gain: f32) {
        self.play_detached_with_speed(path, gain, 1.);
    }
    pub fn play_detached_with_speed(&self, path: &str, gain: f32, speed: f32) {
        if let Some(mut handle) = self.play_with_speed(path, gain, speed) {
            handle.0 = 0;
        }
    }
    pub fn trim_queue(queue: &mut VecDeque<AudioHandle>, limit: usize) {
        while !queue.is_empty() && queue.len() >= limit {
            queue.pop_front();
        }
    }
}
