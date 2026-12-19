//! Top-level game state machine: main menu, office session and dialogue
//! routing. Rendering data is prepared here; the window loop owns winit/egui.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use astrae_assets::Assets;
use astrae_audio::{Audio, AudioHandle};
use astrae_render::{Light, PbrObject};
use glam::{Mat4, Vec2, Vec3};
use winit::keyboard::KeyCode;

use crate::character::{Character, ROBE_ASSET};
use crate::dialogue::DialogueLibrary;
use crate::dialogue::runtime::{DialogueAction, DialogueEvent, DialoguePhase, DialogueState};
use crate::dialogue::view::DialogueView;
use crate::examination::{BREATHING_NORMAL, BREATHING_RAPID, ExamMode, Examination};
use crate::handbook::Handbook;
use crate::hologram::{HoloMarkers, MarkerState};
use crate::hud::HudState;
use crate::injection::Injection;
use crate::locations::{
    CORRIDOR_ARRIVAL, CORRIDOR_ARRIVAL_YAW, Location, LocationHover, TOILET_ARRIVAL,
    TOILET_ARRIVAL_YAW, TravelCamera,
};
use crate::menu::{self, MenuActions};
use crate::navigation::RoomNav;
use crate::office::{HOVER_GLOW, Hover, Office, PLAYER_SCALE, Patients, SPAWN, SPAWN_YAW, Stress};
use crate::paper::PaperAction;
use crate::rooms::Room;
use crate::scene::{self, Level};

#[derive(Default)]
pub struct Input {
    pub keys: HashSet<KeyCode>,
    pub pressed: HashSet<KeyCode>,
    pub mouse_position: Option<Vec2>,
    pub left: bool,
    pub left_pressed: bool,
    pub right: bool,
    pub right_pressed: bool,
    pub middle: bool,
    pub mouse_delta: Vec2,
    pub wheel: f32,
    pub wheel_pixels: f32,
    pub screen_size: Vec2,
}

impl Input {
    pub fn pressed(&self, key: KeyCode) -> bool {
        self.pressed.contains(&key)
    }

    pub fn clear_frame(&mut self) {
        self.pressed.clear();
        self.left_pressed = false;
        self.right_pressed = false;
        self.mouse_delta = Vec2::ZERO;
        self.wheel = 0.0;
        self.wheel_pixels = 0.0;
    }
}

#[derive(Default)]
pub struct UiActions {
    pub start_game: bool,
    pub exit: bool,
    pub set_fullscreen: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Menu,
    Office,
}

pub struct FrameInfo {
    pub view_projection: Mat4,
    pub camera_position: Vec3,
    pub ambient: [f32; 3],
    pub clear: wgpu::Color,
    pub lights: Vec<Light>,
    /// Reflected view for planar mirrors in the current room, when visible.
    pub reflection: Option<ReflectionInfo>,
    /// Seconds since the scene started (drives paper flutter).
    pub time: f32,
    /// HDR tonemap, grading, bloom and SSAO for the current room.
    pub post: astrae_render::PostProcess,
    /// Environment cubemap contribution: `[intensity, rotation]`.
    pub environment: [f32; 2],
    pub environment_maps: Option<std::sync::Arc<astrae_render::EnvironmentMaps>>,
}

pub struct ReflectionInfo {
    pub view_projection: Mat4,
    pub camera_position: Vec3,
}

/// The two toilet mirrors share this glass plane and face +X.
pub const MIRROR_GLASS_X: f32 = -2.869;

pub struct Ending {
    pub elapsed: f32,
}

#[derive(Clone, Copy)]
enum LoadStage {
    Level,
    Patients,
    Player,
    Props,
    Tools,
}

impl LoadStage {
    fn progress(self) -> f32 {
        match self {
            Self::Level => 0.08,
            Self::Patients => 0.52,
            Self::Player => 0.64,
            Self::Props => 0.78,
            Self::Tools => 0.88,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Level => "Загрузка сцены",
            Self::Patients => "Пациенты",
            Self::Player => "Персонаж",
            Self::Props => "Предметы на столе",
            Self::Tools => "Инструменты осмотра",
        }
    }
}

enum LoadMessage {
    Stage(LoadStage),
    Done(Assets, Result<LoadedOffice>),
}

struct LoadedOffice {
    office: Office,
    examination: Examination,
    holo: Option<HoloMarkers>,
}

enum RoomLoadMessage {
    Stage(f32, &'static str),
    Done(Assets, Result<(Level, RoomNav, TravelCamera)>),
}

enum PrefetchMessage {
    Stage(f32, &'static str),
    Done(Result<(Assets, Level, RoomNav, TravelCamera)>),
}

enum Prefetch {
    Loading {
        destination: Room,
        rx: std::sync::mpsc::Receiver<PrefetchMessage>,
        progress: f32,
        label: &'static str,
    },
    Ready {
        destination: Room,
        data: Result<(Assets, Level, RoomNav, TravelCamera)>,
    },
}

pub struct Game {
    pub root: PathBuf,
    pub assets: Assets,
    pub library: DialogueLibrary,
    pub dialogue: DialogueState,
    pub dialogue_view: DialogueView,
    pub hud: HudState,
    pub office: Option<Office>,
    pub room: Room,
    pub location: Option<Location>,
    pub ending: Option<Ending>,
    pub chapter_dialogue_started: bool,
    pub screen: Screen,
    pub settings_open: bool,
    pub sound_on: bool,
    pending_start: bool,
    loading_frames: u8,
    loading_stage: LoadStage,
    loading_rx: Option<std::sync::mpsc::Receiver<LoadMessage>>,
    room_loading: Option<std::sync::mpsc::Receiver<RoomLoadMessage>>,
    room_destination: Option<Room>,
    prefetch: Option<Prefetch>,
    room_waiting: Option<Room>,
    room_progress: f32,
    room_label: &'static str,
    pub fullscreen: bool,
    pub exit_requested: bool,
    pub stress: Stress,
    pub examination: Examination,
    pub handbook: Handbook,
    holo: Option<HoloMarkers>,
    marker: MarkerState,
    pub injection: Injection,
    pub audio: Audio,
    voice: Option<AudioHandle>,
    time: f32,
    clipboard_prev_progress: Option<f32>,
    typing: std::collections::VecDeque<AudioHandle>,
    alarm_played: bool,
    pending_events: Vec<DialogueEvent>,
    last_error: Option<String>,
    office_scene: Option<PathBuf>,
}

impl Game {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_audio(root, true)
    }

    /// A game instance without an audio output device (tests, headless runs).
    pub fn silent(root: impl Into<PathBuf>) -> Self {
        Self::with_audio(root, false)
    }

    fn with_audio(root: impl Into<PathBuf>, audio_enabled: bool) -> Self {
        let root = root.into();
        let audio = if audio_enabled {
            Audio::new(root.clone())
        } else {
            Audio::silent(root.clone())
        };
        Self {
            audio,
            library: DialogueLibrary::new(root.clone()),
            dialogue_view: DialogueView::new(&root),
            hud: HudState::new(root.clone()),
            root,
            assets: Assets::default(),
            dialogue: DialogueState::default(),
            office: None,
            room: Room::Office,
            location: None,
            ending: None,
            chapter_dialogue_started: false,
            screen: Screen::Menu,
            settings_open: false,
            sound_on: true,
            pending_start: false,
            loading_frames: 0,
            loading_stage: LoadStage::Level,
            loading_rx: None,
            room_loading: None,
            room_destination: None,
            prefetch: None,
            room_waiting: None,
            room_progress: 0.0,
            room_label: "",
            fullscreen: false,
            exit_requested: false,
            stress: Stress::default(),
            examination: Examination::new(),
            handbook: Handbook::new(),
            holo: None,
            marker: MarkerState::default(),
            injection: Injection::new(),
            voice: None,
            time: 0.0,
            clipboard_prev_progress: None,
            typing: std::collections::VecDeque::new(),
            alarm_played: false,
            pending_events: Vec::new(),
            last_error: None,
            office_scene: None,
        }
    }

    /// Use an explicit office `.scene` instead of `levels/doctor_office.scene`
    /// (for example the editor's preview snapshot with unsaved edits).
    pub fn with_office_scene(mut self, scene: Option<PathBuf>) -> Self {
        self.office_scene = scene.filter(|path| office_scene_candidate(path));
        self
    }

    /// Paint the loading screen before starting a load requested from the menu.
    fn request_start(&mut self) {
        if self.screen == Screen::Menu && !self.pending_start && self.loading_rx.is_none() {
            self.pending_start = true;
            self.loading_frames = 0;
        }
    }

    /// Leave the menu and load the office synchronously. Used by headless
    /// automation and tests; the window flow uses the background loader.
    pub fn start_game(&mut self) -> Result<()> {
        let mut assets = std::mem::take(&mut self.assets);
        let result = load_office(
            &self.root,
            self.office_scene.as_deref(),
            &mut assets,
            &mut |_| {},
        );
        self.assets = assets;
        self.finish_start(result)
    }

    fn finish_start(&mut self, result: Result<LoadedOffice>) -> Result<()> {
        self.dialogue.stop();
        self.pending_events.clear();
        self.voice = None;
        self.typing.clear();
        self.alarm_played = false;
        self.stress = Stress::default();
        self.handbook.reset();
        self.injection.close();
        self.hud.reset();
        self.last_error = None;
        self.room = Room::Office;
        self.location = None;
        self.ending = None;
        self.chapter_dialogue_started = false;
        self.screen = if result.is_ok() {
            Screen::Office
        } else {
            Screen::Menu
        };
        self.pending_start = false;
        self.loading_frames = 0;
        self.loading_stage = LoadStage::Level;
        self.loading_rx = None;
        self.time = 0.0;
        self.clipboard_prev_progress = None;
        self.prefetch = None;
        self.room_waiting = None;
        self.room_loading = None;
        self.room_destination = None;
        self.marker = MarkerState::default();
        match result {
            Ok(loaded) => {
                self.office = Some(loaded.office);
                self.examination = loaded.examination;
                self.holo = loaded.holo;
                Ok(())
            }
            Err(error) => {
                self.office = None;
                self.examination = Examination::new();
                self.holo = None;
                self.last_error = Some(format!("{error:#}"));
                Err(error)
            }
        }
    }

    pub(super) fn begin_async_load(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let root = self.root.clone();
        let scene = self.office_scene.clone();
        let mut assets = std::mem::take(&mut self.assets);
        let worker = std::thread::Builder::new()
            .name("astrae-load".to_owned())
            .spawn(move || {
                let mut report = |stage: LoadStage| {
                    let _ = tx.send(LoadMessage::Stage(stage));
                };
                let result = load_office(&root, scene.as_deref(), &mut assets, &mut report);
                let _ = tx.send(LoadMessage::Done(assets, result));
            });
        match worker {
            Ok(_) => {
                self.loading_stage = LoadStage::Level;
                self.loading_rx = Some(rx);
            }
            Err(error) => {
                let _ = self.finish_start(Err(error.into()));
            }
        }
    }

    fn poll_loading(&mut self) {
        let mut done = None;
        if let Some(rx) = &self.loading_rx {
            loop {
                match rx.try_recv() {
                    Ok(LoadMessage::Stage(stage)) => self.loading_stage = stage,
                    Ok(LoadMessage::Done(assets, result)) => {
                        done = Some((assets, result));
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        done = Some((
                            Assets::default(),
                            Err(anyhow::anyhow!(
                                "Фоновая загрузка сцены завершилась без результата"
                            )),
                        ));
                        break;
                    }
                }
            }
        }
        let Some((assets, result)) = done else {
            return;
        };
        self.assets = assets;
        let _ = self.finish_start(result);
    }

    pub fn has_active_dialogue(&self) -> bool {
        self.dialogue.is_active()
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// True when the pointer is over an interactive world object, so the
    /// window should show a pointing-hand cursor.
    pub fn wants_pointer_cursor(&self) -> bool {
        if self.handbook.is_visible() || self.injection.is_open() {
            return true;
        }
        if self.room != Room::Office {
            return self
                .location
                .as_ref()
                .is_some_and(|location| location.hover() != LocationHover::None);
        }
        let Some(office) = &self.office else {
            return false;
        };
        if matches!(
            office.hover(),
            Hover::Chair
                | Hover::Desk
                | Hover::Door
                | Hover::RobeRack
                | Hover::Book
                | Hover::Kit
                | Hover::PillBox
                | Hover::Clipboard
        ) {
            return true;
        }
        office.paper_hover.is_some() || (office.seated && self.examination.patient_glow() > 0.2)
    }

    /// True while the report question is shown on the patient's paper.
    pub fn uses_paper(&self) -> bool {
        let Some(office) = &self.office else {
            return false;
        };
        office.seated
            && office.has_clipboard_paper()
            && office.patients.report_is_open()
            && self
                .dialogue
                .session_id()
                .is_some_and(|id| id.starts_with("cases/") && id.ends_with("_report"))
            && self
                .dialogue
                .current_line()
                .is_some_and(|line| line.id == "diagnose")
    }

    pub fn debug_request_start(&self) -> Vec<String> {
        Vec::new()
    }

    pub fn debug_sit(&mut self) {
        if let Some(office) = &mut self.office {
            office.debug_sit(&mut self.assets);
        }
    }

    pub fn debug_open_report(&mut self) {
        if let Some(office) = &mut self.office {
            office.debug_open_report();
        }
    }

    /// Automation helper: put on the robe and wait in the middle of the office.
    pub fn debug_wear_robe(&mut self) -> Result<()> {
        let Some(office) = &mut self.office else {
            anyhow::bail!("office is not loaded");
        };
        office.player.position = Vec3::new(0.0, 0.0, 0.6);
        office.player.yaw = 0.0;
        office
            .player
            .wear_robe(&mut self.assets, &self.root.join(ROBE_ASSET))?;
        office.hide_hanging_robe(&self.assets);
        Ok(())
    }

    /// Automation helper: load and enter a room directly.
    pub fn debug_travel(&mut self, destination: Room) -> Result<()> {
        self.travel_to(destination)
    }

    /// Automation helper: sit on a toilet seat (starts the chapter wait).
    pub fn debug_sit_toilet(&mut self, index: usize) -> bool {
        let (Some(office), Some(location)) = (&mut self.office, &mut self.location) else {
            return false;
        };
        location.debug_sit_toilet(index, &mut office.player, &mut self.assets);
        true
    }

    fn travel_to(&mut self, destination: Room) -> Result<()> {
        let (level, nav, camera) = load_room(destination, &self.root, &mut self.assets)?;
        self.install_room(destination, level, nav, camera)
    }

    fn install_room(
        &mut self,
        destination: Room,
        level: Level,
        nav: RoomNav,
        camera: TravelCamera,
    ) -> Result<()> {
        let (position, yaw) = match destination {
            Room::Office => (SPAWN, SPAWN_YAW),
            Room::Corridor => (CORRIDOR_ARRIVAL, CORRIDOR_ARRIVAL_YAW),
            Room::Toilet => (TOILET_ARRIVAL, TOILET_ARRIVAL_YAW),
        };
        if let Some(office) = &mut self.office {
            office.place_player(position, yaw, &self.assets);
            office.pending_travel = None;
            office.upcoming_travel = None;
        }
        let mut location = Location::new(destination, level, nav, camera, yaw);
        location.door_highlight = crate::interaction_outline::DoorHighlight::prepare(
            &mut self.assets,
            &location.level,
            destination,
        );
        if destination == Room::Toilet {
            location.seat_outlines = ["Toilet", "Toilet2"].map(|name| {
                crate::interaction_outline::for_group(&mut self.assets, &location.level, name)
            });
        }
        if destination == Room::Corridor {
            location.add_waiting_visitors(&mut self.assets, &self.root)?;
        }
        self.location = Some(location);
        self.handbook.reset();
        self.injection.close();
        self.examination.hide_tools();
        self.examination.set_breathing(&self.audio, None);
        self.room = destination;
        self.chapter_dialogue_started = false;
        self.ending = None;
        self.clipboard_prev_progress = None;
        self.prefetch = None;
        self.room_waiting = None;
        self.marker = MarkerState::default();
        Ok(())
    }

    fn begin_room_load(&mut self, destination: Room) {
        let (tx, rx) = std::sync::mpsc::channel();
        let root = self.root.clone();
        let scene = self.office_scene.clone();
        let mut assets = std::mem::take(&mut self.assets);
        std::thread::Builder::new()
            .name("astrae-room-load".to_owned())
            .spawn(move || {
                let _ = tx.send(RoomLoadMessage::Stage(0.08, "Загрузка комнаты"));
                let result = (|| -> Result<(Level, RoomNav, TravelCamera)> {
                    let level = scene::load(&root.join(destination.asset()), &root, &mut assets)?;
                    let _ = tx.send(RoomLoadMessage::Stage(0.68, "Навигация"));
                    let nav = RoomNav::new(destination);
                    let camera = TravelCamera::from_level(destination, &level);
                    let _ = tx.send(RoomLoadMessage::Stage(0.9, "Подготовка"));
                    Ok((level, nav, camera))
                })();
                let _ = tx.send(RoomLoadMessage::Done(assets, result));
            })
            .expect("spawning the room loading thread");
        self.room_loading = Some(rx);
        self.room_destination = Some(destination);
        self.room_progress = 0.05;
        self.room_label = "Загрузка комнаты";
    }

    fn poll_room_load(&mut self) {
        let mut done = None;
        if let Some(rx) = &self.room_loading {
            while let Ok(message) = rx.try_recv() {
                match message {
                    RoomLoadMessage::Stage(progress, label) => {
                        self.room_progress = progress;
                        self.room_label = label;
                    }
                    RoomLoadMessage::Done(assets, result) => {
                        done = Some((assets, result));
                        break;
                    }
                }
            }
        }
        let Some((assets, result)) = done else {
            return;
        };
        self.room_loading = None;
        self.assets = assets;
        let destination = self.room_destination.take().unwrap_or(Room::Corridor);
        match result {
            Ok((level, nav, camera)) => {
                if let Err(error) = self.install_room(destination, level, nav, camera) {
                    self.last_error = Some(format!("Couldn't enter {destination:?}: {error:#}"));
                }
            }
            Err(error) => {
                self.last_error = Some(format!("Couldn't enter {destination:?}: {error:#}"));
            }
        }
    }

    fn prefetch_progress(&self) -> Option<(&'static str, f32)> {
        match &self.prefetch {
            Some(Prefetch::Loading {
                progress, label, ..
            }) => Some((*label, *progress)),
            Some(Prefetch::Ready { .. }) => Some(("Подготовка", 0.98)),
            None => None,
        }
    }

    /// Start loading `destination` in the background into a separate asset
    /// store while the current room keeps rendering. The result is merged
    /// into [`Self::assets`] only when the player actually enters the room.
    fn begin_prefetch(&mut self, destination: Room) {
        let already = matches!(
            &self.prefetch,
            Some(Prefetch::Loading { destination: d, .. })
                | Some(Prefetch::Ready { destination: d, .. })
                if *d == destination
        );
        if already {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let root = self.root.clone();
        std::thread::Builder::new()
            .name("astrae-room-prefetch".to_owned())
            .spawn(move || {
                let _ = tx.send(PrefetchMessage::Stage(0.08, "Загрузка комнаты"));
                let result = (|| -> Result<(Assets, Level, RoomNav, TravelCamera)> {
                    let mut assets = Assets::default();
                    let level = scene::load(&root.join(destination.asset()), &root, &mut assets)?;
                    if destination == Room::Corridor {
                        // Warm the waiting-visitors model so the final install
                        // does not touch the disk while the player walks in.
                        let _ = assets.load_model(&root.join("scenes/npc/waiting_visitors.glb"));
                    }
                    let _ = tx.send(PrefetchMessage::Stage(0.68, "Навигация"));
                    let nav = RoomNav::new(destination);
                    let camera = TravelCamera::from_level(destination, &level);
                    let _ = tx.send(PrefetchMessage::Stage(0.9, "Подготовка"));
                    Ok((assets, level, nav, camera))
                })();
                let _ = tx.send(PrefetchMessage::Done(result));
            })
            .expect("spawning the room prefetch thread");
        self.prefetch = Some(Prefetch::Loading {
            destination,
            rx,
            progress: 0.06,
            label: "Загрузка комнаты",
        });
    }

    fn poll_prefetch(&mut self) {
        let mut ready = None;
        if let Some(Prefetch::Loading {
            rx,
            progress,
            label,
            ..
        }) = &mut self.prefetch
        {
            while let Ok(message) = rx.try_recv() {
                match message {
                    PrefetchMessage::Stage(value, text) => {
                        *progress = value;
                        *label = text;
                    }
                    PrefetchMessage::Done(result) => {
                        ready = Some(result);
                        break;
                    }
                }
            }
        }
        if let Some(result) = ready {
            let destination = match self.prefetch.as_ref() {
                Some(Prefetch::Loading { destination, .. }) => *destination,
                _ => Room::Corridor,
            };
            self.prefetch = Some(Prefetch::Ready {
                destination,
                data: result,
            });
        }
    }

    fn take_ready_prefetch(
        &mut self,
    ) -> Option<Result<(Room, Assets, Level, RoomNav, TravelCamera)>> {
        if !matches!(self.prefetch, Some(Prefetch::Ready { .. })) {
            return None;
        }
        let Some(Prefetch::Ready { destination, data }) = self.prefetch.take() else {
            return None;
        };
        Some(data.map(|(assets, level, nav, camera)| (destination, assets, level, nav, camera)))
    }

    fn install_preloaded(
        &mut self,
        destination: Room,
        assets: Assets,
        mut level: Level,
        nav: RoomNav,
        camera: TravelCamera,
    ) {
        let offsets = self.assets.append(assets);
        level.remap(offsets);
        if let Err(error) = self.install_room(destination, level, nav, camera) {
            self.last_error = Some(format!("Couldn't enter {destination:?}: {error:#}"));
        }
    }

    /// Called when the player reaches a door. Uses a matching preloaded room
    /// immediately, waits for an in-flight prefetch, or falls back to the
    /// blocking loader.
    fn request_room(&mut self, destination: Room) {
        if let Some(result) = self.take_ready_prefetch() {
            match result {
                Ok((preloaded, assets, level, nav, camera)) if preloaded == destination => {
                    self.install_preloaded(destination, assets, level, nav, camera);
                }
                Ok(_) => {
                    self.prefetch = None;
                    self.begin_room_load(destination);
                }
                Err(error) => {
                    self.last_error = Some(format!("Couldn't enter {destination:?}: {error:#}"));
                }
            }
            return;
        }
        let loading = matches!(
            &self.prefetch,
            Some(Prefetch::Loading { destination: d, .. }) if *d == destination
        );
        if loading {
            self.room_waiting = Some(destination);
            self.room_progress = self.prefetch_progress().map_or(0.05, |(_, p)| p);
            self.room_label = self
                .prefetch_progress()
                .map_or("Загрузка комнаты", |(label, _)| label);
            return;
        }
        self.prefetch = None;
        self.begin_room_load(destination);
    }

    fn start_dialogue(&mut self, id: &str, events: &mut Vec<DialogueEvent>) -> Result<()> {
        if self.dialogue.is_active() {
            return Ok(());
        }
        let data: Arc<_> = self.library.load(id)?;
        self.dialogue.apply(
            DialogueAction::Start {
                id: id.to_owned(),
                data,
            },
            events,
        );
        Ok(())
    }

    pub fn update(&mut self, dt: f32, input: &Input) {
        if self.exit_requested {
            return;
        }
        let desk_captured_input = self.uses_paper() || self.injection.is_open();
        self.time += dt;
        self.handbook.advance(dt);
        let target_volume = if self.sound_on { 1.0 } else { 0.0 };
        if (self.audio.volume() - target_volume).abs() > f32::EPSILON {
            self.audio.set_volume(target_volume);
        }
        if input.pressed(KeyCode::Escape) {
            if self.injection.is_open() {
                self.injection.close();
            } else if self.handbook.is_open() {
                self.handbook.close();
            } else if self.handbook.is_closing() {
                // Swallow Escape while the book closes back onto the desk.
            } else if self.dialogue.is_active() {
                let mut events = Vec::new();
                self.dialogue.apply(DialogueAction::Close, &mut events);
                self.pending_events.extend(events);
            } else if self.screen == Screen::Office {
                self.exit_requested = true;
            }
        }
        self.poll_prefetch();
        if let Some(destination) = self.room_waiting {
            if let Some(result) = self.take_ready_prefetch() {
                self.room_waiting = None;
                match result {
                    Ok((preloaded, assets, level, nav, camera)) if preloaded == destination => {
                        self.install_preloaded(destination, assets, level, nav, camera);
                    }
                    Ok(_) => self.begin_room_load(destination),
                    Err(error) => {
                        self.last_error =
                            Some(format!("Couldn't enter {destination:?}: {error:#}"));
                    }
                }
            } else if let Some((label, progress)) = self.prefetch_progress() {
                self.room_label = label;
                self.room_progress = progress;
            }
            return;
        }
        if self.room_loading.is_some() {
            self.poll_room_load();
            return;
        }
        if self.pending_start {
            // Let one frame render the loading overlay, then start the
            // background import on the next frame.
            self.loading_frames = self.loading_frames.saturating_add(1);
            if self.loading_frames >= 2 {
                self.pending_start = false;
                self.loading_frames = 0;
                self.begin_async_load();
            }
            return;
        }
        if self.loading_rx.is_some() {
            self.poll_loading();
            return;
        }
        if self.screen == Screen::Menu {
            return;
        }
        if self.injection.is_open() && input.pressed(KeyCode::KeyR) {
            self.injection.reset();
        }
        let stress_before = self.stress.percent();
        let mut events = std::mem::take(&mut self.pending_events);
        if self.dialogue.is_active() {
            self.dialogue_keyboard(input, &mut events);
        }
        self.dialogue.update(dt, &mut events);
        self.play_dialogue_audio(&events);
        for event in &events {
            if let DialogueEvent::ChoiceSelected { speaker, .. } = event
                && speaker == "Стресс"
                && self.stress.percent() < 100
            {
                self.stress.increase(10);
            }
            if let DialogueEvent::Finished { id } = event
                && id == "chapter_one_end"
                && self.room == Room::Toilet
                && self.ending.is_none()
            {
                self.ending = Some(Ending { elapsed: 0.0 });
            }
        }
        if self.room == Room::Office {
            // Remember the patient's complaint lines for the paper card.
            let current_line = self
                .dialogue
                .current_line()
                .map(|line| (line.id.clone(), line.text.clone()));
            if let Some(office) = &mut self.office
                && let Some((line_id, text)) = current_line
                && let Some(case) = office.patients.current_case()
            {
                let complaint = case.dialogue_id("complaint");
                let shown = events.iter().any(|event| {
                    matches!(
                        event,
                        DialogueEvent::LineShown { id, line_id: shown, .. }
                            if *id == complaint && *shown == line_id
                    )
                });
                if shown {
                    office.patients.push_note(&text);
                }
            }
            let paper = self.uses_paper();
            let mut book_side = None;
            if let Some(office) = &mut self.office {
                office.handle_events(&events, &mut self.stress);
                office.handbook_open = self.handbook.is_visible();
                office.book_fractions = self.handbook.fractions();
                office.report_paper = paper;
                office.filling = self.injection.is_open();
                let dialogue_busy = desk_captured_input
                    || self.dialogue.is_active()
                    || self.handbook.is_visible()
                    || self.injection.is_open();
                office.update(
                    dt,
                    input,
                    dialogue_busy,
                    &mut self.assets,
                    &self.root,
                    &mut self.stress,
                );
                office.refresh_clipboard_paper(&mut self.assets, &self.dialogue, input);
                office.update_injection(dt, input, &self.assets, &mut self.injection);
                if office.take_book_click() {
                    self.handbook.open();
                }
                book_side = office.take_book_click_side();
                if office.take_kit_click() {
                    self.injection.open();
                }
            }
            let destination = self.office.as_ref().and_then(|office| office.destination());
            self.marker.update(destination, dt);
            if self.handbook.is_open() {
                let mut limit = false;
                if input.pressed(KeyCode::ArrowRight) {
                    limit |= self.handbook.next();
                }
                if input.pressed(KeyCode::ArrowLeft) {
                    limit |= self.handbook.back();
                }
                if limit {
                    play_handbook_limit(&self.audio);
                }
            }
            if let Some(side) = book_side
                && self.handbook.is_open()
                && self.handbook.is_settled()
            {
                let limit = match side {
                    crate::office::BookSide::Left => self.handbook.back(),
                    crate::office::BookSide::Right => self.handbook.next(),
                };
                if limit {
                    play_handbook_limit(&self.audio);
                }
            }
            self.update_examination(dt, input, desk_captured_input);
            let mut fresh = Vec::new();
            let requests = self
                .office
                .as_mut()
                .map(Office::take_requests)
                .unwrap_or_default();
            for id in requests {
                if self.dialogue.is_active() {
                    break;
                }
                if let Err(error) = self.start_dialogue(&id, &mut fresh) {
                    self.last_error = Some(format!("Couldn't open dialogue {id}: {error:#}"));
                }
            }
            self.pending_events = fresh;
            let upcoming = self
                .office
                .as_ref()
                .and_then(|office| office.upcoming_travel);
            if let Some(destination) = upcoming {
                self.begin_prefetch(destination);
            }
            let travel = self
                .office
                .as_mut()
                .and_then(|office| office.pending_travel.take());
            if let Some(destination) = travel {
                self.request_room(destination);
            }
        } else {
            self.examination.set_breathing(&self.audio, None);
            let dialogue_busy = self.dialogue.is_active();
            let mut travel = None;
            let mut upcoming = None;
            if let (Some(office), Some(location)) = (&mut self.office, &mut self.location) {
                location.update(
                    dt,
                    input,
                    dialogue_busy,
                    &mut office.player,
                    &mut self.assets,
                    &self.root,
                );
                upcoming = location.upcoming_travel;
                travel = location.pending_travel.take();
            }
            if let Some(destination) = upcoming {
                self.begin_prefetch(destination);
            }
            if let Some(destination) = travel {
                self.request_room(destination);
            }
            if self.room_loading.is_some() {
                return;
            }
            if let Some(location) = &self.location
                && location.chapter_ready
                && !self.chapter_dialogue_started
                && !self.dialogue.is_active()
            {
                let mut fresh = Vec::new();
                if let Err(error) = self.start_dialogue("chapter_one_end", &mut fresh) {
                    self.last_error =
                        Some(format!("Couldn't open dialogue chapter_one_end: {error:#}"));
                } else {
                    self.chapter_dialogue_started = true;
                    self.pending_events.extend(fresh);
                }
            }
            if let Some(ending) = &mut self.ending {
                ending.elapsed += dt;
            }
        }
        if self.room == Room::Office {
            let current = self
                .office
                .as_ref()
                .and_then(|office| office.patients.clipboard_progress());
            if let Some(path) = clipboard_sound_cue(self.clipboard_prev_progress, current) {
                let gain = if path.ends_with("paper_rustle.ogg") {
                    0.32
                } else {
                    0.45
                };
                self.audio.play_detached(path, gain);
            }
            self.clipboard_prev_progress = current;
        }
        let stress_after = self.stress.percent();
        if stress_after > stress_before {
            self.audio
                .play_detached("stress/audio/stress_up.ogg", 0.251);
        } else if stress_after < stress_before {
            self.audio
                .play_detached("stress/audio/stress_down.ogg", 0.251);
        }
        if stress_after >= 80 && !self.alarm_played {
            self.audio
                .play_detached("stress/audio/stress_alarm.ogg", 0.2);
            self.alarm_played = true;
        } else if stress_after < 80 {
            self.alarm_played = false;
        }
        if let Some(office) = &self.office {
            self.hud.update(
                dt,
                self.stress.percent(),
                office.patients.earnings,
                office.patients.is_complete(),
            );
        }
    }

    fn update_examination(&mut self, dt: f32, input: &Input, desk_captured_input: bool) {
        let Some((patient, enabled, rapid)) = (|| {
            let office = self.office.as_ref()?;
            let has_patient = office.seated && office.patients.has_consultation();
            let patient = has_patient.then(|| office.patients.current_index());
            let enabled = !desk_captured_input
                && office.seated
                && office.patients.in_consultation()
                && !self.dialogue.is_active()
                && !self.handbook.is_visible()
                && !self.injection.is_open();
            let rapid = office
                .patients
                .current_case()
                .is_some_and(|case| case.rapid_breathing);
            Some((patient, enabled, rapid))
        })() else {
            self.examination.set_breathing(&self.audio, None);
            self.examination.hide_tools();
            return;
        };
        self.examination.sync_patient(patient);
        let contact = if enabled {
            self.office
                .as_ref()
                .and_then(|office| office.patient_contact(input, &self.assets))
        } else {
            None
        };
        let camera = self
            .office
            .as_ref()
            .map(|office| office.camera.current.rotation)
            .unwrap_or(glam::Quat::IDENTITY);
        if enabled {
            if input.pressed(KeyCode::Digit1) {
                self.examination.mode = ExamMode::Dialogue;
            } else if input.pressed(KeyCode::Digit2) {
                self.examination.mode = ExamMode::Palpation;
            } else if input.pressed(KeyCode::Digit3) {
                self.examination.mode = ExamMode::Stethoscope;
            }
            if input.left_pressed
                && self.examination.mode == ExamMode::Dialogue
                && contact.is_some()
                && let Some(office) = &mut self.office
            {
                office.repeat_complaint();
            }
        }
        let hovered = enabled && self.examination.mode == ExamMode::Dialogue && contact.is_some();
        self.examination.update_patient_glow(hovered, dt);
        self.examination.update_palpation(
            (enabled && self.examination.mode == ExamMode::Palpation)
                .then_some(contact)
                .flatten(),
            input.left,
            dt,
        );
        let pressing = enabled
            && self.examination.mode == ExamMode::Palpation
            && input.left
            && contact.is_some();
        let reaction_started = pressing && !self.examination.reaction_pressing();
        self.examination.set_reaction_pressing(pressing);
        let (reaction_contact, reaction_bone) =
            if enabled && self.examination.mode == ExamMode::Palpation {
                match contact {
                    Some(contact) => (Some((contact.point, contact.normal)), contact.bone),
                    None => (None, None),
                }
            } else {
                (None, None)
            };
        let strength = self.examination.palpation_pressure();
        if let Some(office) = &mut self.office
            && let Some(actor) = office.patients.actor_mut()
        {
            actor.touch_reaction(
                &self.assets,
                reaction_contact,
                reaction_bone,
                pressing,
                reaction_started,
                strength,
                dt,
            );
        }
        match (enabled, self.examination.mode, contact) {
            (true, ExamMode::Dialogue, _) => self.examination.hide_tools(),
            (true, ExamMode::Palpation, Some(contact)) => {
                self.examination
                    .show_palpation(&contact, camera, input.left);
            }
            (true, ExamMode::Stethoscope, Some(contact)) if contact.chest => {
                self.examination
                    .show_stethoscope(&contact, camera, input.left);
            }
            _ => self.examination.hide_tools(),
        }
        let listening = enabled
            && self.examination.mode == ExamMode::Stethoscope
            && input.left
            && contact.is_some_and(|contact| contact.chest);
        let wanted = if listening {
            Some(if rapid {
                BREATHING_RAPID
            } else {
                BREATHING_NORMAL
            })
        } else {
            None
        };
        self.examination.set_breathing(&self.audio, wanted);
    }

    fn play_dialogue_audio(&mut self, events: &[DialogueEvent]) {
        for event in events {
            match event {
                DialogueEvent::Started { .. } => {
                    self.audio
                        .play_detached("dialogue/audio/dialog_open.ogg", 0.251);
                }
                DialogueEvent::Finished { .. } => {
                    self.audio
                        .play_detached("dialogue/audio/dialog_close.ogg", 0.251);
                    self.voice = None;
                }
                DialogueEvent::LineShown { sound, .. } => {
                    self.voice = None;
                    if let Some(sound) = sound {
                        self.voice = self.audio.play(sound, 0.398);
                    }
                }
                DialogueEvent::TypeTick => {
                    Audio::trim_queue(&mut self.typing, 4);
                    let speed = self.audio.next_pitch();
                    if let Some(handle) =
                        self.audio
                            .play_with_speed("dialogue/audio/dialog_type.ogg", 0.063, speed)
                    {
                        self.typing.push_back(handle);
                    }
                }
                DialogueEvent::ChoiceSelected { .. } => {
                    self.audio
                        .play_detached("dialogue/audio/dialog_select.ogg", 0.282);
                }
                DialogueEvent::Failed { .. } => {}
            }
        }
    }

    fn dialogue_keyboard(&mut self, input: &Input, events: &mut Vec<DialogueEvent>) {
        let phase = self.dialogue.phase();
        let advance = input.pressed(KeyCode::Enter)
            || input.pressed(KeyCode::NumpadEnter)
            || input.pressed(KeyCode::Space);
        const DIGITS: [KeyCode; 9] = [
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
        ];
        let digit = || DIGITS.iter().position(|key| input.pressed(*key));
        let paper = self.uses_paper();
        let action = match phase {
            DialoguePhase::Typing if paper || advance || input.left_pressed => {
                Some(DialogueAction::Advance)
            }
            DialoguePhase::Continue if advance => Some(DialogueAction::Advance),
            DialoguePhase::Choices if paper => self.office.as_ref().and_then(|office| {
                if !office.camera.clipboard_ready() {
                    return None;
                }
                if let Some(index) = digit() {
                    let choices = self.dialogue.choices();
                    return choices.get(index).map(|choice| {
                        if self.dialogue.choice_is_exit(choice) {
                            DialogueAction::Close
                        } else {
                            DialogueAction::Choose(index)
                        }
                    });
                }
                if !input.left_pressed {
                    return None;
                }
                office.paper_action_at(input).map(|action| match action {
                    PaperAction::Close => DialogueAction::Close,
                    PaperAction::Choose(index) => DialogueAction::Choose(index),
                })
            }),
            DialoguePhase::Choices => digit().map(DialogueAction::Choose),
            _ => None,
        };
        if let Some(action) = action {
            self.dialogue.apply(action, events);
        }
    }

    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        actions: &mut UiActions,
        dialogue_actions: &mut Vec<DialogueAction>,
    ) {
        if self.room_loading.is_some() {
            draw_loading_progress(ctx, self.room_label, self.room_progress);
            return;
        }
        if self.room_waiting.is_some() {
            let (label, progress) = self
                .prefetch_progress()
                .unwrap_or(("Загрузка комнаты", 0.9));
            draw_loading_progress(ctx, label, progress);
            return;
        }
        if self.pending_start || self.loading_rx.is_some() {
            draw_loading(ctx, self.loading_stage);
            return;
        }
        if self.screen == Screen::Menu {
            let mut menu_actions = MenuActions::default();
            menu::show(
                ctx,
                &mut self.settings_open,
                self.fullscreen,
                &mut self.sound_on,
                &mut menu_actions,
            );
            actions.start_game |= menu_actions.start_game;
            actions.exit |= menu_actions.exit;
            if menu_actions.set_fullscreen.is_some() {
                actions.set_fullscreen = menu_actions.set_fullscreen;
            }
        } else if let Some(office) = &self.office {
            if !self.uses_paper() {
                self.dialogue_view
                    .show(ctx, &self.dialogue, dialogue_actions);
            }
            self.hud.show(
                ctx,
                self.stress.percent(),
                office.patients.earnings,
                office.patients.is_complete(),
                office.patients.patient_count(),
            );
            if office.seated
                && office.patients.in_consultation()
                && !self.handbook.is_visible()
                && !self.injection.is_open()
            {
                self.examination.show(ctx, &self.root, true);
            }
        }
        if self.screen == Screen::Office
            && self.room == Room::Office
            && self.holo.is_none()
            && let Some(office) = &self.office
            && let Some(destination) = office.destination()
        {
            let screen = ctx.content_rect();
            let aspect = screen.width() / screen.height().max(1.0);
            let view_projection = office.camera.view_projection(aspect);
            let time = ctx.input(|input| input.time) as f32;
            crate::markers::draw(ctx, view_projection, destination, time);
        }
        self.handbook.show(ctx);
        if self.injection.is_open() {
            let size = ctx.content_rect().size();
            let guide = self
                .office
                .as_ref()
                .and_then(|office| office.injection_guide(Vec2::new(size.x, size.y)));
            if self.injection.show(ctx, guide) {
                self.injection.close();
            }
        }
        if let Some(ending) = &self.ending {
            draw_ending(ctx, ending.elapsed);
        }
        if let Some(error) = &self.last_error {
            egui::Area::new(egui::Id::new("game_error"))
                .order(egui::Order::Tooltip)
                .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -24.0])
                .show(ctx, |ui| {
                    let text = egui::RichText::new(error)
                        .color(egui::Color32::from_rgb(255, 190, 190))
                        .size(16.0);
                    egui::Frame::new()
                        .fill(egui::Color32::from_black_alpha(200))
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.label(text);
                        });
                });
        }
    }

    pub fn handle_ui_actions(
        &mut self,
        actions: &UiActions,
        dialogue_actions: &mut Vec<DialogueAction>,
    ) {
        if actions.start_game {
            self.request_start();
        }
        let mut events = Vec::new();
        for action in dialogue_actions.drain(..) {
            self.dialogue.apply(action, &mut events);
        }
        self.pending_events.extend(events);
    }

    pub fn close_dialogue(&mut self) {
        if self.dialogue.is_active() {
            let mut events = Vec::new();
            self.dialogue.apply(DialogueAction::Close, &mut events);
            self.pending_events.extend(events);
        }
    }

    /// Build render objects and camera data for the current frame.
    pub fn prepare_frame<'a>(
        &'a self,
        aspect: f32,
        objects: &mut Vec<PbrObject<'a>>,
    ) -> Option<FrameInfo> {
        if self.room_loading.is_some() {
            return None;
        }
        let office = self.office.as_ref()?;
        if self.room == Room::Office {
            crate::frame_objects(&office.level, objects);
            office.door_highlight.append(objects);
            if matches!(office.hover(), Hover::Chair | Hover::Desk) {
                if !office.seated
                    && let Some(desk) = office.workstation_outlines[0]
                {
                    objects.push(crate::interaction_outline::render(desk));
                }
                if let Some(chair) = office.workstation_outlines[1] {
                    objects.push(crate::interaction_outline::render(chair));
                }
            }
            office.player.append_objects(objects);
            let patient_start = objects.len();
            if let Some(actor) = office.patients.actor() {
                actor.append_objects(objects);
            }
            let glow = self.examination.patient_glow();
            if glow > 0.0 {
                let color = [0.073, 0.787, 0.492, glow];
                for object in &mut objects[patient_start..] {
                    object.glow = color;
                }
            }
            if let Some((point, normal, radius, depth)) = self.examination.palpation_indent() {
                let indent = astrae_render::Indent {
                    point,
                    normal,
                    radius,
                    depth,
                };
                for object in &mut objects[patient_start..] {
                    object.indent = Some(indent);
                }
            }
            for prop in &office.props {
                prop.append_objects(objects);
            }
            if let Some(book) = &office.book_prop {
                let start = objects.len();
                book.append_objects(objects);
                if matches!(office.hover(), Hover::Book) {
                    for object in &mut objects[start..] {
                        object.glow = HOVER_GLOW;
                        object.outline = true;
                    }
                }
            }
            if let (Some(holo), Some(destination)) = (&self.holo, self.marker.destination) {
                if let Some(mesh) = holo.arrows.frame_at(self.marker.arrow_time()) {
                    objects.push(PbrObject::new(
                        mesh,
                        holo.material,
                        HoloMarkers::arrows_transform(destination),
                    ));
                }
                let delay = holo.safe_zone_delay();
                if self.marker.elapsed >= delay
                    && let Some(mesh) = holo.safe_zone.loop_frame_at(self.marker.elapsed - delay)
                {
                    objects.push(PbrObject::new(
                        mesh,
                        holo.material,
                        HoloMarkers::zone_transform(destination),
                    ));
                }
            }
            self.examination.append_tools(objects);
            return Some(FrameInfo {
                view_projection: office.camera.view_projection(aspect),
                camera_position: office.camera.current.position,
                ambient: crate::ambient(&office.level.environment),
                clear: crate::clear_color(&office.level.environment),
                lights: office.level.lights.clone(),
                reflection: None,
                time: self.time,
                post: astrae_render::PostProcess {
                    skybox: office.level.environment.hdri_background,
                    ..room_post(self.room)
                },
                environment: office
                    .level
                    .authored_environment()
                    .unwrap_or_else(|| room_environment(self.room)),
                environment_maps: office.level.environment_maps.clone(),
            });
        }
        let location = self.location.as_ref()?;
        crate::frame_objects(&location.level, objects);
        location.door_highlight.append(objects);
        if let LocationHover::Seat(index) = location.hover()
            && let Some(outline) = location.seat_outlines.get(index).copied().flatten()
        {
            objects.push(crate::interaction_outline::render(outline));
        }
        office.player.append_objects(objects);
        for prop in &location.props {
            prop.append_objects(objects);
        }
        if let Some(intruder) = &location.intruder {
            intruder.append_objects(objects);
        }
        let eye = location.camera.eye();
        let reflection = (self.room == Room::Toilet && eye.x > MIRROR_GLASS_X + 0.02).then(|| {
            let mirror = Mat4::from_translation(Vec3::X * (2.0 * MIRROR_GLASS_X))
                * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
            ReflectionInfo {
                view_projection: location.camera.view_projection(aspect) * mirror,
                camera_position: Vec3::new(2.0 * MIRROR_GLASS_X - eye.x, eye.y, eye.z),
            }
        });
        Some(FrameInfo {
            view_projection: location.camera.view_projection(aspect),
            camera_position: eye,
            ambient: crate::ambient(&location.level.environment),
            clear: crate::clear_color(&location.level.environment),
            lights: location.level.lights.clone(),
            reflection,
            time: self.time,
            post: astrae_render::PostProcess {
                skybox: location.level.environment.hdri_background,
                ..room_post(self.room)
            },
            environment: location
                .level
                .authored_environment()
                .unwrap_or_else(|| room_environment(self.room)),
            environment_maps: location.level.environment_maps.clone(),
        })
    }
}

/// Lighting look per room, calibrated to the original AgX/bloom/SSAO setup.
fn room_post(room: Room) -> astrae_render::PostProcess {
    use astrae_render::{AntiAliasing, PostProcess, Tonemap};
    let tune = |name: &str, default: f32| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    let office = room == Room::Office;
    let mut post = PostProcess {
        tonemap: Tonemap::AgX,
        exposure: tune("ASTRAE_POST_EXPOSURE", if office { 1.15 } else { 1.45 }),
        saturation: if office { 1.28 } else { 1.12 },
        contrast: if office { 1.06 } else { 1.03 },
        gamma: if office { 0.9 } else { 1.0 },
        tint: if office {
            [1.05, 1.0, 0.93]
        } else if room == Room::Corridor {
            [0.98, 1.0, 1.03]
        } else {
            [1.0, 1.01, 0.99]
        },
        bloom_intensity: tune("ASTRAE_POST_BLOOM", if office { 0.07 } else { 0.045 }),
        bloom_threshold: tune("ASTRAE_POST_BLOOM_THRESHOLD", 1.6),
        bloom_softness: 0.5,
        ao_strength: tune("ASTRAE_POST_AO", 0.7),
        ao_radius: if office { 0.24 } else { 0.27 },
        ao_bias: 0.02,
        anti_aliasing: match std::env::var("ASTRAE_GAME_AA").as_deref() {
            Ok("off") => AntiAliasing::Off,
            Ok("fxaa") => AntiAliasing::Fxaa,
            Ok("smaa") => AntiAliasing::Smaa,
            Ok("taa") => AntiAliasing::Taa,
            _ if office => AntiAliasing::Smaa,
            _ => AntiAliasing::Taa,
        },
        temporal_view: room as u32,
        skybox: false,
        deband_dither: true,
        contact_shadows: room_contact_shadows(room),
        transparent_background: false,
    };
    post
}

fn room_contact_shadows(room: Room) -> Option<astrae_render::ContactShadows> {
    let office = room == Room::Office;
    let enabled = std::env::var("ASTRAE_CONTACT_SHADOWS")
        .ok()
        .map_or(!office || !cfg!(target_os = "macos"), |value| value != "0");
    enabled.then_some(astrae_render::ContactShadows {
        length: 0.14,
        thickness: 0.035,
        steps: if office { 8 } else { 16 },
    })
}

/// The office uses the authored `office_probe.ktx2` reflection probe; the
/// corridor and toilet rely on ambient + direct lights like the original.
fn room_environment(room: Room) -> [f32; 2] {
    let intensity = std::env::var("ASTRAE_ENV_INTENSITY")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.35);
    if room == Room::Office {
        [intensity, 0.0]
    } else {
        [0.0, 0.0]
    }
}

fn play_handbook_limit(audio: &astrae_audio::Audio) {
    let gain = 10.0_f32.powf(-14.0 / 20.0);
    audio.play_detached_with_speed("dialogue/audio/dialog_hover.ogg", gain, 0.75);
}

/// Sound cue when the clipboard is picked up (first appearance) and when it
/// lands on the desk (the landing contact happens at 82 % of the flight).
fn clipboard_sound_cue(previous: Option<f32>, current: Option<f32>) -> Option<&'static str> {
    match (previous, current) {
        (None, Some(_)) => Some("audio/clipboard/paper_rustle.ogg"),
        (Some(prev), Some(cur)) if prev < 0.82 && cur >= 0.82 => {
            Some("audio/clipboard/clipboard_land.ogg")
        }
        _ => None,
    }
}

fn load_room(
    destination: Room,
    root: &Path,
    assets: &mut Assets,
) -> Result<(Level, RoomNav, TravelCamera)> {
    let level = scene::load(&root.join(destination.asset()), root, assets)?;
    let nav = RoomNav::new(destination);
    let camera = TravelCamera::from_level(destination, &level);
    Ok((level, nav, camera))
}

/// Only the office scene (or an editor snapshot of it) can replace the default
/// office level; corridor/toilet scenes keep the normal chapter flow.
fn office_scene_candidate(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let named = |name: &str| {
        path.file_name()
            .map(|file| file.to_string_lossy().to_ascii_lowercase().contains(name))
            .unwrap_or(false)
    };
    if named("doctor_office") {
        return true;
    }
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.contains("\"Кабинет\"") || text.contains("\"Office\"")
}

fn load_office(
    root: &Path,
    office_scene: Option<&Path>,
    assets: &mut Assets,
    report: &mut dyn FnMut(LoadStage),
) -> Result<LoadedOffice> {
    report(LoadStage::Level);
    let level_path = office_scene
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.join("levels/doctor_office.scene"));
    let mut level = scene::load(&level_path, root, assets)?;
    level.apply_office_floor(assets);
    report(LoadStage::Patients);
    let patients = Patients::load(root)?;
    report(LoadStage::Player);
    let player = Character::spawn(
        assets,
        &root.join("scenes/character/assembled.glb"),
        SPAWN,
        SPAWN_YAW,
        PLAYER_SCALE,
    )?;
    if let Err(error) = assets.load_model(&root.join(ROBE_ASSET)) {
        eprintln!("Cannot preload the robe: {error:#}");
    }
    report(LoadStage::Props);
    let mut office =
        Office::new(level, player, patients).context("office level has no usable camera")?;
    office.add_props(assets, root)?;
    report(LoadStage::Tools);
    let mut examination = Examination::new();
    examination.load_tools(assets, root)?;
    let holo = HoloMarkers::load(assets, root).unwrap_or_else(|error| {
        eprintln!("Cannot load hologram markers: {error:#}");
        None
    });
    Ok(LoadedOffice {
        office,
        examination,
        holo,
    })
}

fn draw_loading(ctx: &egui::Context, stage: LoadStage) {
    draw_loading_progress(ctx, stage.label(), stage.progress());
}

fn draw_loading_progress(ctx: &egui::Context, label: &str, progress: f32) {
    let screen = ctx.content_rect();
    let time = ctx.input(|input| input.time);
    let dots = ".".repeat(1 + (time * 2.0) as usize % 3);
    let scale = (screen.width() / 1920.0).min(screen.height() / 1080.0);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("loading_screen"),
    ));
    painter.rect_filled(screen, 0.0, egui::Color32::BLACK);
    painter.text(
        screen.center() - egui::vec2(0.0, 18.0 * scale),
        egui::Align2::CENTER_CENTER,
        format!("Загрузка{dots}"),
        egui::FontId::new(
            42.0 * scale,
            egui::FontFamily::Name("LiberationSansBold".into()),
        ),
        egui::Color32::from_rgb(225, 231, 224),
    );
    painter.text(
        screen.center() + egui::vec2(0.0, 34.0 * scale),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(17.0 * scale),
        egui::Color32::from_rgb(140, 153, 146),
    );
    let bar = egui::Rect::from_center_size(
        screen.center() + egui::vec2(0.0, 76.0 * scale),
        egui::vec2(420.0 * scale, 4.0 * scale),
    );
    painter.rect_filled(bar, 2.0 * scale, egui::Color32::from_rgb(34, 44, 40));
    let progress = progress.clamp(0.0, 1.0);
    let fill = egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * progress, bar.height()));
    painter.rect_filled(fill, 2.0 * scale, egui::Color32::from_rgb(120, 214, 176));
}

fn draw_ending(ctx: &egui::Context, elapsed: f32) {
    let screen = ctx.content_rect();
    let alpha = (elapsed / 3.0).clamp(0.0, 1.0);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("chapter_ending"),
    ));
    painter.rect_filled(
        screen,
        0.0,
        egui::Color32::from_black_alpha((alpha * 255.0) as u8),
    );
    if elapsed >= 3.0 {
        let scale = (screen.width() / 1920.0).min(screen.height() / 1080.0);
        painter.text(
            screen.center(),
            egui::Align2::CENTER_CENTER,
            "Конец первой главы",
            egui::FontId::new(
                64.0 * scale,
                egui::FontFamily::Name("LiberationSansBold".into()),
            ),
            egui::Color32::WHITE,
        );
    }
}

/// Camera-space position of a floor ray intersection, used by tests.
#[allow(dead_code)]
pub fn floor_hit(origin: Vec3, direction: Vec3) -> Option<Vec3> {
    if direction.y.abs() < 1e-5 {
        return None;
    }
    let t = -origin.y / direction.y;
    (t > 0.0).then(|| origin + direction * t)
}

#[allow(dead_code)]
fn _screen_location(path: &Path) -> &Path {
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogue::runtime::DialoguePhase;
    use winit::keyboard::KeyCode;

    fn root() -> PathBuf {
        crate::test_assets_root()
    }

    fn dialogue_key(game: &Game) -> Option<KeyCode> {
        if !game.has_active_dialogue() {
            return None;
        }
        match game.dialogue.phase() {
            DialoguePhase::Typing | DialoguePhase::Continue => Some(KeyCode::Space),
            DialoguePhase::Choices => Some(KeyCode::Digit1),
            DialoguePhase::Closed => None,
        }
    }

    #[test]
    fn menu_starts_the_office_and_loads_character_and_patients() {
        let mut game = Game::silent(root());
        assert!(matches!(game.screen, Screen::Menu));
        assert!(game.office.is_none());
        game.start_game().expect("office starts");
        assert!(matches!(game.screen, Screen::Office));
        let office = game.office.as_ref().expect("office exists");
        assert_eq!(office.patients.patient_count(), 3);
        assert_eq!(office.props.len(), 5);
        assert!(
            !office.props[3].visible,
            "the clipboard waits for the patient"
        );
        assert!(!office.seated);
        assert!(game.assets.model_ids().len() > 10);
        assert_eq!(game.stress.percent(), 0);
    }

    #[test]
    fn corridor_and_toilet_transitions_reach_the_chapter_ending() {
        let mut game = Game::silent(root());
        game.start_game().unwrap();
        game.debug_travel(Room::Corridor).expect("corridor loads");
        assert_eq!(game.room, Room::Corridor);
        assert!(game.location.is_some());
        assert_eq!(
            game.office.as_ref().unwrap().player.position,
            CORRIDOR_ARRIVAL
        );
        {
            let mut objects = Vec::new();
            let info = game
                .prepare_frame(1280.0 / 720.0, &mut objects)
                .expect("corridor frame");
            assert!(info.reflection.is_none(), "no mirrors in the corridor");
        }
        {
            let corridor = game.location.as_ref().unwrap();
            assert_eq!(corridor.props.len(), 1, "waiting visitors are animated");
            assert!(
                !corridor.level.hidden_objects.is_empty(),
                "the static visitor meshes are hidden"
            );
            let mut input = Input {
                screen_size: Vec2::new(1280.0, 720.0),
                ..Default::default()
            };
            for _ in 0..10 {
                input.pressed.clear();
                game.update(1.0 / 60.0, &input);
            }
            assert!(
                game.location.as_ref().unwrap().props[0].animation_time() > 0.0,
                "the visitor idle clips advance"
            );
            let center_before = game.location.as_ref().unwrap().camera.center;
            input.middle = true;
            input.mouse_delta = Vec2::new(24.0, 0.0);
            game.update(1.0 / 60.0, &input);
            input.middle = false;
            input.mouse_delta = Vec2::ZERO;
            let center_after = game.location.as_ref().unwrap().camera.center;
            assert!(
                center_after.distance(center_before) > 0.01,
                "middle-mouse drag pans the travel camera"
            );
        }

        game.debug_travel(Room::Toilet).expect("toilet loads");
        assert_eq!(game.room, Room::Toilet);
        assert_eq!(
            game.office.as_ref().unwrap().player.position,
            TOILET_ARRIVAL
        );
        {
            let mut objects = Vec::new();
            let info = game
                .prepare_frame(1280.0 / 720.0, &mut objects)
                .expect("toilet frame");
            assert!(
                info.reflection.is_some(),
                "toilet mirrors render a reflection"
            );
            let mirrors = objects.iter().filter(|object| object.mirror).count();
            assert_eq!(
                mirrors, 2,
                "both mirror glasses use screen-space reflection"
            );
        }
        assert!(game.debug_sit_toilet(0));

        let mut input = Input {
            screen_size: Vec2::new(1280.0, 720.0),
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        for _ in 0..40 {
            input.pressed.clear();
            game.update(dt, &input);
        }
        let doors = game.location.as_ref().unwrap().door_amounts();
        assert!(doors[0] > 0.9, "the occupied cubicle door is closed");
        assert!(doors[1] < 0.01, "the empty cubicle door stays open");
        let mut saw_chapter_dialogue = false;
        for _ in 0..(60 * 30) {
            input.pressed.clear();
            if let Some(key) = dialogue_key(&game) {
                input.pressed.insert(key);
            }
            if game.dialogue.session_id() == Some("chapter_one_end") {
                saw_chapter_dialogue = true;
            }
            game.update(dt, &input);
        }
        assert!(saw_chapter_dialogue, "chapter_one_end dialogue starts");
        assert!(game.location.as_ref().unwrap().chapter_started);
        let ending = game.ending.as_ref().expect("ending fades in");
        assert!(ending.elapsed >= 3.0, "fade completes");
        let doors = game.location.as_ref().unwrap().door_amounts();
        assert!(
            doors[0] < 0.01,
            "the door reopens when the doctor leaves the seat"
        );
        let player_position = game.office.as_ref().unwrap().player.position;
        assert!(
            player_position.z > -0.5,
            "the doctor walks out of the cubicle before the ending, z={}",
            player_position.z
        );
        assert!(!game.has_active_dialogue());
        assert!(game.last_error.is_none(), "{:?}", game.last_error);
    }

    fn project(view_projection: Mat4, world: Vec3, width: f32, height: f32) -> Vec2 {
        let clip = view_projection * world.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        Vec2::new((ndc.x * 0.5 + 0.5) * width, (0.5 - ndc.y * 0.5) * height)
    }

    fn complete_shift(game: &mut Game, input: &mut Input) {
        let dt = 1.0 / 60.0;
        for _ in 0..(60 * 60) {
            input.pressed.clear();
            if let Some(key) = dialogue_key(game) {
                input.pressed.insert(key);
            }
            if !game.has_active_dialogue()
                && let Some(office) = &game.office
            {
                if !office.seated && !office.patients.is_complete() && !office.flow.locks_controls()
                {
                    game.debug_sit();
                } else if office.seated
                    && office.patients.has_consultation()
                    && !office.patients.is_complete()
                {
                    game.debug_open_report();
                }
            }
            game.update(dt, input);
            if game
                .office
                .as_ref()
                .is_some_and(|office| office.patients.is_complete())
            {
                return;
            }
        }
        panic!("shift did not complete");
    }

    #[test]
    fn clicking_the_unlocked_door_walks_to_corridor_then_toilet_and_sits() {
        let mut game = Game::silent(root());
        game.start_game().unwrap();
        let width = 1280.0;
        let height = 720.0;
        let aspect = width / height;
        let mut input = Input {
            screen_size: Vec2::new(width, height),
            ..Default::default()
        };
        complete_shift(&mut game, &mut input);
        for _ in 0..(60 * 2) {
            input.pressed.clear();
            game.update(1.0 / 60.0, &input);
        }
        // Click the office entrance door in the gameplay camera.
        let door = Vec3::new(2.0, 1.2, -2.94);
        let office = game.office.as_ref().unwrap();
        let screen = project(office.camera.view_projection(aspect), door, width, height);
        input.mouse_position = Some(screen);
        input.left_pressed = true;
        game.update(1.0 / 60.0, &input);
        input.left_pressed = false;
        assert!(
            game.office.as_ref().unwrap().destination().is_some(),
            "walking to the door has a destination marker"
        );
        assert!(
            game.prefetch.is_some(),
            "clicking the door starts preloading the corridor while walking"
        );
        for _ in 0..(60 * 12) {
            input.pressed.clear();
            game.update(1.0 / 60.0, &input);
            if game.room_loading.is_some() || game.room_waiting.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
            if game.room == Room::Corridor {
                break;
            }
        }
        assert_eq!(
            game.room,
            Room::Corridor,
            "office door leads to the corridor"
        );
        assert!(
            game.prefetch.is_none() && game.room_loading.is_none(),
            "the preloaded corridor is installed without a blocking load"
        );
        // Click the WC door.
        let wc_door = Vec3::new(6.0, 1.2, -8.0);
        let location = game.location.as_ref().unwrap();
        let screen = project(
            location.camera.view_projection(aspect),
            wc_door,
            width,
            height,
        );
        input.mouse_position = Some(screen);
        input.left_pressed = true;
        game.update(1.0 / 60.0, &input);
        input.left_pressed = false;
        for _ in 0..(60 * 30) {
            input.pressed.clear();
            game.update(1.0 / 60.0, &input);
            if game.room_loading.is_some() || game.room_waiting.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
            if game.room == Room::Toilet {
                break;
            }
        }
        assert_eq!(
            game.room,
            Room::Toilet,
            "corridor WC door leads to the toilet"
        );
        // Hover the first toilet seat: it reports a seat target.
        let seat = Vec3::new(-1.35, 0.9, -2.84);
        let location = game.location.as_ref().unwrap();
        let screen = project(location.camera.view_projection(aspect), seat, width, height);
        input.mouse_position = Some(screen);
        input.pressed.clear();
        game.update(1.0 / 60.0, &input);
        assert_eq!(
            game.location.as_ref().unwrap().hover(),
            LocationHover::Seat(0),
            "hovering a toilet seat highlights that seat"
        );
        // Click the first toilet seat and wait until the doctor is seated.
        input.left_pressed = true;
        game.update(1.0 / 60.0, &input);
        input.left_pressed = false;
        for _ in 0..(60 * 8) {
            input.pressed.clear();
            game.update(1.0 / 60.0, &input);
            if game
                .location
                .as_ref()
                .is_some_and(|location| location.seated == Some(0))
            {
                break;
            }
        }
        let location = game.location.as_ref().unwrap();
        assert_eq!(
            location.seated,
            Some(0),
            "clicking the toilet seat sits down"
        );
        assert!(location.chapter_started);
        assert!(game.last_error.is_none(), "{:?}", game.last_error);
    }

    #[test]
    fn examination_modes_switch_and_repeat_the_complaint() {
        use crate::examination::ExamMode;
        let mut game = Game::silent(root());
        game.start_game().unwrap();
        let width = 1280.0;
        let height = 720.0;
        let aspect = width / height;
        let mut input = Input {
            screen_size: Vec2::new(width, height),
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        for _ in 0..(60 * 60) {
            input.pressed.clear();
            if let Some(key) = dialogue_key(&game) {
                input.pressed.insert(key);
            }
            if !game.has_active_dialogue()
                && let Some(office) = &game.office
                && !office.seated
                && !office.patients.is_complete()
                && !office.flow.locks_controls()
            {
                game.debug_sit();
            }
            game.update(dt, &input);
            if game
                .office
                .as_ref()
                .is_some_and(|office| office.seated && office.patients.in_consultation())
            {
                break;
            }
        }
        assert!(
            game.office
                .as_ref()
                .is_some_and(|office| office.patients.in_consultation()),
            "reached consultation"
        );
        {
            let clip = &game.office.as_ref().unwrap().props[3];
            assert!(clip.visible, "the delivered clipboard lies on the desk");
            assert!(clip.opacity > 0.99, "the paper has fully faded in");
            let position = clip.transform.w_axis.truncate();
            assert!(
                position.distance(Vec3::new(-1.86, 1.1923, -2.24)) < 0.02,
                "clipboard rests at its desk position, got {position}"
            );
        }
        {
            let paper_id = game
                .office
                .as_ref()
                .unwrap()
                .clipboard_paper_material()
                .expect("the clipboard prints the patient's dynamic paper");
            let material = game.assets.pbr_material(paper_id);
            let texture_id = material
                .base_color_texture
                .expect("dynamic paper has a generated texture");
            let texture = game.assets.texture(texture_id);
            assert_eq!(
                (texture.width, texture.height),
                (crate::paper::WIDTH, crate::paper::HEIGHT)
            );
            assert!(texture.rgba.len() == (texture.width * texture.height * 4) as usize);
        }
        input.pressed.clear();
        input.pressed.insert(KeyCode::Digit2);
        game.update(dt, &input);
        assert_eq!(game.examination.mode, ExamMode::Palpation);
        let chest = Vec3::new(-0.853, 1.2, -2.485);
        let office = game.office.as_ref().unwrap();
        let screen = project(office.camera.view_projection(aspect), chest, width, height);
        input.mouse_position = Some(screen);
        input.pressed.clear();
        game.update(dt, &input);
        assert!(
            game.examination.tools_visible().1,
            "the relaxed hand follows the pointer in palpation mode"
        );
        input.left = true;
        for _ in 0..10 {
            input.pressed.clear();
            game.update(dt, &input);
        }
        assert!(
            game.examination.tools_visible().0,
            "holding the button switches to the pointing hand"
        );
        let indent = game.examination.palpation_indent();
        assert!(
            indent.is_some_and(|(_, _, _, depth)| depth > 0.003),
            "pressure at the contact point indents the skin"
        );
        let reaction = game
            .office
            .as_ref()
            .and_then(|office| office.patients.actor())
            .map(|actor| actor.max_reaction_angle())
            .unwrap_or(0.0);
        assert!(
            reaction > 0.002,
            "the touched joint springs away from the finger ({reaction})"
        );
        let mut objects = Vec::new();
        game.prepare_frame(aspect, &mut objects).unwrap();
        assert!(
            objects.iter().any(|object| object.indent.is_some()),
            "the patient objects receive the indentation"
        );
        input.left = false;
        input.pressed.clear();
        input.pressed.insert(KeyCode::Digit3);
        game.update(dt, &input);
        assert_eq!(game.examination.mode, ExamMode::Stethoscope);
        assert!(
            game.examination.tools_visible().2,
            "the stethoscope follows the chest contact"
        );
        input.pressed.clear();
        input.pressed.insert(KeyCode::Digit1);
        game.update(dt, &input);
        assert_eq!(game.examination.mode, ExamMode::Dialogue);
        assert_eq!(
            game.examination.tools_visible(),
            (false, false, false),
            "tools disappear in dialogue mode"
        );
        for _ in 0..20 {
            let office = game.office.as_ref().unwrap();
            input.mouse_position = Some(project(
                office.camera.view_projection(aspect),
                chest,
                width,
                height,
            ));
            input.pressed.clear();
            game.update(dt, &input);
        }
        assert!(
            game.examination.patient_glow() > 0.9,
            "hovering the patient in dialogue mode eases the highlight in ({})",
            game.examination.patient_glow()
        );

        let patient = Vec3::new(-0.853, 0.9, -2.485);
        let office = game.office.as_ref().unwrap();
        let screen = project(
            office.camera.view_projection(aspect),
            patient,
            width,
            height,
        );
        input.mouse_position = Some(screen);
        input.pressed.clear();
        input.left_pressed = true;
        game.update(dt, &input);
        input.left_pressed = false;
        for _ in 0..10 {
            input.pressed.clear();
            game.update(dt, &input);
            if game.has_active_dialogue() {
                break;
            }
        }
        assert!(
            game.has_active_dialogue(),
            "the complaint dialogue restarts"
        );
        assert_eq!(
            game.office.as_ref().unwrap().patients.debug_phase(),
            "complaint/true"
        );
    }

    #[test]
    fn clicking_the_book_opens_the_handbook_and_escape_closes_it() {
        let mut game = Game::silent(root());
        game.start_game().unwrap();
        let width = 1280.0;
        let height = 720.0;
        let aspect = width / height;
        let mut input = Input {
            screen_size: Vec2::new(width, height),
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        for _ in 0..(60 * 60) {
            input.pressed.clear();
            if let Some(key) = dialogue_key(&game) {
                input.pressed.insert(key);
            }
            if !game.has_active_dialogue()
                && let Some(office) = &game.office
                && !office.seated
                && !office.patients.is_complete()
                && !office.flow.locks_controls()
            {
                game.debug_sit();
            }
            game.update(dt, &input);
            if game
                .office
                .as_ref()
                .is_some_and(|office| office.seated && office.patients.in_consultation())
            {
                break;
            }
        }
        assert!(
            game.office
                .as_ref()
                .is_some_and(|office| office.patients.in_consultation()),
            "reached consultation"
        );
        let book = game.office.as_ref().unwrap().level.named["Book"]
            .transform_point3(Vec3::new(0.0, 0.012, 0.0));
        let office = game.office.as_ref().unwrap();
        let screen = project(office.camera.view_projection(aspect), book, width, height);
        input.mouse_position = Some(screen);
        input.pressed.clear();
        input.left_pressed = true;
        game.update(dt, &input);
        input.left_pressed = false;
        assert_eq!(
            game.office.as_ref().unwrap().hover(),
            Hover::Book,
            "hovering the book reports it as the hover target"
        );
        assert!(
            game.handbook.is_open(),
            "the book click opens the 3D reader"
        );
        for _ in 0..90 {
            input.pressed.clear();
            game.update(dt, &input);
        }
        assert_eq!(game.office.as_ref().unwrap().camera.shot, "book");
        let office = game.office.as_ref().unwrap();
        assert!(
            office.book_fractions.open > 0.9,
            "the Open morph animation finishes, got {}",
            office.book_fractions.open
        );
        assert!(
            office
                .book_prop
                .as_ref()
                .is_some_and(|book| book.morph_weight_sum() > 0.0),
            "the handbook morph targets deform the pages"
        );
        // Click the right page to turn to the second spread.
        let book_transform = game.office.as_ref().unwrap().level.named["Book"];
        let click_page = |game: &mut Game, input: &mut Input, x: f32| {
            let target = book_transform.transform_point3(Vec3::new(x, 0.012, 0.0));
            let office = game.office.as_ref().unwrap();
            let screen = project(office.camera.view_projection(aspect), target, width, height);
            input.mouse_position = Some(screen);
            input.left_pressed = true;
            input.pressed.clear();
            game.update(1.0 / 60.0, input);
            input.left_pressed = false;
            for _ in 0..60 {
                input.pressed.clear();
                game.update(1.0 / 60.0, input);
            }
        };
        click_page(&mut game, &mut input, 0.107);
        assert_eq!(game.handbook.spread(), 1, "right page turns forward");
        assert!(game.office.as_ref().unwrap().book_fractions.page01 > 0.9);
        click_page(&mut game, &mut input, 0.107);
        assert_eq!(
            game.handbook.spread(),
            2,
            "second page turn reaches the end"
        );
        assert!(game.office.as_ref().unwrap().book_fractions.page02 > 0.9);
        click_page(&mut game, &mut input, 0.107);
        assert_eq!(
            game.handbook.spread(),
            2,
            "the last spread does not advance"
        );
        click_page(&mut game, &mut input, -0.107);
        assert_eq!(game.handbook.spread(), 1, "left page turns back");
        input.pressed.insert(KeyCode::Escape);
        game.update(dt, &input);
        assert!(!game.handbook.is_open(), "Escape closes the handbook");
        assert!(
            !game.exit_requested,
            "Escape does not quit while the handbook is open"
        );
        for _ in 0..100 {
            input.pressed.clear();
            game.update(dt, &input);
        }
        assert!(
            !game.handbook.is_visible(),
            "the closing animation finishes and the camera returns"
        );
        assert!(
            game.office.as_ref().unwrap().book_fractions.open < 0.05,
            "the book closes back onto the desk"
        );
    }

    #[test]
    fn clicking_the_clipboard_opens_the_report_with_the_patients_complaint_notes() {
        let mut game = Game::silent(root());
        game.start_game().unwrap();
        let mut input = Input {
            screen_size: Vec2::new(1280.0, 720.0),
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        for _ in 0..(60 * 60) {
            input.pressed.clear();
            if let Some(key) = dialogue_key(&game) {
                input.pressed.insert(key);
            }
            if !game.has_active_dialogue()
                && let Some(office) = &game.office
                && !office.seated
                && !office.patients.is_complete()
                && !office.flow.locks_controls()
            {
                game.debug_sit();
            }
            game.update(dt, &input);
            if game
                .office
                .as_ref()
                .is_some_and(|office| office.seated && office.patients.in_consultation())
            {
                break;
            }
        }
        for _ in 0..90 {
            input.pressed.clear();
            game.update(dt, &input);
        }
        let office = game.office.as_ref().unwrap();
        assert!(
            !office.patients.notes.is_empty(),
            "complaint lines are recorded for the patient card"
        );
        assert!(!game.has_active_dialogue());
        input.pressed.clear();
        let clipboard = office.props[3]
            .transform
            .transform_point3(Vec3::new(0.0, 0.01, 0.0));
        input.mouse_position = Some(project(
            office
                .camera
                .view_projection(input.screen_size.x / input.screen_size.y),
            clipboard,
            input.screen_size.x,
            input.screen_size.y,
        ));
        game.update(dt, &input);
        assert_eq!(game.office.as_ref().unwrap().hover(), Hover::Clipboard);
        assert!(game.wants_pointer_cursor());
        assert!(
            !game.has_active_dialogue(),
            "hover only highlights the clipboard"
        );
        input.left_pressed = true;
        game.update(dt, &input);
        input.left_pressed = false;
        assert!(game.office.as_ref().unwrap().patients.report_is_open());
        for _ in 0..(60 * 2) {
            input.pressed.clear();
            game.update(dt, &input);
            if game.uses_paper() {
                break;
            }
        }
        assert!(game.uses_paper(), "the diagnose line uses the paper view");
        for _ in 0..(60 * 2) {
            input.pressed.clear();
            game.update(dt, &input);
            if game.office.as_ref().unwrap().camera.shot == "clipboard" {
                break;
            }
        }
        assert_eq!(game.office.as_ref().unwrap().camera.shot, "clipboard");
        for _ in 0..(60 * 2) {
            input.pressed.clear();
            game.update(dt, &input);
            if game.dialogue.phase() == DialoguePhase::Choices {
                break;
            }
        }
        assert_eq!(game.dialogue.phase(), DialoguePhase::Choices);
        let material = game
            .office
            .as_ref()
            .unwrap()
            .clipboard_paper_material()
            .unwrap();
        let texture = game
            .assets
            .pbr_material(material)
            .base_color_texture
            .unwrap();
        let texture_count = game.assets.texture_ids().len();
        let target = |game: &Game, action: PaperAction| {
            let office = game.office.as_ref().unwrap();
            project(
                office.camera.view_projection(1280.0 / 720.0),
                office
                    .paper_row_world(action)
                    .expect("printed response row"),
                1280.0,
                720.0,
            )
        };
        input.mouse_position = Some(target(&game, PaperAction::Choose(0)));
        input.left_pressed = true;
        game.update(dt, &input);
        input.left_pressed = false;
        assert!(
            game.uses_paper(),
            "a click during the camera move cannot choose"
        );
        for _ in 0..120 {
            game.update(dt, &input);
            if game.office.as_ref().unwrap().camera.clipboard_ready() {
                break;
            }
        }
        assert!(game.office.as_ref().unwrap().camera.clipboard_ready());
        input.mouse_position = Some(target(&game, PaperAction::Close));
        game.update(dt, &input);
        assert_eq!(
            game.office.as_ref().unwrap().paper_hover,
            Some(PaperAction::Close)
        );
        input.left_pressed = true;
        game.update(dt, &input);
        input.left_pressed = false;
        assert!(game.office.as_ref().unwrap().patients.in_consultation());
        assert_eq!(game.office.as_ref().unwrap().patients.earnings, 0);

        game.debug_open_report();
        for _ in 0..120 {
            game.update(dt, &input);
            if game.office.as_ref().unwrap().camera.clipboard_ready() {
                break;
            }
        }
        let paper_version = game.assets.texture_version(texture);
        input.mouse_position = Some(target(&game, PaperAction::Choose(0)));
        game.update(dt, &input);
        assert_eq!(
            game.office.as_ref().unwrap().paper_hover,
            Some(PaperAction::Choose(0))
        );
        assert!(game.wants_pointer_cursor());
        assert!(game.assets.texture_version(texture) > paper_version);
        let hovered_version = game.assets.texture_version(texture);
        game.update(dt, &input);
        assert_eq!(game.assets.texture_version(texture), hovered_version);
        input.left_pressed = true;
        game.update(dt, &input);
        input.left_pressed = false;
        assert_eq!(game.assets.texture_ids().len(), texture_count);
        assert_eq!(
            game.office.as_ref().unwrap().clipboard_paper_material(),
            Some(material)
        );
        for _ in 0..10 {
            input.pressed.clear();
            game.update(dt, &input);
        }
        assert!(
            !game.uses_paper(),
            "after the answer the dialogue panel returns"
        );
        assert!(game.has_active_dialogue());
    }

    #[test]
    fn clicking_the_injection_kit_opens_the_filling_view() {
        let mut game = Game::silent(root());
        game.start_game().unwrap();
        let width = 1280.0;
        let height = 720.0;
        let aspect = width / height;
        let mut input = Input {
            screen_size: Vec2::new(width, height),
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        for _ in 0..(60 * 60) {
            input.pressed.clear();
            if let Some(key) = dialogue_key(&game) {
                input.pressed.insert(key);
            }
            if !game.has_active_dialogue()
                && let Some(office) = &game.office
                && !office.seated
                && !office.patients.is_complete()
                && !office.flow.locks_controls()
            {
                game.debug_sit();
            }
            game.update(dt, &input);
            if game
                .office
                .as_ref()
                .is_some_and(|office| office.seated && office.patients.in_consultation())
            {
                break;
            }
        }
        let office = game.office.as_ref().unwrap();
        let kit = office.props[2].transform.transform_point3(Vec3::Y * 0.0275);
        let screen = project(office.camera.view_projection(aspect), kit, width, height);
        input.mouse_position = Some(screen);
        input.pressed.clear();
        input.left_pressed = true;
        game.update(dt, &input);
        input.left_pressed = false;
        assert!(game.injection.is_open(), "the kit click opens filling mode");
        for _ in 0..(60 * 2) {
            input.pressed.clear();
            game.update(dt, &input);
            if game.office.as_ref().unwrap().camera.shot == "filling" {
                break;
            }
        }
        assert_eq!(game.office.as_ref().unwrap().camera.shot, "filling");
        for _ in 0..60 {
            input.pressed.clear();
            game.update(dt, &input);
        }
        assert!(!game.injection.docked, "the plunger starts locked");
        // Grip the visible barrel and guide the physical needle to the port.
        let office = game.office.as_ref().unwrap();
        let grip = office.props[1].transform.transform_point3(Vec3::Y * 0.065);
        let view_projection = office.camera.view_projection(aspect);
        let mut cursor = project(view_projection, grip, width, height);
        input.mouse_position = Some(cursor);
        input.left = true;
        input.left_pressed = true;
        input.pressed.clear();
        game.update(dt, &input);
        input.left_pressed = false;
        for _ in 0..100 {
            let office = game.office.as_ref().unwrap();
            let tip = office.props[1]
                .node_world_position(&game.assets, "NeedleTip")
                .unwrap();
            let port = office.props[2]
                .node_world_position(&game.assets, "FillPort")
                .unwrap();
            let correction = project(view_projection, port + Vec3::Y * 0.006, width, height)
                - project(view_projection, tip, width, height);
            cursor += (correction * 0.10).clamp_length_max(4.0);
            input.mouse_position = Some(cursor);
            game.update(dt, &input);
            if game.injection.aligning {
                break;
            }
        }
        assert!(
            game.injection.aligning,
            "the needle has entered the alignment zone"
        );
        assert!(!game.injection.docked, "alignment precedes insertion");
        input.left = false;
        for _ in 0..45 {
            game.update(dt, &input);
        }
        assert!(
            game.injection.docked,
            "the needle docks after approaching and descending"
        );
        let office = game.office.as_ref().unwrap();
        let tip = office.props[1]
            .node_world_position(&game.assets, "NeedleTip")
            .unwrap();
        let port = office.props[2]
            .node_world_position(&game.assets, "FillPort")
            .unwrap();
        assert!((tip.x - port.x).abs() < 0.001 && (tip.z - port.z).abs() < 0.001);
        assert!(
            tip.y < port.y && port.y - tip.y < 0.035,
            "the needle enters the port"
        );
        let thumb = office.plunger_world(&game.assets).unwrap();
        let travel = office.props[1].transform.transform_vector3(
            Vec3::Y * crate::injection::PLUNGER_TRAVEL * (3.0 / crate::injection::CAPACITY),
        );
        let view_projection = office.camera.view_projection(aspect);
        input.mouse_position = Some(project(view_projection, thumb, width, height));
        input.left = true;
        input.left_pressed = true;
        game.update(dt, &input);
        input.mouse_position = Some(project(view_projection, thumb + travel, width, height));
        input.left_pressed = false;
        game.update(dt, &input);
        assert!(game.injection.ready(), "dragging the 3D plunger draws 3 ml");
        assert!((game.injection.vial_fraction() - 0.7).abs() < 0.01);
        input.left = false;
        game.update(dt, &input);

        let office = game.office.as_ref().unwrap();
        let vial = office.props[2].transform.w_axis.truncate();
        let syringe = office.props[1].transform.w_axis.truncate();
        let vial_center = vial + Vec3::Y * 0.029;
        let drag = Vec3::Z * 0.04;
        input.mouse_position = Some(project(view_projection, vial_center, width, height));
        input.left = true;
        input.left_pressed = true;
        game.update(dt, &input);
        input.mouse_position = Some(project(view_projection, vial_center + drag, width, height));
        input.left_pressed = false;
        for _ in 0..8 {
            game.update(dt, &input);
        }
        let office = game.office.as_ref().unwrap();
        let vial_delta = office.props[2].transform.w_axis.truncate() - vial;
        let syringe_delta = office.props[1].transform.w_axis.truncate() - syringe;
        assert!(
            vial_delta.distance(drag) < 0.01,
            "the vial follows the cursor"
        );
        assert!(
            syringe_delta.distance(vial_delta) < 0.001,
            "the connected syringe follows"
        );
        assert!(game.injection.docked && game.injection.ready());
        input.left = false;

        input.pressed.clear();
        input.pressed.insert(KeyCode::KeyR);
        game.update(dt, &input);
        assert_eq!(game.injection.volume(), 0.0, "R resets the injected dose");
        assert!(!game.injection.docked, "R detaches the syringe");
        assert_eq!(game.injection.vial_fraction(), 1.0);
        input.pressed.clear();
        input.pressed.insert(KeyCode::Escape);
        game.update(dt, &input);
        assert!(!game.injection.is_open(), "Escape returns to the table");
        assert!(!game.exit_requested);
        assert!(game.last_error.is_none(), "{:?}", game.last_error);

        // Back at the table, clicking the pill box plays its Open animation.
        for _ in 0..(60 * 3) {
            input.pressed.clear();
            game.update(dt, &input);
            if game.office.as_ref().unwrap().camera.shot == "table" {
                break;
            }
        }
        let pill_box = Vec3::new(-1.590_964_2, 1.22, -2.125_041_2);
        let office = game.office.as_ref().unwrap();
        let screen = project(
            office.camera.view_projection(aspect),
            pill_box,
            width,
            height,
        );
        input.mouse_position = Some(screen);
        input.pressed.clear();
        input.left_pressed = true;
        game.update(dt, &input);
        input.left_pressed = false;
        for _ in 0..100 {
            input.pressed.clear();
            game.update(dt, &input);
        }
        let office = game.office.as_ref().unwrap();
        let opened_time = office.props[0].animation_time();
        assert!(opened_time > 0.0, "the pill box drawer starts opening");
        // Pick a visible pill through the real tray geometry.
        let office = game.office.as_ref().unwrap();
        let prop = &office.props[0];
        let (node, screen) = game
            .assets
            .model(prop.model)
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.name.starts_with("Pill_"))
            .find_map(|(index, _)| {
                let position = prop.node_world_transform(index).w_axis.truncate();
                let screen = project(
                    office.camera.view_projection(aspect),
                    position,
                    width,
                    height,
                );
                (office.pick_pill(screen, input.screen_size) == Some(index))
                    .then_some((index, screen))
            })
            .unwrap_or_else(|| {
                panic!(
                    "open tray exposes no pill; drawer {:?}, first {:?}",
                    prop.node_world_position(&game.assets, "Drawer"),
                    prop.node_world_position(&game.assets, "Pill_01")
                )
            });
        let pill_position = prop.node_world_transform(node).w_axis.truncate();
        input.mouse_position = Some(screen);
        input.left = true;
        input.left_pressed = true;
        input.pressed.clear();
        game.update(dt, &input);
        input.wheel = 2.0;
        game.update(dt, &input);
        input.wheel = 0.0;
        let pill_world = |game: &Game| {
            game.office.as_ref().unwrap().props[0]
                .node_world_transform(node)
                .w_axis
                .truncate()
        };
        for _ in 0..18 {
            game.update(dt, &input);
        }
        let lifted = pill_world(&game);
        assert!(
            lifted.y > pill_position.y + 0.010,
            "the wheel raises the held pill from {pill_position} to {lifted}"
        );
        input.mouse_position = Some(screen + Vec2::new(12.0, -8.0));
        for _ in 0..12 {
            game.update(dt, &input);
        }
        let moved = pill_world(&game);
        assert!(
            Vec2::new(moved.x - lifted.x, moved.z - lifted.z).length() > 0.004,
            "the held pill follows the cursor"
        );
        input.left = false;
        for _ in 0..90 {
            game.update(dt, &input);
        }
        let settled = pill_world(&game);
        assert!(settled.is_finite());
        assert!(
            settled.y < moved.y - 0.01,
            "gravity returns the pill to a support"
        );
        // Dragging the tray's front edge upward closes it part-way (pull down opens).
        let office = game.office.as_ref().unwrap();
        let prop = &office.props[0];
        let drawer = prop.node_world_position(&game.assets, "Drawer").unwrap();
        let front = drawer
            + prop
                .transform
                .transform_vector3(Vec3::new(0.032, 0.027, 0.078));
        let camera = office.camera.view_projection(aspect);
        let screen = project(camera, front, width, height);
        let partial_close = project(
            camera,
            front - prop.transform.transform_vector3(Vec3::Z * 0.06),
            width,
            height,
        );
        input.mouse_position = Some(screen);
        input.left = true;
        input.left_pressed = true;
        input.pressed.clear();
        game.update(dt, &input);
        input.mouse_position = Some(partial_close);
        input.left_pressed = false;
        for _ in 0..30 {
            game.update(dt, &input);
        }
        input.left = false;
        game.update(dt, &input);
        let dragged_time = game.office.as_ref().unwrap().props[0].animation_time();
        assert!(
            dragged_time > 0.25 && dragged_time < opened_time - 0.02,
            "dragging the tray adjusts the opening ({opened_time} -> {dragged_time})"
        );
        // The housing (back edge) drags the whole box across the desk.
        let before = game.office.as_ref().unwrap().props[0]
            .transform
            .w_axis
            .truncate();
        let housing_world = game.office.as_ref().unwrap().props[0]
            .transform
            .transform_point3(Vec3::new(0.0, 0.054, -0.065));
        let screen = project(
            game.office.as_ref().unwrap().camera.view_projection(aspect),
            housing_world,
            width,
            height,
        );
        input.mouse_position = Some(screen);
        input.left = true;
        input.left_pressed = true;
        input.pressed.clear();
        game.update(dt, &input);
        input.mouse_position = Some(screen + Vec2::new(22.0, 10.0));
        input.left_pressed = false;
        game.update(dt, &input);
        input.left = false;
        game.update(dt, &input);
        let after = game.office.as_ref().unwrap().props[0]
            .transform
            .w_axis
            .truncate();
        assert!(
            after.distance(before) > 0.002,
            "dragging the housing moves the pill box ({before} -> {after})"
        );
        assert!(
            (after.y - before.y).abs() < 0.004,
            "the box stays on the desk"
        );
    }

    #[test]
    fn wearing_the_robe_hides_the_coat_on_the_rack() {
        let mut game = Game::silent(root());
        game.start_game().unwrap();
        let before = game.office.as_ref().unwrap().props[4].visible_part_count();
        assert!(before >= 8, "the rack with its hanging coat is rendered");
        assert!(!game.office.as_ref().unwrap().player.has_robe());
        game.debug_wear_robe().expect("robe equips");
        let office = game.office.as_ref().unwrap();
        assert!(office.player.has_robe());
        let after = office.props[4].visible_part_count();
        assert!(
            after < before,
            "the hanging coat disappears after equipping ({before} -> {after})"
        );
    }

    #[test]
    fn clipboard_sound_cues_match_pickup_and_landing() {
        assert_eq!(
            clipboard_sound_cue(None, Some(0.0)),
            Some("audio/clipboard/paper_rustle.ogg")
        );
        assert_eq!(
            clipboard_sound_cue(Some(0.5), Some(0.85)),
            Some("audio/clipboard/clipboard_land.ogg")
        );
        assert_eq!(clipboard_sound_cue(Some(0.85), Some(0.9)), None);
        assert_eq!(clipboard_sound_cue(Some(1.0), None), None);
        assert_eq!(
            clipboard_sound_cue(None, Some(0.1)),
            Some("audio/clipboard/paper_rustle.ogg")
        );
    }

    #[test]
    fn starting_from_the_menu_shows_the_loading_frame_before_the_office() {
        let mut game = Game::silent(root());
        let actions = UiActions {
            start_game: true,
            ..Default::default()
        };
        game.handle_ui_actions(&actions, &mut Vec::new());
        assert!(game.pending_start);
        assert!(game.office.is_none());
        let input = Input::default();
        game.update(1.0 / 60.0, &input);
        assert!(
            game.pending_start,
            "the first frame renders the loading overlay"
        );
        assert!(game.office.is_none());
        game.update(1.0 / 60.0, &input);
        assert!(!game.pending_start);
        assert!(
            game.loading_rx.is_some(),
            "the office loads in the background"
        );
        assert!(game.office.is_none());
        for _ in 0..2000 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            game.update(1.0 / 60.0, &input);
            if game.office.is_some() {
                break;
            }
        }
        assert!(game.loading_rx.is_none());
        assert!(game.office.is_some());
        assert!(matches!(game.screen, Screen::Office));
        assert!(game.last_error.is_none(), "{:?}", game.last_error);
    }

    #[test]
    fn a_disconnected_office_loader_returns_to_the_menu_with_an_error() {
        let mut game = Game::silent(root());
        let (sender, receiver) = std::sync::mpsc::channel();
        game.loading_rx = Some(receiver);
        drop(sender);
        game.update(1.0 / 60.0, &Input::default());
        assert!(matches!(game.screen, Screen::Menu));
        assert!(game.loading_rx.is_none());
        assert!(game.last_error().is_some());
    }

    #[test]
    fn direct_launch_skips_the_menu_and_spawns_the_doctor() {
        let mut game = Game::silent(root());
        assert!(matches!(game.screen, Screen::Menu));
        game.begin_async_load();
        assert!(game.loading_rx.is_some());
        let input = Input::default();
        for _ in 0..2000 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            game.update(1.0 / 60.0, &input);
            if game.office.is_some() {
                break;
            }
        }
        assert!(game.office.is_some(), "office loads without the menu");
        assert!(matches!(game.screen, Screen::Office));
        assert!(game.last_error.is_none(), "{:?}", game.last_error);
        let office = game.office.as_ref().unwrap();
        assert!(
            !game.assets.model_mesh_ids().is_empty(),
            "character and level meshes are loaded"
        );
        assert!(office.player.position.is_finite());
        assert!(office.level.objects.len() > 10, "office level is loaded");
    }

    #[test]
    fn only_office_scenes_can_override_the_office_level() {
        let directory = tempfile::tempdir().unwrap();
        let office = directory.path().join("preview.astrae.scene");
        std::fs::write(&office, r#"{"name":"Кабинет"}"#).unwrap();
        let corridor = directory.path().join("corridor.astrae.scene");
        std::fs::write(&corridor, r#"{"name":"Коридор"}"#).unwrap();
        let named = directory.path().join("doctor_office.scene");
        std::fs::write(&named, "{}").unwrap();
        assert!(office_scene_candidate(&office));
        assert!(!office_scene_candidate(&corridor));
        assert!(office_scene_candidate(&named));
        assert!(!office_scene_candidate(
            &directory.path().join("missing.scene")
        ));
    }

    #[test]
    fn automatic_playthrough_completes_all_patient_visits() {
        let mut game = Game::silent(root());
        game.start_game().unwrap();
        let mut input = Input {
            screen_size: Vec2::new(1280.0, 720.0),
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        let mut completed = false;
        for _ in 0..(60 * 60) {
            input.pressed.clear();
            if let Some(key) = dialogue_key(&game) {
                input.pressed.insert(key);
            }
            if !game.has_active_dialogue()
                && let Some(office) = &game.office
            {
                if !office.seated && !office.patients.is_complete() && !office.flow.locks_controls()
                {
                    game.debug_sit();
                } else if office.seated
                    && office.patients.has_consultation()
                    && !office.patients.is_complete()
                {
                    game.debug_open_report();
                }
            }
            game.update(dt, &input);
            if game
                .office
                .as_ref()
                .is_some_and(|office| office.patients.is_complete())
            {
                completed = true;
                break;
            }
        }
        let office = game.office.as_ref().unwrap();
        assert!(
            completed,
            "shift stalled at dialogue={:?} patient={:?}",
            game.dialogue.session_id(),
            office.patients.debug_phase()
        );
        assert!(office.patients.earnings >= 5_000);
        assert!(game.stress.percent() >= 30);
        assert!(!office.seated, "doctor stands after the break dialogue");
        assert!(game.last_error.is_none(), "{:?}", game.last_error);
        assert!(!game.dialogue.is_active());
    }
}
