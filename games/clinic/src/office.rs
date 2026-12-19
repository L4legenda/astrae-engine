//! Office simulation: player movement, click interactions, dialogue flow,
//! patient visits, stress and the cinematic camera rig.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use anyhow::Result;
use astrae_assets::Assets;
use astrae_assets::model::{PbrMaterialId, TextureId};
use glam::{Mat4, Quat, Vec2, Vec3};

use crate::character::{Character, Motion, ROBE_ASSET};
use crate::dialogue::runtime::{DialogueEvent, DialogueState};
use crate::injection::{CAPACITY, Injection, PLUNGER_TRAVEL};
use crate::injection_physics::{
    KitPhysics, NEEDLE_OFFSET, NEEDLE_STRETCH, PORT_Y, Part, TIP_Y, syringe_start, vial_start,
};
use crate::interaction_outline::HoverFade;
use crate::navigation::{ObstacleKind, OfficeNav, ray_box};
use crate::paper::{self, PaperAction, PaperContent, PaperFonts, PaperRow};
use crate::pill_physics::{BoxPick, PillPhysics};
use crate::prop::ModelProp;
use crate::rooms::Room;
use crate::scene::{CameraShot, Level};

// Constants mirrored from the original game (src/character.rs and patient_visits.rs).
pub const SPAWN: Vec3 = Vec3::new(1.902_831_4, 0.0, -2.470_508);
pub const SPAWN_YAW: f32 = -0.440_001_2;
pub const SEAT: Vec3 = Vec3::new(-2.555_075, -0.03, -1.622_121);
pub const SEAT_YAW: f32 = 2.815_568_2;
pub const SEAT_APPROACH: Vec2 = Vec2::new(-2.410_949, -2.048_416);
const DOOR_APPROACH: Vec2 = Vec2::new(2.0016, -2.2);
const ROBE_RACK_POSITION: Vec2 = Vec2::new(3.18, -2.42);
const ROBE_RACK_APPROACH: Vec2 = Vec2::new(2.98, -1.52);
const ROBE_REACH: f32 = 1.3;
const MAX_SPEED: f32 = 1.2;
const ACCELERATION: f32 = 4.0;
const DECELERATION: f32 = 6.0;
const VISITOR_STAND_SECONDS: f32 = 0.65;
const ENTRANCE: Vec3 = Vec3::new(2.001_607_7, 0.0, -2.385_667);
const APPROACH: Vec2 = Vec2::new(-0.853_137_1, -1.905_882);
const PATIENT_SEAT: Vec3 = Vec3::new(-0.853_137_1, 0.35, -2.485_519);
const NEXT_PATIENT_DELAY: f32 = 2.0;
const PICK_RADIUS: f32 = 0.51;
const PICK_HEIGHT: f32 = 1.7;
pub const PLAYER_SCALE: f32 = 1.5;
pub const PATIENT_SCALE: f32 = 1.7;
const CLIPBOARD_DELIVERY_SECONDS: f32 = 1.304;
const CLIPBOARD_TARGET: Vec3 = Vec3::new(-1.86, 1.1923, -2.24);
const CLIPBOARD_PROP: usize = 3;

#[derive(Default, Clone, Copy)]
pub struct Stress {
    percent: u8,
}

impl Stress {
    pub fn percent(&self) -> u8 {
        self.percent
    }

    pub fn increase(&mut self, percent: u8) {
        self.percent = self.percent.saturating_add(percent).min(100);
    }
}

/// Walk controller from the original `OfficeWalk`: accelerates toward the
/// path, decelerates on arrival and turns smoothly toward travel.
#[derive(Default)]
pub struct OfficeWalk {
    pub yaw: f32,
    pub speed: f32,
    pub path: VecDeque<Vec2>,
}

impl OfficeWalk {
    pub fn new(yaw: f32) -> Self {
        Self {
            yaw,
            speed: 0.0,
            path: VecDeque::new(),
        }
    }

    pub fn stop(&mut self) {
        self.path.clear();
        self.speed = 0.0;
    }

    /// Advance along the path. Returns the normalized stride speed while moving.
    pub fn advance(&mut self, position: &mut Vec3, yaw: &mut f32, dt: f32) -> Option<f32> {
        let dt = dt.min(1.0 / 30.0);
        let start = Vec2::new(position.x, position.z);
        let distance_left: f32 = std::iter::once(start)
            .chain(self.path.iter().copied())
            .zip(self.path.iter())
            .map(|(from, to)| from.distance(*to))
            .sum();
        let target_speed = MAX_SPEED.min((2.0 * DECELERATION * distance_left).sqrt());
        self.speed += (target_speed - self.speed).clamp(-DECELERATION * dt, ACCELERATION * dt);
        let mut remaining_step = self.speed * dt;
        let mut current = start;
        while let Some(&waypoint) = self.path.front() {
            let offset = waypoint - current;
            let distance = offset.length();
            if distance <= remaining_step.max(0.002) {
                current = waypoint;
                remaining_step = (remaining_step - distance).max(0.0);
                self.path.pop_front();
            } else {
                current += offset * (remaining_step / distance);
                break;
            }
        }
        position.x = current.x;
        position.z = current.y;

        let travel = current - start;
        if travel.length_squared() > 1e-8 {
            let target_yaw = travel.x.atan2(travel.y);
            let delta = (target_yaw - self.yaw + std::f32::consts::PI)
                .rem_euclid(2.0 * std::f32::consts::PI)
                - std::f32::consts::PI;
            self.yaw +=
                (delta * 4.0 * dt).clamp(-std::f32::consts::PI * dt, std::f32::consts::PI * dt);
            *yaw = self.yaw;
        }
        if self.path.is_empty() {
            self.speed = 0.0;
            None
        } else {
            Some(self.speed / MAX_SPEED)
        }
    }
}

#[derive(Clone, Debug)]
enum FlowPhase {
    WaitingForCharacter,
    Delay(DialogueShot, f32),
    Requested(DialogueShot),
    Showing(DialogueShot),
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DialogueShot {
    Opening,
    Seated,
}

pub struct DialogueFlow {
    opening: String,
    phase: FlowPhase,
    previously_seated: bool,
}

impl DialogueFlow {
    fn new(opening: String) -> Self {
        Self {
            opening,
            phase: FlowPhase::WaitingForCharacter,
            previously_seated: false,
        }
    }

    fn id(&self, shot: DialogueShot) -> &str {
        match shot {
            DialogueShot::Opening => &self.opening,
            DialogueShot::Seated => "seated",
        }
    }

    pub fn opening_is_showing(&self) -> bool {
        matches!(self.phase, FlowPhase::Showing(DialogueShot::Opening))
    }

    pub fn locks_controls(&self) -> bool {
        !matches!(self.phase, FlowPhase::Free)
    }

    fn observe(&mut self, events: &[DialogueEvent]) {
        for event in events {
            match (event, &self.phase) {
                (DialogueEvent::Started { id, .. }, FlowPhase::Requested(shot))
                    if id == self.id(*shot) =>
                {
                    self.phase = FlowPhase::Showing(*shot);
                }
                (
                    DialogueEvent::Finished { id, .. },
                    FlowPhase::Requested(shot) | FlowPhase::Showing(shot),
                ) if id == self.id(*shot) => {
                    self.phase = FlowPhase::Free;
                }
                (
                    DialogueEvent::Failed { id, .. },
                    FlowPhase::Requested(shot) | FlowPhase::Showing(shot),
                ) if id == self.id(*shot) => {
                    self.phase = FlowPhase::Free;
                }
                _ => {}
            }
        }
    }

    fn update(
        &mut self,
        dt: f32,
        seated: bool,
        patients_complete: bool,
        dialogue_busy: bool,
        requests: &mut Vec<String>,
    ) {
        let just_seated = seated && !self.previously_seated;
        self.previously_seated = seated;
        match &mut self.phase {
            FlowPhase::WaitingForCharacter => {
                let delay = if self.opening == "intro" { 2.0 } else { 0.35 };
                self.phase = FlowPhase::Delay(DialogueShot::Opening, delay);
            }
            FlowPhase::Free if just_seated && !patients_complete => {
                self.phase = FlowPhase::Delay(DialogueShot::Seated, 1.5);
            }
            FlowPhase::Delay(shot, timer) => {
                *timer -= dt;
                if *timer <= 0.0 && !dialogue_busy {
                    let id = if *shot == DialogueShot::Opening {
                        self.opening.clone()
                    } else {
                        "seated".to_owned()
                    };
                    requests.push(id);
                    let shot = *shot;
                    self.phase = FlowPhase::Requested(shot);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
pub enum Arrival {
    Idle,
    Sit,
    Door,
    Robe,
}

#[derive(Default)]
enum PatientPhase {
    #[default]
    WaitingForInvitation,
    Loading {
        model_path: PathBuf,
        arrival_delay: f32,
    },
    AtDoor(f32),
    Walking(OfficeWalk),
    Sitting(f32),
    DeliveringClipboard(f32),
    Complaint,
    Consultation,
    Report(Option<u32>),
    StandingUp(f32),
    Leaving(OfficeWalk),
    BreakPending,
    BreakDialogue,
}

#[derive(serde::Deserialize)]
pub struct PatientCase {
    pub id: String,
    #[serde(default)]
    pub rapid_breathing: bool,
    npc_scene: PathBuf,
    complaint: String,
    report: String,
}

impl PatientCase {
    pub fn dialogue_id(&self, kind: &str) -> String {
        format!("cases/{}_{kind}", self.id)
    }
}

#[derive(Clone, Copy)]
struct SeatPlacement {
    position: Vec3,
    yaw: f32,
    approach: Vec2,
}

impl SeatPlacement {
    fn new(
        edits: &crate::scene::RoomEdits,
        node: &str,
        position: Vec3,
        yaw: f32,
        approach: Vec2,
    ) -> Self {
        Self {
            position: edits.anchor(node, position),
            yaw: edits.seat_yaw(node, yaw),
            approach: edits.approach(node, approach),
        }
    }
}

pub struct Patients {
    seat: SeatPlacement,
    queue: Vec<PatientCase>,
    index: usize,
    pub earnings: u32,
    actor: Option<Character>,
    phase: PatientPhase,
    pub notes: Vec<String>,
    pending_diagnosis: Option<String>,
    diagnosis: Option<String>,
}

#[derive(serde::Deserialize)]
struct PatientIndex {
    #[serde(default)]
    authored: std::collections::HashMap<String, AuthoredDialogue>,
    patient_queue: Vec<PatientCase>,
}

#[derive(serde::Deserialize)]
struct AuthoredDialogue {
    asset: String,
}

impl Patients {
    pub fn load(
        root: &Path,
        library: &mut crate::dialogue::DialogueLibrary,
        edits: &crate::scene::RoomEdits,
    ) -> Result<Self> {
        let path = crate::asset_paths::resolve_asset_path(root, "dialogue/index.json")?;
        let mut index: PatientIndex = serde_json::from_slice(&std::fs::read(root.join(path))?)?;
        for (id, dialogue) in &index.authored {
            library.preload(id, &dialogue.asset)?;
        }
        let paths = crate::asset_paths::Redirects::read(root)?;
        for case in &mut index.patient_queue {
            library.preload(&case.dialogue_id("complaint"), &case.complaint)?;
            library.preload(&case.dialogue_id("report"), &case.report)?;
            case.npc_scene = root.join(paths.resolve(&case.npc_scene)?);
        }
        Ok(Self {
            seat: SeatPlacement::new(edits, "VisitorChair_Right", PATIENT_SEAT, 0.0, APPROACH),
            queue: index.patient_queue,
            index: 0,
            earnings: 0,
            actor: None,
            phase: PatientPhase::WaitingForInvitation,
            notes: Vec::new(),
            pending_diagnosis: None,
            diagnosis: None,
        })
    }

    pub fn preload_models(&self, assets: &mut Assets) -> Result<()> {
        for case in &self.queue {
            assets.load_model(&case.npc_scene)?;
        }
        Ok(())
    }

    pub fn patient_count(&self) -> usize {
        self.queue.len()
    }

    pub fn is_complete(&self) -> bool {
        self.index == self.queue.len()
            && self.actor.is_none()
            && matches!(self.phase, PatientPhase::WaitingForInvitation)
    }

    pub fn blocks_standing(&self) -> bool {
        !matches!(self.phase, PatientPhase::WaitingForInvitation)
    }

    pub fn has_consultation(&self) -> bool {
        matches!(
            self.phase,
            PatientPhase::Consultation | PatientPhase::Report(_)
        )
    }

    pub fn in_consultation(&self) -> bool {
        matches!(self.phase, PatientPhase::Consultation)
    }

    pub fn report_is_open(&self) -> bool {
        matches!(self.phase, PatientPhase::Report(_))
    }

    /// Progress of the clipboard paper fading out while the patient stands.
    pub fn clipboard_departure_progress(&self) -> f32 {
        match &self.phase {
            PatientPhase::StandingUp(timer) => {
                (1.0 - timer / VISITOR_STAND_SECONDS).clamp(0.0, 1.0)
            }
            PatientPhase::Leaving(_) => 1.0,
            _ => 0.0,
        }
    }

    /// Progress of the clipboard hand-off (0 at the patient's hand, 1 on the
    /// desk); `None` when no clipboard should be shown.
    pub fn clipboard_progress(&self) -> Option<f32> {
        match self.phase {
            PatientPhase::DeliveringClipboard(timer) => {
                Some((1.0 - timer / CLIPBOARD_DELIVERY_SECONDS).clamp(0.0, 1.0))
            }
            PatientPhase::Complaint
            | PatientPhase::Consultation
            | PatientPhase::Report(_)
            | PatientPhase::StandingUp(_) => Some(1.0),
            _ => None,
        }
    }

    pub fn push_note(&mut self, text: &str) {
        if !text.is_empty() && !self.notes.iter().any(|note| note == text) {
            self.notes.push(text.to_owned());
        }
    }

    pub fn current_index(&self) -> usize {
        self.index
    }

    fn repeat_complaint(&mut self, requests: &mut Vec<String>) {
        if !self.in_consultation() {
            return;
        }
        let Some(case) = self.queue.get(self.index) else {
            return;
        };
        requests.push(case.dialogue_id("complaint"));
        self.phase = PatientPhase::Complaint;
    }

    pub fn debug_phase(&self) -> String {
        let phase = match &self.phase {
            PatientPhase::WaitingForInvitation => "waiting".to_owned(),
            PatientPhase::Loading { .. } => "loading".to_owned(),
            PatientPhase::AtDoor(_) => "at_door".to_owned(),
            PatientPhase::Walking(_) => "walking".to_owned(),
            PatientPhase::Sitting(_) => "sitting".to_owned(),
            PatientPhase::DeliveringClipboard(_) => "clipboard".to_owned(),
            PatientPhase::Complaint => "complaint".to_owned(),
            PatientPhase::Consultation => "consultation".to_owned(),
            PatientPhase::Report(_) => "report".to_owned(),
            PatientPhase::StandingUp(_) => "standing".to_owned(),
            PatientPhase::Leaving(_) => "leaving".to_owned(),
            PatientPhase::BreakPending => "break_pending".to_owned(),
            PatientPhase::BreakDialogue => "break_dialogue".to_owned(),
        };
        format!("{phase}/{}", self.actor.is_some())
    }

    pub fn current_case(&self) -> Option<&PatientCase> {
        self.queue.get(self.index)
    }

    pub fn actor(&self) -> Option<&Character> {
        self.actor.as_ref()
    }

    pub fn actor_mut(&mut self) -> Option<&mut Character> {
        self.actor.as_mut()
    }

    fn invite(&mut self, delay: f32) {
        if !matches!(self.phase, PatientPhase::WaitingForInvitation) {
            return;
        }
        let Some(case) = self.queue.get(self.index) else {
            return;
        };
        self.notes.clear();
        self.pending_diagnosis = None;
        self.diagnosis = None;
        self.phase = PatientPhase::Loading {
            model_path: case.npc_scene.clone(),
            arrival_delay: delay,
        };
    }

    fn dismiss(&mut self) {
        self.actor = None;
        self.phase = PatientPhase::WaitingForInvitation;
    }

    fn observe(
        &mut self,
        events: &[DialogueEvent],
        requests: &mut Vec<String>,
        stress: &mut Stress,
    ) {
        for event in events {
            let id = match event {
                DialogueEvent::Finished { id }
                | DialogueEvent::Failed { id, .. }
                | DialogueEvent::LineShown { id, .. }
                | DialogueEvent::ChoiceSelected { id, .. } => id,
                _ => continue,
            };
            if id == "shift_break" && matches!(self.phase, PatientPhase::BreakDialogue) {
                if matches!(
                    event,
                    DialogueEvent::Finished { .. } | DialogueEvent::Failed { .. }
                ) {
                    self.phase = PatientPhase::WaitingForInvitation;
                }
                continue;
            }
            if matches!(event, DialogueEvent::Finished { .. }) && id == "seated" {
                let delay = 0.0;
                self.invite(delay);
                continue;
            }
            let Some(case) = self.queue.get(self.index) else {
                continue;
            };
            if let PatientPhase::Report(payment) = &mut self.phase {
                if id != &case.dialogue_id("report") {
                    continue;
                }
                match event {
                    DialogueEvent::ChoiceSelected { line_id, text, .. }
                        if line_id == "diagnose" =>
                    {
                        self.pending_diagnosis = Some(text.clone());
                    }
                    DialogueEvent::LineShown { line_id, .. }
                        if line_id == "correct" || line_id == "wrong" =>
                    {
                        self.diagnosis = self.pending_diagnosis.take();
                        *payment = Some(if line_id == "correct" { 5_000 } else { 500 });
                    }
                    DialogueEvent::Finished { .. } => {
                        self.pending_diagnosis = None;
                        if let Some(amount) = payment.take() {
                            self.earnings += amount;
                            self.phase = PatientPhase::StandingUp(VISITOR_STAND_SECONDS);
                        } else {
                            self.phase = PatientPhase::Consultation;
                        }
                    }
                    DialogueEvent::Failed { .. } => {
                        self.pending_diagnosis = None;
                        self.phase = PatientPhase::Consultation;
                    }
                    _ => {}
                }
                continue;
            }
            match &self.phase {
                PatientPhase::Complaint
                    if matches!(
                        event,
                        DialogueEvent::Finished { .. } | DialogueEvent::Failed { .. }
                    ) && id == &case.dialogue_id("complaint") =>
                {
                    self.phase = PatientPhase::Consultation;
                }
                _ => {}
            }
        }
        let _ = (requests, stress);
    }

    fn complete_visit(&mut self, stress: &mut Stress) {
        self.dismiss();
        self.index += 1;
        stress.increase(10);
        if self.index == self.queue.len() {
            self.phase = PatientPhase::BreakPending;
        } else {
            self.invite(NEXT_PATIENT_DELAY);
        }
    }

    fn update(
        &mut self,
        dt: f32,
        dialogue_busy: bool,
        assets: &mut Assets,
        requests: &mut Vec<String>,
        stress: &mut Stress,
        nav: &OfficeNav,
    ) {
        if let PatientPhase::Loading {
            model_path,
            arrival_delay,
        } = &mut self.phase
        {
            *arrival_delay -= dt;
            if *arrival_delay > 0.0 {
                return;
            }
            match Character::spawn(assets, model_path, ENTRANCE, 0.0, PATIENT_SCALE) {
                Ok(mut character) => {
                    character.set_motion(Motion::Idle, assets);
                    self.actor = Some(character);
                    self.phase = PatientPhase::AtDoor(1.0);
                }
                Err(error) => {
                    eprintln!("Couldn't load patient: {error:#}");
                    self.phase = PatientPhase::WaitingForInvitation;
                }
            }
            return;
        }

        let mut finished_departure = false;
        match &mut self.phase {
            PatientPhase::AtDoor(timer) => {
                *timer -= dt;
                if *timer <= 0.0 {
                    let mut walk = OfficeWalk::new(0.0);
                    match nav.path(xz(ENTRANCE), self.seat.approach) {
                        Some(path) => {
                            walk.path = path.into();
                            self.phase = PatientPhase::Walking(walk);
                        }
                        None => {
                            eprintln!("The patient cannot reach the waiting chair");
                            self.dismiss();
                        }
                    }
                }
            }
            PatientPhase::Walking(walk) => {
                if let Some(actor) = self.actor.as_mut() {
                    if let Some(speed) = walk.advance(&mut actor.position, &mut actor.yaw, dt) {
                        actor.set_motion(Motion::Walk(speed), assets);
                    } else {
                        actor.position = self.seat.position;
                        actor.yaw = self.seat.yaw;
                        actor.set_motion(Motion::Sit, assets);
                        self.phase = PatientPhase::Sitting(1.0);
                    }
                }
            }
            PatientPhase::Sitting(timer) => {
                *timer -= dt;
                if *timer <= 0.0 {
                    self.phase = PatientPhase::DeliveringClipboard(CLIPBOARD_DELIVERY_SECONDS);
                }
            }
            PatientPhase::DeliveringClipboard(timer) => {
                *timer -= dt;
                if *timer <= 0.0 && !dialogue_busy {
                    if let Some(case) = self.queue.get(self.index) {
                        requests.push(case.dialogue_id("complaint"));
                    }
                    self.phase = PatientPhase::Complaint;
                }
            }
            PatientPhase::StandingUp(timer) => {
                *timer = (*timer - dt).max(0.0);
                let approach = self.seat.approach;
                if let Some(actor) = self.actor.as_mut() {
                    actor.set_motion(Motion::Stand, assets);
                    let t = 1.0 - *timer / VISITOR_STAND_SECONDS;
                    let standing = Vec3::new(approach.x, 0.0, approach.y);
                    actor.position = self.seat.position.lerp(standing, t * t * (3.0 - 2.0 * t));
                }
                if self.actor.is_none() {
                    finished_departure = true;
                } else if *timer <= 0.0 {
                    let mut walk = OfficeWalk::new(self.seat.yaw);
                    match nav.path(approach, xz(ENTRANCE)) {
                        Some(path) => {
                            walk.path = path.into();
                            self.phase = PatientPhase::Leaving(walk);
                        }
                        None => {
                            eprintln!("The patient cannot reach the office exit");
                            finished_departure = true;
                        }
                    }
                }
            }
            PatientPhase::Leaving(walk) => {
                if let Some(actor) = self.actor.as_mut() {
                    if let Some(speed) = walk.advance(&mut actor.position, &mut actor.yaw, dt) {
                        actor.set_motion(Motion::Walk(speed), assets);
                    } else {
                        finished_departure = true;
                    }
                } else {
                    finished_departure = true;
                }
            }
            PatientPhase::BreakPending if !dialogue_busy => {
                requests.push("shift_break".to_owned());
                self.phase = PatientPhase::BreakDialogue;
            }
            _ => {}
        }
        if finished_departure {
            self.complete_visit(stress);
        }
    }

    fn advance_animation(&mut self, dt: f32, assets: &Assets) {
        if let Some(actor) = self.actor.as_mut() {
            actor.advance(dt, assets);
        }
    }

    fn seat_hit(&self, ray_origin: Vec3, ray_direction: Vec3, max_distance: f32) -> bool {
        matches!(
            self.phase,
            PatientPhase::Consultation | PatientPhase::Report(_)
        ) && hit_capsule(self.seat.position, ray_origin, ray_direction, max_distance)
    }

    fn open_report(&mut self, requests: &mut Vec<String>) {
        if !matches!(self.phase, PatientPhase::Consultation) {
            return;
        }
        let Some(case) = self.queue.get(self.index) else {
            return;
        };
        requests.push(case.dialogue_id("report"));
        self.phase = PatientPhase::Report(None);
    }
}

fn clipboard_opacity(progress: f32, departure: f32) -> f32 {
    let t = (progress * CLIPBOARD_DELIVERY_SECONDS / 0.30).clamp(0.0, 1.0);
    let d = departure.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t) * (1.0 - d * d * (3.0 - 2.0 * d))
}

type Pose = (Vec3, Quat);

const LANDING_START: f32 = 0.70;
const LANDING_CONTACT: f32 = 0.40;
const LANDING_DROP: f32 = 0.055;
const LANDING_TILT: f32 = 0.065;

fn landing_smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn clipboard_paper_strength(progress: f32) -> f32 {
    let p = progress.clamp(0.0, 1.0);
    let smooth = |start, end| landing_smooth((p - start) / (end - start));
    let impact = LANDING_START + (1.0 - LANDING_START) * LANDING_CONTACT;
    let flight = smooth(0.0, 0.14) * (1.0 - smooth(0.62, impact + 0.04));
    let settle = ((p - impact) / (1.0 - impact)).clamp(0.0, 1.0);
    let contact =
        0.65 * smooth(impact - 0.04, impact) * (-4.0 * settle).exp() * (1.0 - smooth(impact, 1.0));
    (flight + contact).clamp(0.0, 1.0)
}

fn clipboard_landing(target: Pose, t: f32) -> Pose {
    use std::f32::consts::{FRAC_PI_2, PI};
    let up = target.1 * Vec3::Y;
    if t <= 0.0 {
        return (target.0 + up * LANDING_DROP, target.1);
    }
    if t >= 1.0 {
        return target;
    }
    let (roll, clearance) = if t < LANDING_CONTACT {
        let p = t / LANDING_CONTACT;
        (
            LANDING_TILT * landing_smooth(p),
            (LANDING_DROP * (p * FRAC_PI_2).cos()).max(0.0),
        )
    } else {
        let u = (t - LANDING_CONTACT) / (1.0 - LANDING_CONTACT);
        let rock = (-2.5 * u).exp() * (2.5 * PI * u).cos() * (1.0 - landing_smooth(u));
        let v = (u / 0.30).min(1.0);
        let hop = 0.0012 * (PI * v).sin().max(0.0);
        (LANDING_TILT * rock, hop)
    };
    let tilt = Quat::from_rotation_z(roll);
    let mut lowest = 0.0f32;
    for x in [-0.119, 0.119] {
        for z in [-0.183, 0.164] {
            lowest = lowest.min((tilt * Vec3::new(x, 0.0, z)).y);
        }
    }
    (target.0 + up * (-lowest + clearance), target.1 * tilt)
}

fn clipboard_placement(from: Pose, target: Pose, progress: f32) -> Pose {
    use std::f32::consts::{PI, TAU};
    let p = progress.clamp(0.0, 1.0);
    if p == 0.0 {
        return from;
    }
    if p == 1.0 {
        return target;
    }
    let up = target.1 * Vec3::Y;
    if p < LANDING_START {
        let u = p / LANDING_START;
        let t = u * u * (3.0 - 2.0 * u);
        let end = target.0 + up * LANDING_DROP;
        let delta = end - from.0;
        let side = up.cross(delta).normalize_or_zero();
        let a = from.0 + delta * 0.15 + up * 0.32 + side * 0.055;
        let b = end - delta * 0.20 + up * 0.32 - side * 0.04;
        let spin = u * u * u * (u * (u * 6.0 - 15.0) + 10.0);
        let rotation = from.1.slerp(target.1, t)
            * Quat::from_rotation_y(-TAU * spin)
            * Quat::from_rotation_x(0.06 * (PI * u).sin())
            * Quat::from_rotation_z(0.08 * (TAU * u).sin() * (PI * u).sin());
        let translation = from.0 * (1.0 - t).powi(3)
            + a * (3.0 * (1.0 - t).powi(2) * t)
            + b * (3.0 * (1.0 - t) * t * t)
            + end * t.powi(3);
        (translation, rotation)
    } else {
        clipboard_landing(target, (p - LANDING_START) / (1.0 - LANDING_START))
    }
}

fn xz(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

#[derive(Clone, Copy)]
pub struct PatientContact {
    pub point: Vec3,
    pub normal: Vec3,
    /// Contact is on the torso, where the stethoscope may listen.
    pub chest: bool,
    /// Skeleton node of the dominant skin joint at the hit point.
    pub bone: Option<usize>,
}

pub fn hit_capsule(seat: Vec3, origin: Vec3, direction: Vec3, max_distance: f32) -> bool {
    let offset = origin - seat - Vec3::Y * (PICK_HEIGHT * 0.5);
    let half_segment = PICK_HEIGHT * 0.5 - PICK_RADIUS;
    let radius_squared = PICK_RADIUS * PICK_RADIUS;
    if offset.y.abs() <= half_segment && xz(offset).length_squared() <= radius_squared {
        return true;
    }
    for y in [-half_segment, half_segment] {
        let relative = offset - Vec3::Y * y;
        let closest = -relative.dot(direction);
        if (relative + direction * closest.clamp(0.0, max_distance)).length_squared()
            <= radius_squared
        {
            return true;
        }
    }
    let flat = xz(direction);
    let a = flat.length_squared();
    if a <= f32::EPSILON {
        return false;
    }
    let b = xz(offset).dot(flat);
    let c = xz(offset).length_squared() - radius_squared;
    let discriminant = b * b - a * c;
    if discriminant < 0.0 {
        return false;
    }
    let root = discriminant.sqrt();
    if -b + root < 0.0 {
        return false;
    }
    let entry = ((-b - root) / a).max(0.0);
    entry <= max_distance && (offset.y + direction.y * entry).abs() <= half_segment
}

pub struct OfficeCamera {
    pub shot: String,
    pub current: CameraShot,
    from: CameraShot,
    target: CameraShot,
    elapsed: f32,
    duration: f32,
}

impl OfficeCamera {
    fn new(level: &Level) -> Option<Self> {
        let shot = level
            .cameras
            .get("gameplay")
            .or_else(|| level.cameras.values().next())?
            .clone();
        Some(Self {
            shot: "gameplay".to_owned(),
            current: shot.clone(),
            from: shot.clone(),
            target: shot,
            elapsed: 0.0,
            duration: 0.7,
        })
    }

    fn update(&mut self, level: &Level, desired: &str, player_position: Vec3, dt: f32) {
        let mut target = level
            .cameras
            .get(desired)
            .or_else(|| level.cameras.get("gameplay"))
            .or_else(|| level.cameras.values().next())
            .cloned()
            .unwrap_or_else(|| self.current.clone());
        if desired == "opening" {
            target.position += player_position - SPAWN;
        }
        let duration = match desired {
            "table" => 1.2,
            "clipboard" => 0.9,
            _ => 0.7,
        };
        if self.shot != desired {
            self.shot = desired.to_owned();
            self.from = self.current.clone();
            self.elapsed = 0.0;
            self.duration = duration;
        }
        self.target = target;
        if self.elapsed < self.duration {
            self.elapsed = (self.elapsed + dt).min(self.duration);
        }
        let t = if self.duration > 0.0 {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let blend = t * t * (3.0 - 2.0 * t);
        self.current.position = self.from.position.lerp(self.target.position, blend);
        self.current.rotation = self
            .from
            .rotation
            .normalize()
            .slerp(self.target.rotation.normalize(), blend);
        self.current.lens_degrees =
            self.from.lens_degrees + (self.target.lens_degrees - self.from.lens_degrees) * blend;
        self.current.orthographic = self.target.orthographic;
        self.current.ortho_height =
            self.from.ortho_height + (self.target.ortho_height - self.from.ortho_height) * blend;
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.current.view_projection(aspect, 0.05, 4000.0)
    }

    pub(crate) fn project_to_screen(&self, world: Vec3, screen: Vec2) -> Option<Vec2> {
        let clip = self.view_projection(screen.x / screen.y) * world.extend(1.0);
        if clip.w <= 0.0 || !clip.is_finite() {
            return None;
        }
        let ndc = clip.truncate().truncate() / clip.w;
        Some((Vec2::splat(0.5) + ndc * Vec2::new(0.5, -0.5)) * screen)
    }

    pub fn clipboard_ready(&self) -> bool {
        self.shot == "clipboard" && self.elapsed >= self.duration
    }

    pub(crate) fn gameplay_ready(&self) -> bool {
        self.shot == "gameplay" && self.elapsed >= self.duration
    }

    pub(crate) fn table_ready(&self) -> bool {
        self.shot == "table" && self.elapsed >= self.duration
    }

    pub fn ray(&self, mouse: Vec2, screen: Vec2, aspect: f32) -> Option<(Vec3, Vec3)> {
        if screen.x <= 0.0 || screen.y <= 0.0 {
            return None;
        }
        let forward = self.current.forward();
        let up = self.current.up();
        let right = forward.cross(up).normalize();
        let x = (mouse.x / screen.x) * 2.0 - 1.0;
        let y = 1.0 - (mouse.y / screen.y) * 2.0;
        if self.current.orthographic {
            let half_height = self.current.ortho_height.max(0.001);
            let origin =
                self.current.position + right * (x * aspect * half_height) + up * (y * half_height);
            return Some((origin, forward));
        }
        let tan = (self.current.lens_degrees.to_radians() * 0.5).tan();
        let direction = (forward + right * (x * aspect * tan) + up * (y * tan)).normalize();
        Some((self.current.position, direction))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BookSide {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hover {
    #[default]
    None,
    Chair,
    Desk,
    Door,
    LockedDoor,
    RobeRack,
    Book,
    Kit,
    PillBox,
    Clipboard,
}

#[derive(Clone, Copy)]
struct PillDrag {
    start_mouse: Vec2,
    screen_travel: Vec2,
    start_open: f32,
    moved: bool,
}

struct PillItemDrag {
    node: usize,
    start_position: Vec3,
    start_hit: Vec3,
    lift: f32,
    target: Vec3,
}

struct HousingDrag {
    start_mouse: Vec2,
    start_pose: Mat4,
    target: Vec3,
    start_hit: Vec3,
    plane_normal: Vec3,
    lift: f32,
    moved: bool,
}

struct KitDrag {
    part: Part,
    initial_cursor: Vec3,
    anchor: Vec3,
    plane: Vec3,
}

struct PlungerDrag {
    start_mouse: Vec2,
    screen_travel: Vec2,
    start_chamber: f32,
}

#[derive(PartialEq, Eq)]
struct PaperStamp {
    visit: usize,
    notes: usize,
    diagnosis: Option<String>,
    editing_revision: Option<u64>,
}

struct ClipboardPaper {
    fonts: PaperFonts,
    original: PbrMaterialId,
    node: usize,
    min: Vec3,
    max: Vec3,
    rendered: Option<PrintedPaper>,
    stamp: Option<PaperStamp>,
    rows: Vec<PaperRow>,
}

struct PrintedPaper {
    texture: TextureId,
    #[cfg(test)]
    material: PbrMaterialId,
}

pub struct Office {
    seat: SeatPlacement,
    door_approach: Vec2,
    pub level: Level,
    pub door_highlight: crate::interaction_outline::DoorHighlight,
    pub workstation_outlines: [Option<crate::scene::SceneObject>; 2],
    pub workstation_fade: HoverFade,
    pub book_fade: HoverFade,
    pub player: Character,
    pub seated: bool,
    walk: OfficeWalk,
    arrival: Arrival,
    pub flow: DialogueFlow,
    pub patients: Patients,
    pub camera: OfficeCamera,
    pub requests: Vec<String>,
    pub nav: OfficeNav,
    pub pending_travel: Option<Room>,
    /// Set when the player clicks the office door: the corridor can be
    /// preloaded while the doctor walks toward the door.
    pub upcoming_travel: Option<Room>,
    pub handbook_open: bool,
    /// Morph fractions supplied by the reading state machine.
    pub book_fractions: crate::handbook::BookFractions,
    book_click: Option<BookSide>,
    pub report_paper: bool,
    pub filling: bool,
    injection_visual: Option<[f32; 3]>,
    /// True once the syringe has been docked to the vial in filling view.
    kit: KitPhysics,
    kit_drag: Option<KitDrag>,
    plunger_drag: Option<PlungerDrag>,
    pub props: Vec<ModelProp>,
    prop_fades: Vec<HoverFade>,
    pub book_prop: Option<ModelProp>,
    book_clicked: bool,
    kit_clicked: bool,
    pill_box_open: f32,
    pill_box_drag: Option<PillDrag>,
    pill_drag: Option<PillItemDrag>,
    pill_physics: Option<PillPhysics>,
    housing_drag: Option<HousingDrag>,
    clipboard_from: Option<(Vec3, Quat)>,
    clipboard_paper: Option<ClipboardPaper>,
    pub paper_hover: Option<PaperAction>,
    hovered: Hover,
}

impl Office {
    pub fn new(
        level: Level,
        player: Character,
        patients: Patients,
        opening: String,
    ) -> Option<Self> {
        let camera = OfficeCamera::new(&level)?;
        Some(Self {
            seat: SeatPlacement::new(&level.edits, "DoctorChair", SEAT, SEAT_YAW, SEAT_APPROACH),
            door_approach: level.edits.approach("EntranceDoor", DOOR_APPROACH),
            nav: OfficeNav::from_edits(&level.edits),
            level,
            workstation_outlines: [None; 2],
            workstation_fade: HoverFade::default(),
            book_fade: HoverFade::default(),
            door_highlight: Default::default(),
            player,
            seated: false,
            walk: OfficeWalk::new(SPAWN_YAW),
            arrival: Arrival::Idle,
            flow: DialogueFlow::new(opening),
            patients,
            camera,
            requests: Vec::new(),
            pending_travel: None,
            upcoming_travel: None,
            handbook_open: false,
            book_fractions: crate::handbook::BookFractions::default(),
            book_click: None,
            report_paper: false,
            filling: false,
            injection_visual: None,
            kit: KitPhysics::new(),
            kit_drag: None,
            plunger_drag: None,
            pill_physics: None,
            props: Vec::new(),
            prop_fades: Vec::new(),
            book_prop: None,
            book_clicked: false,
            kit_clicked: false,
            pill_box_open: 0.0,
            pill_box_drag: None,
            pill_drag: None,
            housing_drag: None,
            clipboard_from: None,
            clipboard_paper: None,
            paper_hover: None,
            hovered: Hover::None,
        })
    }

    /// Place the desk props that the original game spawns at startup.
    pub fn add_props(&mut self, assets: &mut Assets, root: &Path) -> Result<()> {
        let paths = crate::asset_paths::Redirects::read(root)?;
        self.door_highlight = crate::interaction_outline::DoorHighlight::prepare(
            assets,
            &self.level,
            crate::rooms::Room::Office,
        );
        self.workstation_outlines = ["DoctorDesk", "DoctorChair"]
            .map(|name| crate::interaction_outline::for_group(assets, &self.level, name));
        let pill_box = Mat4::from_translation(Vec3::new(-1.590_964_2, 1.191_112_9, -2.125_041_2));
        let clipboard = Mat4::from_translation(CLIPBOARD_TARGET);
        let pill_box = ModelProp::spawn(
            assets,
            &root.join(paths.resolve("models/pill_box/pill_box.glb")?),
            pill_box,
            None,
        )?;
        self.pill_physics = Some(PillPhysics::new(&pill_box, assets)?);
        self.props.push(pill_box);
        let mut syringe = ModelProp::spawn(
            assets,
            &root.join(paths.resolve("models/injection_kit/syringe.glb")?),
            syringe_start(),
            None,
        )?;
        syringe.set_node_scale_multiplier(assets, "Needle", Vec3::new(1.0, NEEDLE_STRETCH, 1.0));
        syringe.set_node_offset(assets, "Needle", Vec3::Y * NEEDLE_OFFSET);
        syringe.set_node_offset(assets, "NeedleTip", Vec3::Y * (TIP_Y - 0.0002));
        self.props.push(syringe);
        self.props.push(ModelProp::spawn(
            assets,
            &root.join(paths.resolve("models/injection_kit/vial.glb")?),
            vial_start(),
            None,
        )?);
        self.props.push(ModelProp::spawn(
            assets,
            &root.join(paths.resolve("models/patient_clipboard/patient_clipboard.glb")?),
            clipboard,
            None,
        )?);
        let prop = &mut self.props[CLIPBOARD_PROP];
        prop.visible = false;
        if let Some(fonts) = PaperFonts::load(root)
            && let Some(original) = prop.original_material_containing(assets, "printed paper")
            && let Some((node, min, max)) = prop.material_mesh_bounds(assets, original)
        {
            prop.prepare_rest_meshes(assets, node, |mesh, name| {
                crate::paper::settled_mesh(mesh, name.contains("printed paper"))
            });
            self.clipboard_paper = Some(ClipboardPaper {
                fonts,
                original,
                node,
                min,
                max,
                rendered: None,
                stamp: None,
                rows: Vec::new(),
            });
        }
        let mut rack = ModelProp::spawn(
            assets,
            &root.join(paths.resolve("models/furniture/robe_rack/robe_rack.glb")?),
            Mat4::from_translation(Vec3::new(3.18, 0.0, -2.42)),
            None,
        )?;
        rack.prepare_outlines(assets);
        self.props.push(rack);
        self.prop_fades
            .resize(self.props.len(), HoverFade::default());
        // Keep the solid FBX closed book on the desk while not reading. Thin
        // layered sheets would shimmer at a distance and consume a morph update.
        if let Some(&transform) = self.level.named.get("Book") {
            let mut book = ModelProp::spawn(
                assets,
                &root.join(paths.resolve("scenes/desk_handbook.glb")?),
                transform,
                None,
            )?;
            book.pair_surfaces(assets, "Book page ", 0.82, 0.22);
            book.visible = !self.level.groups.contains_key("Book");
            self.book_prop = Some(book);
        }
        Ok(())
    }

    pub fn sync_handbook(&mut self, handbook: &crate::handbook::Handbook, assets: &mut Assets) {
        let Some(book) = &mut self.book_prop else {
            return;
        };
        let visible = handbook.is_visible();
        let fractions = handbook.fractions();
        if self.handbook_open == visible && self.book_fractions == fractions {
            return;
        }
        if visible != self.handbook_open
            && let Some(parts) = self.level.groups.get("Book")
        {
            book.visible = visible;
            for &index in parts {
                if visible {
                    self.level.hidden_objects.insert(index);
                } else {
                    self.level.hidden_objects.remove(&index);
                }
            }
        }
        self.handbook_open = visible;
        self.book_fractions = fractions;
        if book.visible {
            book.set_clip_fractions(
                assets,
                &[
                    ("Open", fractions.open),
                    ("Page01", fractions.page01),
                    ("Page02", fractions.page02),
                ],
            );
        }
    }

    /// Hide the coat hanging on the rack once the hero is wearing it.
    pub fn hide_hanging_robe(&mut self, assets: &Assets) {
        if let Some(rack) = self.props.get_mut(4) {
            rack.set_nodes_hidden_by_prefix(assets, "Coat | ", true);
        }
    }

    pub fn sit(&mut self, assets: &Assets) {
        self.walk.stop();
        self.player.position = self.seat.position;
        self.player.yaw = self.seat.yaw;
        self.walk.yaw = self.seat.yaw;
        self.seated = true;
        self.player.set_motion(Motion::Sit, assets);
    }

    /// Debug/automation helper: request the report dialogue for the current patient.
    pub fn debug_open_report(&mut self) {
        self.patients.open_report(&mut self.requests);
    }

    /// Repeat the current patient's complaint (Dialogue examination mode).
    pub fn repeat_complaint(&mut self) {
        self.patients.repeat_complaint(&mut self.requests);
    }

    /// Contact point where the pointer ray meets the seated patient's skinned
    /// mesh. The coarser invitation capsule is never used for tool contact.
    pub fn patient_contact(
        &self,
        input: &crate::game::Input,
        assets: &Assets,
    ) -> Option<PatientContact> {
        if !self.seated || !self.patients.has_consultation() {
            return None;
        }
        let mouse = input.mouse_position?;
        let aspect = if input.screen_size.y > 0.0 {
            input.screen_size.x / input.screen_size.y
        } else {
            1.0
        };
        let (origin, direction) = self.camera.ray(mouse, input.screen_size, aspect)?;
        let actor = self.patients.actor()?;
        let hit = actor.raycast(assets, origin, direction, 100.0)?;
        let chest = actor.on_chest(hit.point);
        Some(PatientContact {
            point: hit.point,
            normal: hit.normal,
            chest,
            bone: hit.joint_node,
        })
    }

    /// Move the persistent player to a new room and reset office movement.
    pub fn place_player(&mut self, position: Vec3, yaw: f32, assets: &Assets) {
        self.walk.stop();
        self.arrival = Arrival::Idle;
        self.seated = false;
        self.player.position = position;
        self.player.yaw = yaw;
        self.walk.yaw = yaw;
        self.player.set_motion(Motion::Idle, assets);
    }

    pub fn take_requests(&mut self) -> Vec<String> {
        std::mem::take(&mut self.requests)
    }

    pub fn hover(&self) -> Hover {
        self.hovered
    }

    /// Dynamically generated material currently printed on the clipboard.
    #[cfg(test)]
    pub fn clipboard_paper_material(&self) -> Option<PbrMaterialId> {
        self.clipboard_paper
            .as_ref()?
            .rendered
            .as_ref()
            .map(|paper| paper.material)
    }

    pub fn paper_action_at(&self, input: &crate::game::Input) -> Option<PaperAction> {
        if !self.report_paper || !self.camera.clipboard_ready() {
            return None;
        }
        let paper = self.clipboard_paper.as_ref()?;
        let clipboard = self.props.get(CLIPBOARD_PROP).filter(|prop| prop.visible)?;
        let mouse = input.mouse_position?;
        let (origin, direction) = self.camera.ray(
            mouse,
            input.screen_size,
            input.screen_size.x / input.screen_size.y,
        )?;
        let point = paper::paper_point(
            origin,
            direction,
            clipboard.node_world_transform(paper.node),
            paper.min,
            paper.max,
        )?;
        paper
            .rows
            .iter()
            .find(|row| row.contains(point))
            .map(|row| row.action)
    }

    pub fn has_clipboard_paper(&self) -> bool {
        self.clipboard_paper.is_some()
    }

    pub fn refresh_clipboard_paper(
        &mut self,
        assets: &mut Assets,
        state: &DialogueState,
        input: &crate::game::Input,
    ) {
        let previous_hover = self.paper_hover;
        self.paper_hover = self.paper_action_at(input);
        let Some(paper) = &mut self.clipboard_paper else {
            return;
        };
        if self.patients.clipboard_progress().is_none() {
            paper.rows.clear();
            paper.stamp = None;
            return;
        }
        if self.patients.current_case().is_none() {
            return;
        }
        let stamp = PaperStamp {
            visit: self.patients.current_index(),
            notes: self.patients.notes.len(),
            diagnosis: self.patients.diagnosis.clone(),
            editing_revision: self.report_paper.then(|| state.revision()),
        };
        if paper.stamp.as_ref() == Some(&stamp) {
            if let Some(printed) = &paper.rendered {
                paper::update_hover(
                    assets,
                    printed.texture,
                    &paper.fonts,
                    &paper.rows,
                    previous_hover,
                    self.paper_hover,
                );
            }
            return;
        }
        let choices = self.report_paper.then(|| {
            state
                .choices()
                .into_iter()
                .enumerate()
                .filter(|(_, choice)| !choice.next_id.is_empty())
                .map(|(index, choice)| (index, choice.text.as_str()))
                .collect::<Vec<_>>()
        });
        let (rgba, rows) = paper::render_paper(
            &paper.fonts,
            PaperContent {
                notes: &self.patients.notes,
                diagnosis: stamp.diagnosis.as_deref(),
                choices: choices.as_deref(),
                hovered: self.paper_hover,
            },
        );
        if let Some(printed) = &paper.rendered {
            if !assets.update_texture_pixels(printed.texture, rgba) {
                return;
            }
        } else {
            let texture = assets.add_texture(astrae_assets::model::Texture {
                label: "clipboard patient paper".to_owned(),
                width: paper::WIDTH,
                height: paper::HEIGHT,
                rgba,
                srgb: true,
            });
            let mut material = assets.pbr_material(paper.original).clone();
            material.name = "Clipboard | patient paper (dynamic)".to_owned();
            material.base_color = [1.0; 4];
            material.base_color_texture = Some(texture);
            material.print_filter = true;
            material.alpha_mode = astrae_assets::model::AlphaMode::Opaque;
            material.unlit = true;
            let material = assets.add_pbr_material(material);
            self.props[CLIPBOARD_PROP].override_material_by_name(assets, "printed paper", material);
            paper.rendered = Some(PrintedPaper {
                texture,
                #[cfg(test)]
                material,
            });
        }
        paper.stamp = Some(stamp);
        paper.rows = rows;
    }

    pub fn paper_row_world(&self, action: PaperAction) -> Option<Vec3> {
        let paper = self.clipboard_paper.as_ref()?;
        let row = paper.rows.iter().find(|row| row.action == action)?;
        let uv = (row.min + row.max) * 0.5 / Vec2::new(paper::WIDTH as f32, paper::HEIGHT as f32);
        let local = Vec3::new(
            paper.min.x + (paper.max.x - paper.min.x) * uv.x,
            paper.max.y,
            paper.min.z + (paper.max.z - paper.min.z) * uv.y,
        );
        Some(
            self.props[CLIPBOARD_PROP]
                .node_world_transform(paper.node)
                .transform_point3(local),
        )
    }

    fn hover_target(&self, input: &crate::game::Input, assets: &Assets) -> Hover {
        let Some(mouse) = input.mouse_position else {
            return Hover::None;
        };
        let aspect = if input.screen_size.y > 0.0 {
            input.screen_size.x / input.screen_size.y
        } else {
            1.0
        };
        let Some((origin, direction)) = self.camera.ray(mouse, input.screen_size, aspect) else {
            return Hover::None;
        };
        let floor = if direction.y < -1e-5 {
            let distance = -origin.y / direction.y;
            (distance > 0.0).then_some(distance)
        } else {
            None
        };
        let limit = floor.unwrap_or(100.0);
        if self.seated {
            if self.patients.in_consultation() {
                if self.camera.table_ready()
                    && let Some(distance) = self.clipboard_hit(origin, direction, limit)
                    && self.nav.hit_obstacle(origin, direction, distance).is_none()
                {
                    return Hover::Clipboard;
                }
                if self.book_hit(origin, direction).is_some() {
                    return Hover::Book;
                }
                if self.kit_hit(origin, direction).is_some() {
                    return Hover::Kit;
                }
                if self
                    .pill_physics
                    .as_ref()
                    .is_some_and(|physics| physics.pick(origin, direction).is_some())
                {
                    return Hover::PillBox;
                }
            }
            if !self.patients.blocks_standing()
                && let Some((_, ObstacleKind::Chair, _)) =
                    self.nav.hit_obstacle(origin, direction, limit)
            {
                return Hover::Chair;
            }
            return Hover::None;
        }
        let Some((_, kind, _)) = self.nav.hit_obstacle(origin, direction, limit) else {
            return Hover::None;
        };
        match kind {
            ObstacleKind::Chair => Hover::Chair,
            ObstacleKind::Desk => Hover::Desk,
            ObstacleKind::Door => {
                let ray = crate::picking::Ray { origin, direction };
                let visible = ray.level(assets, &self.level).is_some_and(|(object, _)| {
                    self.level
                        .groups
                        .get("EntranceDoor")
                        .is_some_and(|parts| parts.contains(&object))
                });
                if !visible {
                    Hover::None
                } else if self.patients.is_complete() {
                    Hover::Door
                } else {
                    Hover::LockedDoor
                }
            }
            ObstacleKind::RobeRack if !self.player.has_robe() => Hover::RobeRack,
            _ => Hover::None,
        }
    }

    fn update_hover(
        &mut self,
        dt: f32,
        input: &crate::game::Input,
        dialogue_busy: bool,
        assets: &Assets,
    ) {
        self.hovered = if self.controls_locked(dialogue_busy) {
            Hover::None
        } else {
            self.hover_target(input, assets)
        };
        self.workstation_fade
            .update(matches!(self.hovered, Hover::Chair | Hover::Desk), dt);
        self.book_fade.update(self.hovered == Hover::Book, dt);
        self.door_highlight.update(self.hovered == Hover::Door, dt);
        for (index, prop) in self.props.iter_mut().enumerate() {
            let lit = matches!(
                (self.hovered, index),
                (Hover::PillBox, 0)
                    | (Hover::Kit, 1 | 2)
                    | (Hover::Clipboard, CLIPBOARD_PROP)
                    | (Hover::RobeRack, 4)
            );
            let fade = &mut self.prop_fades[index];
            fade.update(lit, dt);
            prop.glow = fade.rim();
            prop.outline_color = fade.outline();
        }
    }

    /// Current click-to-walk destination, while the doctor is still walking.
    pub fn destination(&self) -> Option<Vec2> {
        if self.seated {
            return None;
        }
        self.walk.path.back().copied()
    }

    pub fn take_book_click(&mut self) -> bool {
        std::mem::take(&mut self.book_clicked)
    }

    pub fn take_kit_click(&mut self) -> bool {
        std::mem::take(&mut self.kit_clicked)
    }

    fn sync_injection_visual(&mut self, assets: &Assets, injection: &Injection) {
        let volume = injection.volume() / CAPACITY;
        let chamber = injection.chamber() / CAPACITY;
        let vial = injection.vial_fraction();
        let visual = [volume, chamber, vial];
        if self.injection_visual == Some(visual) {
            return;
        }
        self.injection_visual = Some(visual);
        if let Some(syringe) = self.props.get_mut(1) {
            syringe.sample_fraction(assets, "Fill", volume);
            syringe.set_node_offset(
                assets,
                "Plunger",
                Vec3::Y * (chamber - volume) * PLUNGER_TRAVEL,
            );
            syringe.set_nodes_hidden_by_prefix(assets, "SyringeLiquid", volume <= 0.001);
        }
        if let Some(prop) = self.props.get_mut(2) {
            prop.sample_fraction(assets, "Fill", vial);
        }
    }

    fn clipboard_hit(&self, origin: Vec3, direction: Vec3, limit: f32) -> Option<f32> {
        let clipboard = self.props.get(CLIPBOARD_PROP).filter(|prop| prop.visible)?;
        let (_, rotation, _) = clipboard.transform.to_scale_rotation_translation();
        // Cover the board and the raised clip in the model's local space.
        let center = clipboard
            .transform
            .transform_point3(Vec3::new(0.0, 0.02, -0.01));
        ray_box(
            origin,
            direction,
            center,
            Vec3::new(0.12, 0.025, 0.176),
            rotation,
            limit,
        )
    }

    fn kit_hit(&self, origin: Vec3, direction: Vec3) -> Option<f32> {
        self.kit
            .pick(origin, direction)
            .map(|(_, hit)| hit.distance(origin))
    }

    #[cfg(test)]
    pub fn pick_pill(&self, mouse: Vec2, screen: Vec2) -> Option<usize> {
        let (origin, direction) = self.camera.ray(mouse, screen, screen.x / screen.y)?;
        match self.pill_physics.as_ref()?.pick(origin, direction)? {
            BoxPick::Pill { node, .. } => Some(node),
            _ => None,
        }
    }

    fn book_hit(&self, origin: Vec3, direction: Vec3) -> Option<f32> {
        let transform = self.level.named.get("Book").copied()?;
        let inverse = transform.inverse();
        ray_box(
            inverse.transform_point3(origin),
            inverse.transform_vector3(direction),
            Vec3::new(0.108, 0.012, 0.0),
            Vec3::new(0.120, 0.015, 0.156),
            Quat::IDENTITY,
            100.0,
        )
    }

    pub fn controls_locked(&self, dialogue_busy: bool) -> bool {
        dialogue_busy || self.flow.locks_controls()
    }

    pub fn handle_events(&mut self, events: &[DialogueEvent], stress: &mut Stress) {
        let was_break = matches!(self.patients.phase, PatientPhase::BreakDialogue);
        self.flow.observe(events);
        self.patients.observe(events, &mut self.requests, stress);
        if was_break && self.patients.is_complete() {
            self.stand_up();
        }
    }

    pub fn dismiss_patient_if_standing(&mut self) {
        if !self.seated && !matches!(self.patients.phase, PatientPhase::WaitingForInvitation) {
            self.patients.dismiss();
        }
    }

    fn stand_up(&mut self) {
        let approach = self
            .nav
            .closest_walkable(self.seat.approach)
            .unwrap_or(self.seat.approach);
        self.player.position = Vec3::new(approach.x, 0.0, approach.y);
        self.player.yaw = self.walk.yaw;
        self.seated = false;
    }

    pub fn update(
        &mut self,
        dt: f32,
        input: &crate::game::Input,
        dialogue_busy: bool,
        assets: &mut Assets,
        root: &Path,
        stress: &mut Stress,
    ) {
        let patients_complete = self.patients.is_complete();
        self.flow.update(
            dt,
            self.seated,
            patients_complete,
            dialogue_busy,
            &mut self.requests,
        );
        if self.seated {
            self.patients.update(
                dt,
                dialogue_busy,
                assets,
                &mut self.requests,
                stress,
                &self.nav,
            );
        } else {
            self.dismiss_patient_if_standing();
        }
        self.update_clipboard();
        self.update_hover(dt, input, dialogue_busy, assets);
        if !self.controls_locked(dialogue_busy) {
            self.handle_pointer(input, assets);
        }
        if self.handbook_open {
            self.handle_book_pointer(input);
        }
        let busy = self.controls_locked(dialogue_busy);
        self.update_housing_drag(input, assets, busy);
        self.update_pill_drag(input, busy);
        self.update_pill_box_drag(dt, input, assets, busy);
        self.advance_player(dt, assets, root);
        self.patients.advance_animation(dt, assets);
        for prop in &mut self.props {
            prop.advance(dt, assets);
        }
        if let Some(physics) = &mut self.pill_physics
            && let Some(prop) = self.props.first_mut()
        {
            let target = self.pill_drag.as_ref().map(|drag| (drag.node, drag.target));
            let housing_target = self
                .housing_drag
                .as_ref()
                .filter(|drag| drag.moved)
                .map(|drag| (drag.start_hit, drag.target));
            physics.update(dt, prop, target, housing_target);
        }
        let desired = if self.seated {
            if self.handbook_open {
                "book"
            } else if self.filling {
                "filling"
            } else if self.report_paper {
                "clipboard"
            } else if self.patients.has_consultation() {
                "table"
            } else {
                "seated"
            }
        } else if self.flow.opening_is_showing() {
            "opening"
        } else {
            "gameplay"
        };
        self.camera
            .update(&self.level, desired, self.player.position, dt);
    }

    /// Clicking the open 3D book pages: left page turns back / closes, right
    /// page turns forward. The reading state machine decides the action.
    fn handle_book_pointer(&mut self, input: &crate::game::Input) {
        if !input.left_pressed {
            return;
        }
        let (Some(mouse), Some(transform)) =
            (input.mouse_position, self.level.named.get("Book").copied())
        else {
            return;
        };
        let aspect = if input.screen_size.y > 0.0 {
            input.screen_size.x / input.screen_size.y
        } else {
            1.0
        };
        let Some((origin, direction)) = self.camera.ray(mouse, input.screen_size, aspect) else {
            return;
        };
        let inverse = transform.inverse();
        let local_origin = inverse.transform_point3(origin);
        let local_direction = inverse.transform_vector3(direction);
        let half = Vec3::new(0.104, 0.013, 0.149);
        let left_center = Vec3::new(-0.107, 0.010, 0.0);
        let right_center = Vec3::new(0.107, 0.010, 0.0);
        let left = ray_box(
            local_origin,
            local_direction,
            left_center,
            half,
            Quat::IDENTITY,
            100.0,
        );
        let right = ray_box(
            local_origin,
            local_direction,
            right_center,
            half,
            Quat::IDENTITY,
            100.0,
        );
        self.book_click = match (left, right) {
            (Some(l), Some(r)) => Some(if l <= r {
                BookSide::Left
            } else {
                BookSide::Right
            }),
            (Some(_), None) => Some(BookSide::Left),
            (None, Some(_)) => Some(BookSide::Right),
            (None, None) => None,
        };
    }

    pub fn take_book_click_side(&mut self) -> Option<BookSide> {
        self.book_click.take()
    }

    pub fn update_injection(
        &mut self,
        dt: f32,
        input: &crate::game::Input,
        assets: &Assets,
        injection: &mut Injection,
    ) {
        if injection.take_reset() {
            self.kit.reset();
            self.release_kit();
        }
        if self.filling
            && self.camera.shot == "filling"
            && self.camera.elapsed >= self.camera.duration
        {
            self.handle_filling_pointer(input, injection);
        } else {
            self.release_kit();
            if !self.filling {
                self.kit.cancel_alignment();
            }
        }
        let forward = self.camera.current.forward();
        let up = self.camera.current.up();
        self.kit.update(
            dt,
            injection.chamber() / CAPACITY,
            injection.vial_fraction(),
            forward.cross(up),
            up,
        );
        injection.docked = self.kit.docked();
        injection.aligning = self.kit.aligning();
        self.props[1].transform = self.kit.syringe();
        self.props[2].transform = self.kit.vial();
        self.sync_injection_visual(assets, injection);
    }

    fn release_kit(&mut self) {
        self.kit_drag = None;
        self.plunger_drag = None;
        self.kit.release();
    }

    #[cfg(test)]
    pub fn plunger_world(&self, assets: &Assets) -> Option<Vec3> {
        let prop = self.props.get(1)?;
        let base = prop.node_world_position(assets, "Plunger")?;
        Some(base + prop.transform.transform_vector3(Vec3::Y * 0.1115))
    }

    fn handle_filling_pointer(&mut self, input: &crate::game::Input, injection: &mut Injection) {
        if !input.left {
            self.release_kit();
            return;
        }
        let Some(mouse) = input.mouse_position else {
            self.release_kit();
            return;
        };
        let screen = input.screen_size;
        let Some((origin, direction)) = self.camera.ray(mouse, screen, screen.x / screen.y) else {
            return;
        };
        if input.left_pressed
            && let Some((part, hit)) = self.kit.pick(origin, direction)
        {
            let syringe = self.kit.syringe();
            match part {
                Part::Thumb if !self.kit.aligning() => {
                    let tip = syringe.transform_point3(
                        Vec3::Y * (0.1115 + injection.chamber() / CAPACITY * PLUNGER_TRAVEL),
                    );
                    let travel = syringe.transform_vector3(Vec3::Y * PLUNGER_TRAVEL);
                    if let (Some(from), Some(to)) = (
                        self.camera.project_to_screen(tip, screen),
                        self.camera.project_to_screen(tip + travel, screen),
                    ) && from.distance_squared(to) > 4.0
                    {
                        self.plunger_drag = Some(PlungerDrag {
                            start_mouse: mouse,
                            screen_travel: to - from,
                            start_chamber: injection.chamber(),
                        });
                    }
                }
                Part::Barrel | Part::Vial => {
                    let plane = if part == Part::Vial {
                        Vec3::Y
                    } else {
                        -self.camera.current.forward()
                    };
                    if direction.dot(plane).abs() > 1e-5 {
                        let anchor = if part == Part::Vial {
                            self.kit.cancel_alignment();
                            self.kit.vial().w_axis.truncate()
                        } else {
                            self.kit.begin_barrel_drag(hit)
                        };
                        self.kit_drag = Some(KitDrag {
                            part,
                            initial_cursor: hit,
                            anchor,
                            plane,
                        });
                    }
                }
                Part::Thumb => {}
            }
        }
        if let Some(drag) = &self.plunger_drag {
            let progress = (mouse - drag.start_mouse).dot(drag.screen_travel)
                / drag.screen_travel.length_squared();
            injection.set_chamber(drag.start_chamber + progress * CAPACITY);
        }
        if let Some(drag) = &self.kit_drag {
            let denominator = direction.dot(drag.plane);
            if denominator.abs() > 1e-5 {
                let t = (drag.initial_cursor - origin).dot(drag.plane) / denominator;
                let target = drag.anchor + origin + direction * t - drag.initial_cursor;
                match drag.part {
                    Part::Barrel => self.kit.move_barrel_target(target),
                    Part::Vial => self.kit.move_vial_target(target),
                    Part::Thumb => {}
                }
            }
        }
    }

    pub fn debug_dock_injection(&mut self) {
        self.kit.debug_dock(1.0);
    }

    pub fn injection_guide(&self, screen: Vec2) -> Option<egui::Shape> {
        if !self.filling
            || self.kit.docked()
            || self.camera.shot != "filling"
            || self.camera.elapsed < self.camera.duration
        {
            return None;
        }
        let center = self.kit.vial().transform_point3(Vec3::Y * (PORT_Y + 0.001));
        let points = (0..32)
            .map(|i| {
                let angle = i as f32 * std::f32::consts::TAU / 32.0;
                let point = center + Vec3::new(angle.cos(), 0.0, angle.sin()) * 0.010;
                self.camera
                    .project_to_screen(point, screen)
                    .map(|pos| egui::pos2(pos.x, pos.y))
            })
            .collect::<Option<Vec<_>>>()?;
        let color = if self.kit.aligning() {
            egui::Color32::from_rgb(100, 242, 199)
        } else {
            egui::Color32::from_rgb(102, 207, 238)
        };
        Some(egui::Shape::closed_line(
            points,
            egui::Stroke::new(1.5_f32, color),
        ))
    }

    /// Escape cancels a drag without closing the whole game.
    pub fn cancel_pill_drag(&mut self, assets: &Assets) -> bool {
        if self.pill_drag.take().is_some() {
            return true;
        }
        if let Some(drag) = self.housing_drag.take() {
            self.props[0].transform = drag.start_pose;
            if let Some(physics) = &mut self.pill_physics {
                physics.restore_housing(drag.start_pose);
            }
            return true;
        }
        if let Some(drag) = self.pill_box_drag.take() {
            self.pill_box_open = drag.start_open;
            self.props[0].sample_fraction(assets, "Open", drag.start_open);
            return true;
        }
        false
    }

    fn toggle_pill_box(&mut self, assets: &Assets) {
        let target = if self.pill_box_open > 0.5 { 0.0 } else { 1.0 };
        self.pill_box_open = target;
        if let Some(prop) = self.props.first_mut() {
            prop.play(assets, "Open", false, target <= 0.01);
        }
    }

    fn update_housing_drag(&mut self, input: &crate::game::Input, assets: &Assets, busy: bool) {
        if busy || !self.seated || !self.patients.in_consultation() {
            self.housing_drag = None;
            return;
        }
        if !input.left {
            if self.housing_drag.take().is_some_and(|drag| !drag.moved) {
                self.toggle_pill_box(assets);
            }
            return;
        }
        let (Some(drag), Some(mouse)) = (self.housing_drag.as_mut(), input.mouse_position) else {
            return;
        };
        let wheel = input.scroll_steps();
        drag.moved |= mouse.distance(drag.start_mouse) > 6.0 || wheel != 0.0;
        drag.lift = (drag.lift + 0.025 * wheel).clamp(0.0, 0.8);
        if !drag.moved {
            return;
        }
        let Some((origin, direction)) = self.camera.ray(
            mouse,
            input.screen_size,
            input.screen_size.x / input.screen_size.y,
        ) else {
            return;
        };
        let denominator = direction.dot(drag.plane_normal);
        if denominator.abs() > 1e-5 {
            let distance = (drag.start_hit - origin).dot(drag.plane_normal) / denominator;
            if distance > 0.0 {
                drag.target = origin + direction * distance + Vec3::Y * drag.lift;
            }
        }
    }

    fn update_pill_drag(&mut self, input: &crate::game::Input, busy: bool) {
        if busy || !input.left || !self.seated || !self.patients.in_consultation() {
            self.pill_drag = None;
            return;
        }
        let Some(drag) = self.pill_drag.as_mut() else {
            return;
        };
        let Some((origin, direction)) = input.mouse_position.and_then(|mouse| {
            self.camera.ray(
                mouse,
                input.screen_size,
                input.screen_size.x / input.screen_size.y,
            )
        }) else {
            return;
        };
        if direction.y.abs() <= 1e-5 {
            return;
        }
        let distance = (drag.start_position.y - origin.y) / direction.y;
        if distance <= 0.0 {
            return;
        }
        drag.lift = (drag.lift + input.scroll_steps() * 0.01).clamp(0.012, 0.2);
        let hit = origin + direction * distance;
        drag.target = drag.start_position + (hit - drag.start_hit) + Vec3::Y * drag.lift;
    }

    /// Drag the pill-box tray with the mouse (pulling down opens it); a plain
    /// click toggles between open and closed as a fallback.
    fn update_pill_box_drag(
        &mut self,
        dt: f32,
        input: &crate::game::Input,
        assets: &Assets,
        busy: bool,
    ) {
        if busy
            || !self.seated
            || !self.patients.in_consultation()
            || self.pill_drag.is_some()
            || self.housing_drag.is_some()
        {
            self.pill_box_drag = None;
            return;
        }
        let Some(drag) = self.pill_box_drag else {
            return;
        };
        if input.left {
            let Some(mouse) = input.mouse_position else {
                return;
            };
            let delta = mouse - drag.start_mouse;
            let mut state = drag;
            if delta.length() > 6.0 {
                state.moved = true;
            }
            self.pill_box_drag = Some(state);
            if state.moved {
                let projected =
                    delta.dot(state.screen_travel) / state.screen_travel.length_squared();
                let requested = (state.start_open + projected).clamp(0.0, 1.0);
                let travel = (0.18 / 0.12) * dt;
                let opening =
                    self.pill_box_open + (requested - self.pill_box_open).clamp(-travel, travel);
                self.pill_box_open = opening;
                if let Some(prop) = self.props.first_mut() {
                    prop.sample_fraction(assets, "Open", opening);
                }
            }
        } else {
            let drag = self.pill_box_drag.take().unwrap_or(drag);
            let target = if drag.moved {
                self.pill_box_open
            } else if drag.start_open > 0.5 {
                0.0
            } else {
                1.0
            };
            self.pill_box_open = target;
            if let Some(prop) = self.props.first_mut() {
                if drag.moved {
                    prop.sample_fraction(assets, "Open", target);
                } else {
                    prop.play(assets, "Open", false, target <= 0.01);
                }
            }
        }
    }

    fn update_clipboard(&mut self) {
        let Some(progress) = self.patients.clipboard_progress() else {
            if let Some(clipboard) = self.props.get_mut(CLIPBOARD_PROP) {
                clipboard.visible = false;
                clipboard.opacity = 0.0;
                clipboard.paper_motion = None;
            }
            self.clipboard_from = None;
            return;
        };
        let opacity = clipboard_opacity(progress, self.patients.clipboard_departure_progress());
        if self.clipboard_from.is_none() {
            let from = self
                .patients
                .actor()
                .map(|actor| {
                    let hand = actor
                        .root_matrix()
                        .transform_point3(Vec3::new(0.0, 0.48, 0.20));
                    let rotation = Quat::from_rotation_y(actor.yaw) * Quat::from_rotation_x(-0.2);
                    (hand, rotation)
                })
                .unwrap_or((CLIPBOARD_TARGET, Quat::IDENTITY));
            self.clipboard_from = Some(from);
        }
        let from = self
            .clipboard_from
            .unwrap_or((CLIPBOARD_TARGET, Quat::IDENTITY));
        let pose = clipboard_placement(from, (CLIPBOARD_TARGET, Quat::IDENTITY), progress);
        if let Some(clipboard) = self.props.get_mut(CLIPBOARD_PROP) {
            clipboard.visible = opacity > 0.001;
            clipboard.opacity = opacity;
            clipboard.transform = Mat4::from_rotation_translation(pose.1, pose.0);
            clipboard.paper_motion = self.clipboard_paper.as_ref().and_then(|paper| {
                let strength = clipboard_paper_strength(progress);
                (strength > 0.0).then_some((
                    paper.node,
                    astrae_render::PaperMotion {
                        elapsed_seconds: progress * CLIPBOARD_DELIVERY_SECONDS,
                        strength,
                    },
                ))
            });
        }
    }

    fn set_destination(&mut self, goal: Vec2, arrival: Arrival) {
        let start = Vec2::new(self.player.position.x, self.player.position.z);
        if let Some(path) = self.nav.path(start, goal) {
            if matches!(arrival, Arrival::Door)
                && path.last().copied().unwrap_or(start).distance(goal) > 0.4
            {
                return;
            }
            self.walk.path = path.into();
            self.arrival = arrival;
            self.upcoming_travel = matches!(arrival, Arrival::Door).then_some(Room::Corridor);
        }
    }

    fn handle_pointer(&mut self, input: &crate::game::Input, assets: &mut Assets) {
        let Some(mouse) = input.mouse_position else {
            return;
        };
        let aspect = if input.screen_size.y > 0.0 {
            input.screen_size.x / input.screen_size.y
        } else {
            1.0
        };
        let Some((origin, direction)) = self.camera.ray(mouse, input.screen_size, aspect) else {
            return;
        };
        let floor = if direction.y < -1e-5 {
            let distance = -origin.y / direction.y;
            (distance > 0.0).then_some(distance)
        } else {
            None
        };
        let can_stand = !self.patients.blocks_standing();
        if input.right_clicked && self.seated && self.patients.has_consultation() {
            let limit = floor.unwrap_or(100.0);
            let limit = self
                .nav
                .hit_obstacle(origin, direction, limit)
                .map_or(limit, |hit| hit.0);
            let mesh_hit = self
                .patients
                .actor()
                .and_then(|actor| actor.raycast(assets, origin, direction, limit))
                .is_some();
            if mesh_hit || self.patients.seat_hit(origin, direction, limit) {
                self.patients.open_report(&mut self.requests);
                return;
            }
        }
        if input.left_pressed && self.seated && self.patients.in_consultation() {
            if self.hovered == Hover::Clipboard {
                self.patients.open_report(&mut self.requests);
                return;
            }
            if self.book_hit(origin, direction).is_some() {
                self.book_clicked = true;
                return;
            }
            if self.kit_hit(origin, direction).is_some() {
                self.kit_clicked = true;
                return;
            }
            if let Some(target) = self
                .pill_physics
                .as_ref()
                .and_then(|physics| physics.pick(origin, direction))
            {
                self.start_pill_box_interaction(
                    target,
                    origin,
                    direction,
                    mouse,
                    input.screen_size,
                );
                return;
            }
        }
        if !input.left_clicked {
            return;
        }
        let obstacle = self
            .nav
            .hit_obstacle(origin, direction, floor.unwrap_or(100.0));
        if let Some((_, kind, _)) = obstacle {
            match kind {
                ObstacleKind::Chair | ObstacleKind::Desk => {
                    if self.seated {
                        if kind == ObstacleKind::Chair && can_stand {
                            self.stand_up();
                        }
                    } else {
                        if !self.level.edits.deleted.contains("DoctorChair") {
                            self.set_destination(self.seat.approach, Arrival::Sit);
                        }
                    }
                }
                ObstacleKind::Door => {
                    if self.hovered == Hover::Door {
                        self.set_destination(self.door_approach, Arrival::Door);
                    }
                }
                ObstacleKind::RobeRack => {
                    if !self.seated && !self.player.has_robe() {
                        self.set_destination(ROBE_RACK_APPROACH, Arrival::Robe);
                    }
                }
                ObstacleKind::Other => {}
            }
            return;
        }
        if self.seated {
            return;
        }
        let Some(floor) = floor else {
            return;
        };
        let hit = origin + direction * floor;
        if hit.x.abs() <= 4.0 && hit.z.abs() <= 3.0 {
            self.set_destination(Vec2::new(hit.x, hit.z), Arrival::Idle);
        }
    }

    fn start_pill_box_interaction(
        &mut self,
        target: BoxPick,
        origin: Vec3,
        direction: Vec3,
        mouse: Vec2,
        screen: Vec2,
    ) {
        let transform = self.props[0].transform;
        match target {
            BoxPick::Pill { node, position } if direction.y.abs() > 1e-5 => {
                let distance = (position.y - origin.y) / direction.y;
                if distance > 0.0 {
                    let lift = 0.065;
                    self.pill_drag = Some(PillItemDrag {
                        node,
                        start_position: position,
                        start_hit: origin + direction * distance,
                        lift,
                        target: position + Vec3::Y * lift,
                    });
                }
            }
            BoxPick::Housing { distance } => {
                let hit = origin + direction * distance;
                self.housing_drag = Some(HousingDrag {
                    start_mouse: mouse,
                    start_pose: transform,
                    target: hit,
                    start_hit: hit,
                    plane_normal: -self.camera.current.forward(),
                    lift: 0.0,
                    moved: false,
                });
            }
            BoxPick::Drawer => {
                let base = transform.w_axis.truncate();
                let travel = transform.transform_vector3(Vec3::Z * 0.12);
                if let (Some(start), Some(end)) = (
                    self.camera.project_to_screen(base, screen),
                    self.camera.project_to_screen(base + travel, screen),
                ) && start.distance_squared(end) > 4.0
                {
                    self.pill_box_drag = Some(PillDrag {
                        start_mouse: mouse,
                        screen_travel: end - start,
                        start_open: self.pill_box_open,
                        moved: false,
                    });
                }
            }
            _ => {}
        }
    }

    fn advance_player(&mut self, dt: f32, assets: &mut Assets, root: &Path) {
        if self.seated {
            return;
        }
        if self.walk.path.is_empty()
            && matches!(self.arrival, Arrival::Idle)
            && self.walk.speed == 0.0
        {
            self.player.set_motion(Motion::Idle, assets);
            self.player.advance(dt, assets);
            return;
        }
        if let Some(speed) = self
            .walk
            .advance(&mut self.player.position, &mut self.player.yaw, dt)
        {
            self.player.set_motion(Motion::Walk(speed), assets);
        } else {
            match self.arrival {
                Arrival::Sit => self.sit(assets),
                Arrival::Door => {
                    self.pending_travel = Some(Room::Corridor);
                    self.player.set_motion(Motion::Idle, assets);
                }
                Arrival::Robe => {
                    let facing = ROBE_RACK_POSITION
                        - Vec2::new(self.player.position.x, self.player.position.z);
                    if facing.length_squared() <= ROBE_REACH * ROBE_REACH {
                        self.player.yaw = facing.x.atan2(facing.y);
                        self.walk.yaw = self.player.yaw;
                        let result = crate::asset_paths::file(root, ROBE_ASSET)
                            .map_err(anyhow::Error::from)
                            .and_then(|path| self.player.wear_robe(assets, &path));
                        match result {
                            Ok(()) => self.hide_hanging_robe(assets),
                            Err(error) => eprintln!("Cannot equip robe: {error:#}"),
                        }
                    }
                    self.player.set_motion(Motion::Idle, assets);
                }
                Arrival::Idle => {
                    self.player.set_motion(Motion::Idle, assets);
                }
            }
            self.arrival = Arrival::Idle;
        }
        self.player.advance(dt, assets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_paper_lifts_in_flight_and_settles_flat() {
        let impact = LANDING_START + (1.0 - LANDING_START) * LANDING_CONTACT;
        assert_eq!(clipboard_paper_strength(0.0), 0.0);
        assert!(clipboard_paper_strength(0.4) > 0.8);
        assert!(clipboard_paper_strength(impact) > 0.5);
        assert_eq!(clipboard_paper_strength(1.0), 0.0);
    }

    #[test]
    fn clipboard_landing_never_penetrates_the_desk() {
        let target = (CLIPBOARD_TARGET, Quat::IDENTITY);
        for frame in 0..=300 {
            let t = frame as f32 / 300.0;
            let (position, rotation) = clipboard_landing(target, t);
            let mut lowest = f32::INFINITY;
            for x in [-0.119, 0.119] {
                for z in [-0.183, 0.164] {
                    let point = position + rotation * Vec3::new(x, 0.0, z);
                    lowest = lowest.min(point.y - target.0.y);
                }
            }
            assert!(lowest >= -1e-5, "desk penetration at {t}: {lowest}");
            if (t - LANDING_CONTACT).abs() < 1e-5 {
                assert!(lowest.abs() < 1e-5);
                assert!(rotation.dot(target.1).abs() < 0.9999);
            }
        }
        assert_eq!(clipboard_landing(target, 1.0), target);
    }

    #[test]
    fn clipboard_fades_in_before_landing_and_out_while_standing() {
        assert_eq!(clipboard_opacity(0.0, 0.0), 0.0);
        assert!((clipboard_opacity(0.15 / CLIPBOARD_DELIVERY_SECONDS, 0.0) - 0.5).abs() < 1e-5);
        assert_eq!(
            clipboard_opacity(0.30 / CLIPBOARD_DELIVERY_SECONDS, 0.0),
            1.0
        );
        assert_eq!(clipboard_opacity(1.0, 0.0), 1.0);
        assert!((clipboard_opacity(1.0, 0.5) - 0.5).abs() < 1e-5);
        assert_eq!(clipboard_opacity(1.0, 1.0), 0.0);
        assert_eq!(clipboard_opacity(1.0, 2.0), 0.0);
    }

    #[test]
    fn clipboard_flight_starts_at_the_hand_and_ends_on_the_desk() {
        let from = (
            Vec3::new(-0.85, 1.15, -2.48),
            Quat::from_rotation_y(0.2) * Quat::from_rotation_x(-0.2),
        );
        let target = (CLIPBOARD_TARGET, Quat::IDENTITY);
        assert_eq!(clipboard_placement(from, target, 0.0), from);
        assert_eq!(clipboard_placement(from, target, 1.0), target);
        let mid = clipboard_placement(from, target, 0.35);
        assert!(mid.0.y > from.0.y, "the paper arcs above the hand");
    }
}

#[test]
fn old_patient_entries_default_to_normal_breathing() {
    let case: PatientCase = serde_json::from_value(serde_json::json!({
        "id":"test", "npc_scene":"test.glb", "complaint":"test.dialog", "report":"report.dialog"
    }))
    .unwrap();
    assert!(!case.rapid_breathing);
}
