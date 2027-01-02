//! The editor's music drawer. Rendering runs independently of the UI and audio device.
mod art;
mod catalog;
mod composer;
mod deletion;
mod library;
mod panel;
#[cfg(test)]
#[path = "../../../../../ai-tests/editor/checks/music.rs"]
mod tests;
mod timeline;
mod transport;
mod widgets;

use crate::editor::Editor;
use astrae_audio::{Audio, preview::Preview};
use astrae_music::{
    Instrument, Score,
    studio::{self, Progress},
};
use composer::Form;
use egui::{Context, Key, Modifiers, Ui};
use library::{Decoded, Event, Library, Request, Roots, Song};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

struct Creation {
    title: String,
    score: Arc<Score>,
    progress: Progress,
    local: Option<Worker>,
}

struct Worker {
    cancel: Arc<AtomicBool>,
    events: mpsc::Receiver<Update>,
}
enum Update {
    Progress(Progress),
    Saved(PathBuf),
    Error(String),
}

struct Player {
    device: Option<Audio>,
    preview: Option<Preview>,
    decoded: Option<Decoded>,
    paused: bool,
    play_on_load: bool,
    decoding: bool,
    repeat: bool,
    volume: f32,
    muted: bool,
    position: f32,
    motion: art::Motion,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            device: None,
            preview: None,
            decoded: None,
            paused: true,
            play_on_load: false,
            decoding: false,
            repeat: true,
            volume: 0.6,
            muted: false,
            position: 0.,
            motion: art::Motion::default(),
        }
    }
}

#[derive(Default)]
pub(super) struct Music {
    pub open: bool,
    pub height: Option<f32>,
    library: Option<Library>,
    songs: Vec<Song>,
    rows: catalog::Rows,
    selected: Option<usize>,
    player: Player,
    query: String,
    form: Option<Form>,
    job: Option<Creation>,
    select_after: Option<PathBuf>,
    replay: Option<f64>,
    error: Option<String>,
    loading: bool,
    scroll_to: bool,
    show_list: bool,
    compact_parts: bool,
    deletion: deletion::Deletion,
}

impl Player {
    fn playing(&self) -> bool {
        !self.paused
    }
    fn stop(&mut self) {
        self.preview = None;
        self.position = 0.;
        self.motion = art::Motion::default();
        self.paused = true;
        self.play_on_load = false;
    }
    fn seek(&mut self, frac: f32) {
        self.motion = art::Motion::default();
        self.position = frac.clamp(0., 1.);
        if let Some(preview) = &self.preview {
            preview.seek(self.position);
        }
    }
    fn poll(&mut self) {
        if let Some(play) = &self.preview
            && !self.paused
        {
            if play.handle.is_finished() {
                self.stop()
            } else {
                self.position = play.position();
            }
        }
    }
    fn level(&self) -> f32 {
        if self.muted { 0. } else { self.volume }
    }
    fn volume_changed(&self) {
        if let Some(play) = &self.preview {
            play.handle.set_volume(self.level());
        }
    }
    fn toggle(&mut self) -> Result<(), String> {
        if let Some(preview) = &self.preview {
            self.paused = !self.paused;
            preview.handle.set_paused(self.paused);
        } else if let Some(audio) = &self.decoded {
            let level = self.level();
            let device = self.device.get_or_insert_with(|| Audio::new(""));
            if self.position >= 1. {
                self.position = 0.;
            }
            self.preview = device.preview(&audio.clip, self.position, level, self.repeat);
            if self.preview.is_none() {
                self.device = None;
                return Err(
                    "Нет устройства вывода. Подключите наушники или колонки и повторите.".into(),
                );
            }
            self.paused = false;
        }
        Ok(())
    }
}

impl Music {
    pub fn window_moved(&mut self) {
        if self.playing() {
            self.player.motion.moved = true;
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn playing(&self) -> bool {
        self.player.playing()
    }

    pub fn toggle(&mut self, editor: &mut Editor) {
        self.set_open(!self.open);
        if self.open {
            editor.browser.visible = false;
        }
    }
    pub fn set_open(&mut self, open: bool) {
        if open == self.open {
            return;
        }
        self.open = open;
        if !open {
            self.deletion.pending = None;
            self.deletion.effect = None;
            self.player.stop();
            self.player.decoded = None;
            self.player.decoding = false;
            self.player.device = None;
            self.replay = None;
        } else {
            self.show_list = !self.busy() && self.form.is_none() && !self.songs.is_empty();
        }
        if let Some(library) = &self.library {
            library.request(Request::Open(open));
        }
    }

    pub fn keys(&mut self, ctx: &Context, editor: &mut Editor) -> bool {
        if self.deletion.pending.is_some() {
            return true;
        }
        if egui::Popup::is_any_open(ctx)
            || editor.stories.current().is_some_and(|tab| {
                tab.graph.text_edit.is_some()
                    || tab.popup.is_some()
                    || tab.graph.preview.is_some()
                    || editor.stories.show_variables
            })
        {
            return false;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::M)) {
            self.toggle(editor);
            return true;
        }
        if !self.open {
            return false;
        }
        if ctx.text_edit_focused() {
            return true;
        }
        if !self.busy() && self.form.is_none() {
            if self.deletion.can_undo()
                && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z))
            {
                self.deletion.undo = true;
                return true;
            }
            if let Some(index) = self.selected
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete))
            {
                self.ask_delete(index);
                return true;
            }
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::S)) {
            return false;
        }
        if ctx.input_mut(|i| {
            i.consume_key(Modifiers::CTRL, Key::Space) || i.consume_key(Modifiers::CTRL, Key::O)
        }) {
            self.set_open(false);
            editor.browser.visible = true;
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.busy()
                || self.form.take().is_none()
                    && self.replay.take().is_none()
                    && !std::mem::take(&mut self.show_list)
            {
                self.set_open(false);
            }
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F))
            && self.form.is_none()
            && !self.busy()
        {
            self.show_list = true;
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique(widgets::SEARCH)));
        } else if self.form.is_none()
            && !self.busy()
            && !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space))
        {
            self.play();
        }
        true
    }

    pub fn tick(&mut self, ctx: &Context, editor: &Editor) {
        if self.library.is_none() {
            let project = editor.manifest_path.parent().unwrap_or(&editor.root);
            self.library = Some(Library::start(
                Roots::new(project, &editor.root),
                ctx.clone(),
            ));
            self.loading = true;
            if self.open {
                self.library.as_ref().unwrap().request(Request::Open(true));
            }
        }
        let now = ctx.input(|i| i.time);
        self.deletion.progress(now);
        while let Some(event) = self.library.as_ref().unwrap().poll() {
            match event {
                Event::Songs(songs) => self.update_songs(songs, now),
                Event::Loaded(path, result) => {
                    if self.open && self.song().is_some_and(|s| s.file == path) {
                        self.player.decoding = false;
                        match result {
                            Ok(decoded) => {
                                if let Some(song) =
                                    self.selected.and_then(|i| self.songs.get_mut(i))
                                {
                                    song.seconds = decoded.clip.seconds();
                                }
                                self.player.decoded = Some(decoded);
                                self.player.motion = art::Motion::default();
                                if std::mem::take(&mut self.player.play_on_load) && self.open {
                                    self.play();
                                }
                            }
                            Err(err) => {
                                self.player.play_on_load = false;
                                self.error = Some(format!("Не удалось прочитать аудио. {err}"));
                            }
                        }
                    }
                }
                Event::Job(job, score) => {
                    if self.job.as_ref().is_some_and(|j| j.local.is_some()) || self.form.is_some() {
                        continue;
                    }
                    if self.job.is_none() {
                        self.player.stop();
                        self.replay = None;
                        self.show_list = false;
                    }
                    self.job = Some(Creation {
                        title: job.name,
                        progress: job.progress,
                        score,
                        local: None,
                    });
                }
                Event::End(path) => {
                    if self.job.as_ref().is_some_and(|j| j.local.is_none()) {
                        self.job = None;
                        self.select_after = Some(path);
                    }
                }
            }
        }
        self.poll_render();
        self.player.poll();
        if self.open && (self.player.playing() || self.busy() || self.replay.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        if self
            .replay
            .is_some_and(|start| now - start > self.replay_seconds())
        {
            self.replay = None;
        }
    }

    fn start_render(&mut self, ctx: &Context, title: String, score: Arc<Score>) {
        if crate::mcp::inspect::allow_write().is_err() {
            return;
        }
        let Some(lib) = &self.library else { return };
        let root = lib.roots.output.clone();
        let wake = ctx.clone();
        let name = title.clone();
        let source = score.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let interrupted = cancel.clone();
        let (tx, events) = mpsc::channel();
        self.player.stop();
        self.error = None;
        self.replay = None;
        self.query.clear();
        self.show_list = false;
        self.job = Some(Creation {
            title,
            score,
            progress: Progress::Synth {
                track: 0,
                done: 0,
                total: 1,
            },
            local: Some(Worker { cancel, events }),
        });
        std::thread::spawn(move || {
            let work = || -> anyhow::Result<PathBuf> {
                std::fs::create_dir_all(&root)?;
                let out = studio::save(&root, &name, &source, |progress| {
                    anyhow::ensure!(!interrupted.load(Ordering::Relaxed), "Создание отменено");
                    tx.send(Update::Progress(progress))?;
                    wake.request_repaint();
                    Ok(())
                })?;
                Ok(out.directory.join("track.wav"))
            };
            let _ = tx.send(match work() {
                Ok(path) => Update::Saved(path),
                Err(e) => Update::Error(format!("{e:#}")),
            });
            wake.request_repaint();
        });
    }

    fn poll_render(&mut self) {
        while let Some(job) = &mut self.job
            && let Some(worker) = &job.local
        {
            match worker.events.try_recv() {
                Ok(Update::Progress(p)) => job.progress = p,
                Ok(Update::Saved(path)) => {
                    self.select_after = Some(path);
                    self.job = None;
                    self.form = None;
                    self.library.as_ref().unwrap().request(Request::Refresh);
                }
                Ok(Update::Error(err)) => {
                    if !worker.cancel.load(Ordering::Relaxed) {
                        self.error = Some(err);
                    }
                    self.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.error = Some("Синтез прерван. Попробуйте ещё раз.".into());
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
    }

    fn update_songs(&mut self, songs: Vec<Song>, now: f64) {
        let previous = self.song().map(|s| (s.file.clone(), s.modified));
        let was_loaded = !self.loading;
        self.loading = false;
        let incoming = self
            .select_after
            .take()
            .and_then(|path| songs.iter().position(|s| s.file == path));
        let new = was_loaded
            && !self.playing()
            && self.form.is_none()
            && !self.busy()
            && songs.first().is_some_and(|s| {
                !self.songs.iter().any(|old| old.file == s.file) && s.score.is_some()
            });
        self.songs = songs;
        self.rows.invalidate();
        let current = previous.and_then(|(file, modified)| {
            self.songs
                .iter()
                .position(|s| s.file == file && s.modified == modified)
        });
        if let Some(i) = incoming.or(new.then_some(0)) {
            self.query.clear();
            self.select(i);
            if self.open {
                self.replay = Some(now);
            }
        } else if let Some(i) = current {
            self.selected = Some(i);
            if let Some(audio) = &self.player.decoded {
                self.songs[i].seconds = audio.clip.seconds();
            } else if self.open && !self.busy() && !self.player.decoding {
                self.request_audio();
            }
        } else if self.songs.is_empty() {
            self.selected = None;
            self.player.stop();
            self.player.decoded = None;
        } else {
            let keep_list = self.deletion.effect.is_some() && self.show_list;
            self.select(0);
            if self.deletion.effect.is_some() {
                self.scroll_to = false;
                self.show_list = keep_list;
            }
        }
    }

    fn select(&mut self, index: usize) {
        let Some(song) = self.songs.get(index) else {
            return;
        };
        self.player.stop();
        self.player.repeat = song.score.as_ref().is_some_and(|s| s.looping);
        self.player.decoded = None;
        self.selected = Some(index);
        self.replay = None;
        self.error = None;
        self.scroll_to = true;
        self.show_list = false;
        self.request_audio();
    }

    fn request_audio(&mut self) {
        if self.open
            && let (Some(lib), Some(song)) = (&self.library, self.song())
        {
            lib.request(Request::Decode(song.file.clone()));
            self.player.decoding = true;
        }
    }

    fn play(&mut self) {
        self.replay = None;
        if self.player.decoded.is_none() {
            if self.song().is_some() {
                if !self.player.decoding {
                    self.error = None;
                    self.request_audio();
                }
                self.player.play_on_load = !self.player.play_on_load;
            }
            return;
        }
        self.error = self.player.toggle().err();
    }

    fn song(&self) -> Option<&Song> {
        self.selected.and_then(|i| self.songs.get(i))
    }
    fn replay_seconds(&self) -> f64 {
        self.song()
            .and_then(|s| s.score.as_ref())
            .map_or(3., |s| (s.tracks.len() as f64 * 0.84).clamp(3., 7.))
    }
    fn new_track(&mut self) {
        self.replay = None;
        self.error = None;
        self.show_list = false;
        self.player.stop();
        self.form = Some(Form::new(&self.songs));
    }
    pub fn content(&mut self, ui: &mut Ui) {
        self.panel(ui);
    }
}

fn instrument(inst: Instrument) -> &'static str {
    use Instrument::*;
    match inst {
        Piano => "Пианино",
        Pluck => "Щипковые",
        Bell => "Колокол",
        Strings => "Струнные",
        Pad => "Пэд",
        Drone => "Гул",
        Air => "Воздух",
        Metal => "Металл",
        Bass => "Бас",
        Kick => "Бочка",
        Snare => "Малый барабан",
        Hat => "Хай-хэт",
    }
}
