//! Corridor and toilet: travel camera, click-to-walk, doors, toilet seats and
//! the start of the chapter-one ending sequence.

use std::{collections::VecDeque, path::Path};

use glam::{Mat4, Quat, Vec2, Vec3, Vec3Swizzles};

use crate::character::{Character, Motion};
use crate::game::Input;
use crate::navigation::{RoomNav, ray_box};
use crate::office::OfficeWalk;
use crate::prop::ModelProp;
use crate::rooms::Room;
use crate::scene::Level;

pub const CORRIDOR_ARRIVAL: Vec3 = Vec3::new(-6.0, 0.0, -1.0);
pub const CORRIDOR_ARRIVAL_YAW: f32 = 0.0;
pub const TOILET_ARRIVAL: Vec3 = Vec3::new(-1.85, 0.0, 2.3);
pub const TOILET_ARRIVAL_YAW: f32 = std::f32::consts::FRAC_PI_2;
const CORRIDOR_TOILET_APPROACH: Vec2 = Vec2::new(6.0, -7.0);
const TOILET_EXIT_APPROACH: Vec2 = Vec2::new(-1.85, 2.3);
const CHAPTER_WAIT_SECONDS: f32 = 5.0;
const INTRUDER_MODEL: &str = "scenes/npc/npc_2.glb";
const INTRUDER_SCALE: f32 = 1.7;
const INTRUDER_ENTRANCE: Vec3 = Vec3::new(-1.85, 0.0, 2.3);
const INTRUDER_DOOR_SECONDS: f32 = 0.5;
const INTRUDER_LOOK_SECONDS: f32 = 0.7;
const INTRUDER_TURN_SECONDS: f32 = 0.22;

#[derive(Clone, Copy)]
struct Door {
    center: Vec3,
    half: Vec3,
    approach: Vec2,
    destination: Room,
}

const CORRIDOR_DOOR: Door = Door {
    center: Vec3::new(6.0, 1.2, -8.0),
    half: Vec3::new(0.7, 1.2, 0.25),
    approach: CORRIDOR_TOILET_APPROACH,
    destination: Room::Toilet,
};

const TOILET_EXIT: Door = Door {
    center: Vec3::new(-3.0, 1.2, 2.3),
    half: Vec3::new(0.25, 1.2, 0.7),
    approach: TOILET_EXIT_APPROACH,
    destination: Room::Corridor,
};

#[derive(Clone, Copy)]
pub struct ToiletSeat {
    pub approach: Vec2,
    transform: Mat4,
    click_center: Vec3,
    click_half: Vec3,
}

impl ToiletSeat {
    fn from_transform(transform: Mat4) -> Self {
        Self {
            approach: transform.transform_point3(Vec3::new(0.0, 0.0, -1.325)).xz(),
            click_center: transform.transform_point3(Vec3::new(0.0, 1.125, 0.0)),
            click_half: Vec3::new(0.45, 0.8, 0.55),
            transform,
        }
    }

    fn pose(self, scale: f32) -> (Vec3, f32) {
        let facing = self.transform.transform_vector3(Vec3::NEG_Z);
        let yaw = facing.x.atan2(facing.z);
        let contact = Quat::from_rotation_y(yaw) * Vec3::new(0.0, 0.43, 0.042) * scale;
        (
            self.transform
                .transform_point3(Vec3::new(0.0, 0.706, -0.14))
                - contact,
            yaw,
        )
    }
}

/// Travel camera with an authored orientation, horizontal pan and 0.5–1.6× zoom.
pub struct TravelCamera {
    pub center: Vec3,
    pub offset: Vec3,
    pub zoom: f32,
    pub lens_degrees: f32,
    rotation: Quat,
}

impl TravelCamera {
    pub fn from_level(room: Room, level: &Level) -> Self {
        let (eye, center, lens) = if room == Room::Corridor {
            (
                Vec3::new(12.0, 16.0, 19.0),
                Vec3::new(-0.7, 0.65, -2.4),
                27.0,
            )
        } else {
            (
                Vec3::new(8.0, 13.0, 11.0),
                Vec3::new(0.0, 0.65, -0.15),
                28.0,
            )
        };
        let (eye_position, rotation, lens_degrees) = level.cameras.get("gameplay").map_or_else(
            || {
                (
                    eye,
                    Quat::from_mat4(&Mat4::look_at_rh(eye, center, Vec3::Y).inverse()),
                    lens,
                )
            },
            |shot| (shot.position, shot.rotation, shot.lens_degrees),
        );
        let offset = rotation * Vec3::Z * eye.distance(center);
        Self {
            center: eye_position - offset,
            offset,
            zoom: 1.0,
            lens_degrees,
            rotation,
        }
    }

    pub fn eye(&self) -> Vec3 {
        self.center + self.offset * self.zoom
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let view = Mat4::from_rotation_translation(self.rotation, self.eye()).inverse();
        let projection = Mat4::perspective_rh(self.lens_degrees.to_radians(), aspect, 0.05, 4000.0);
        projection * view
    }

    pub fn ray(&self, mouse: Vec2, screen: Vec2, aspect: f32) -> Option<(Vec3, Vec3)> {
        if screen.x <= 0.0 || screen.y <= 0.0 {
            return None;
        }
        let eye = self.eye();
        let forward = self.rotation * Vec3::NEG_Z;
        let right = self.rotation * Vec3::X;
        let up = self.rotation * Vec3::Y;
        let tan = (self.lens_degrees.to_radians() * 0.5).tan();
        let x = (mouse.x / screen.x) * 2.0 - 1.0;
        let y = 1.0 - (mouse.y / screen.y) * 2.0;
        let direction = (forward + right * (x * aspect * tan) + up * (y * tan)).normalize_or_zero();
        Some((eye, direction))
    }

    pub fn zoom(&mut self, wheel: f32) {
        self.zoom = (self.zoom * (-wheel * 0.12).exp()).clamp(0.5, 1.6);
    }

    /// Pan the travel camera with middle-mouse drag, matching the original
    /// `navigate_camera` (screen-plane shift scaled by zoom, height kept).
    pub fn pan(&mut self, delta: Vec2, middle: bool) {
        if !middle || delta == Vec2::ZERO {
            return;
        }
        let right = self.rotation * Vec3::X;
        let up = self.rotation * Vec3::Y;
        let shift = (right * -delta.x + up * delta.y) * 0.012 * self.zoom;
        self.center += Vec3::new(shift.x, 0.0, shift.z);
    }
}

enum ChapterPhase {
    Idle,
    Waiting(f32),
    IntruderWalking(VecDeque<Vec2>),
    IntruderOpening(f32),
    IntruderLook(f32),
    IntruderTurning { elapsed: f32, from: f32, to: f32 },
    IntruderLeaving(VecDeque<Vec2>),
    HeroStanding,
    HeroWalking,
    Ready,
}

#[derive(Clone, Copy, PartialEq)]
enum Arrival {
    Idle,
    Travel(Room),
    Seat(usize),
}

struct DoorRig {
    seat: usize,
    indices: Vec<usize>,
    bases: Vec<Mat4>,
    pivot: Vec3,
    amount: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocationHover {
    #[default]
    None,
    Door,
    Seat(usize),
}

pub struct Location {
    pub room: Room,
    pub level: Level,
    pub nav: RoomNav,
    pub camera: TravelCamera,
    walk: OfficeWalk,
    arrival: Arrival,
    pub seated: Option<usize>,
    pub pending_travel: Option<Room>,
    /// Set as soon as the player clicks a door, so the room can be preloaded
    /// while the doctor is still walking toward it.
    pub upcoming_travel: Option<Room>,
    pub chapter_started: bool,
    pub chapter_ready: bool,
    chapter_phase: ChapterPhase,
    pub intruder: Option<Character>,
    pub props: Vec<ModelProp>,
    pub door_highlight: crate::interaction_outline::DoorHighlight,
    pub seat_outlines: [Option<crate::scene::SceneObject>; 2],
    doors: Vec<DoorRig>,
    seats: [ToiletSeat; 2],
    hovered: LocationHover,
}

impl Location {
    pub fn new(room: Room, level: Level, nav: RoomNav, camera: TravelCamera, yaw: f32) -> Self {
        let seats = [("Toilet", -1.35), ("Toilet2", 1.35)].map(|(name, x)| {
            ToiletSeat::from_transform(level.named.get(name).copied().unwrap_or_else(|| {
                Mat4::from_scale_rotation_translation(
                    Vec3::splat(0.8),
                    Quat::from_rotation_y(std::f32::consts::PI),
                    Vec3::new(x, 0.0, -2.84),
                )
            }))
        });
        let mut location = Self {
            seats,
            room,
            level,
            nav,
            camera,
            walk: OfficeWalk::new(yaw),
            arrival: Arrival::Idle,
            seated: None,
            pending_travel: None,
            upcoming_travel: None,
            chapter_started: false,
            chapter_ready: false,
            chapter_phase: ChapterPhase::Idle,
            intruder: None,
            props: Vec::new(),
            seat_outlines: [None; 2],
            door_highlight: Default::default(),
            doors: Vec::new(),
            hovered: LocationHover::None,
        };
        location.setup_doors();
        location
    }

    fn setup_doors(&mut self) {
        for (seat, pivot_name) in ["OpenDoor", "OpenDoor2"].into_iter().enumerate() {
            let indices = self.level.cubicle_parts[seat].clone();
            if indices.is_empty() {
                continue;
            }
            let pivot = self
                .level
                .named
                .get(pivot_name)
                .map(|matrix| matrix.w_axis.truncate())
                .unwrap_or(Vec3::ZERO);
            for &index in &indices {
                self.level.objects[index].motion_id = Some(astrae_render::MotionId::new());
            }
            let bases = indices
                .iter()
                .map(|index| self.level.objects[*index].transform)
                .collect();
            self.doors.push(DoorRig {
                seat,
                indices,
                bases,
                pivot,
                amount: 0.0,
            });
        }
    }

    fn update_doors(&mut self, dt: f32) {
        let seated = self.seated;
        let opening = matches!(
            self.chapter_phase,
            ChapterPhase::IntruderOpening(_)
                | ChapterPhase::IntruderLook(_)
                | ChapterPhase::IntruderTurning { .. }
                | ChapterPhase::IntruderLeaving(_)
                | ChapterPhase::HeroStanding
        );
        for door in &mut self.doors {
            let target = f32::from(!opening && seated == Some(door.seat));
            let step = dt / 0.45;
            door.amount = (door.amount + (target - door.amount).clamp(-step, step)).clamp(0.0, 1.0);
            if door.amount <= 0.0 && door.bases.is_empty() {
                continue;
            }
            let eased = door.amount * door.amount * (3.0 - 2.0 * door.amount);
            let swing = Mat4::from_translation(door.pivot)
                * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2 * eased)
                * Mat4::from_translation(-door.pivot);
            for (slot, object_index) in door.indices.iter().enumerate() {
                if let Some(object) = self.level.objects.get_mut(*object_index) {
                    object.transform = swing * door.bases[slot];
                }
            }
        }
    }

    /// Replace the static corridor visitors with an animated model playing all
    /// three waiting-idle clips simultaneously.
    pub fn add_waiting_visitors(
        &mut self,
        assets: &mut astrae_assets::Assets,
        root: &Path,
    ) -> anyhow::Result<()> {
        let Some(transform) = self.level.named.get("waiting-visitors").copied() else {
            return Ok(());
        };
        if let Some(indices) = self.level.groups.get("waiting-visitors").cloned() {
            self.level.hidden_objects.extend(indices);
        }
        let mut prop = ModelProp::spawn(
            assets,
            &root.join("scenes/npc/waiting_visitors.glb"),
            transform,
            None,
        )?;
        prop.set_overlays(
            assets,
            &[
                "waiting_seated_idle",
                "waiting_seated_idle2",
                "waiting_seated_idle3",
            ],
            &[0.0, 0.55, 1.1],
        );
        self.props.push(prop);
        Ok(())
    }

    pub fn controls_locked(&self) -> bool {
        self.chapter_started
    }

    pub fn hover(&self) -> LocationHover {
        self.hovered
    }

    fn door_hit(&self, door: Door, origin: Vec3, direction: Vec3, limit: f32) -> Option<f32> {
        let leaf = ray_box(
            origin,
            direction,
            door.center,
            door.half,
            glam::Quat::IDENTITY,
            limit,
        );
        leaf.into_iter()
            .chain(self.door_highlight.hit(origin, direction, limit))
            .min_by(f32::total_cmp)
    }

    fn hover_target(&self, input: &Input) -> LocationHover {
        if self.controls_locked() || self.seated.is_some() {
            return LocationHover::None;
        }
        let Some(mouse) = input.mouse_position else {
            return LocationHover::None;
        };
        let aspect = if input.screen_size.y > 0.0 {
            input.screen_size.x / input.screen_size.y
        } else {
            1.0
        };
        let Some((origin, direction)) = self.camera.ray(mouse, input.screen_size, aspect) else {
            return LocationHover::None;
        };
        let floor = if direction.y < -1e-5 {
            let distance = -origin.y / direction.y;
            (distance > 0.0).then_some(distance)
        } else {
            None
        };
        let limit = floor.unwrap_or(100.0);
        let mut best: Option<(f32, LocationHover)> = None;
        let door = match self.room {
            Room::Corridor => Some(CORRIDOR_DOOR),
            Room::Toilet => Some(TOILET_EXIT),
            Room::Office => None,
        };
        if let Some(door) = door
            && let Some(distance) = self.door_hit(door, origin, direction, limit)
        {
            best = Some((distance, LocationHover::Door));
        }
        if self.room == Room::Toilet {
            for (index, seat) in self.seats.iter().enumerate() {
                if let Some(distance) = ray_box(
                    origin,
                    direction,
                    seat.click_center,
                    seat.click_half,
                    glam::Quat::IDENTITY,
                    limit,
                ) && best.is_none_or(|(current, _)| distance < current)
                {
                    best = Some((distance, LocationHover::Seat(index)));
                }
            }
        }
        best.map(|(_, hover)| hover).unwrap_or(LocationHover::None)
    }

    /// Door closure amounts (0 = open, 1 = closed) for the two cubicles.
    pub fn door_amounts(&self) -> [f32; 2] {
        let mut amounts = [0.0; 2];
        for door in &self.doors {
            amounts[door.seat] = door.amount;
        }
        amounts
    }

    fn set_destination(&mut self, player: &Character, goal: Vec2, arrival: Arrival) {
        let start = Vec2::new(player.position.x, player.position.z);
        if let Some(path) = self.nav.path(start, goal) {
            self.walk.path = path.into();
            self.arrival = arrival;
        }
    }

    pub fn update(
        &mut self,
        dt: f32,
        input: &Input,
        dialogue_busy: bool,
        player: &mut Character,
        assets: &mut astrae_assets::Assets,
        root: &Path,
    ) {
        self.camera.zoom(input.wheel + input.wheel_pixels / 60.0);
        self.camera.pan(input.mouse_delta, input.middle);
        self.update_doors(dt);
        self.hovered = if dialogue_busy {
            LocationHover::None
        } else {
            self.hover_target(input)
        };
        self.door_highlight
            .update(matches!(self.hovered, LocationHover::Door), dt);
        self.update_chapter(dt, player, assets, root);
        if let Some(intruder) = &mut self.intruder {
            intruder.advance(dt, assets);
        }
        for prop in &mut self.props {
            prop.advance(dt, assets);
        }
        if !self.controls_locked() && !dialogue_busy && self.seated.is_none() {
            self.handle_pointer(input, player);
        }
        if self.seated.is_some() {
            player.advance(dt, assets);
            return;
        }
        if self.walk.path.is_empty() && self.arrival == Arrival::Idle && self.walk.speed == 0.0 {
            player.set_motion(Motion::Idle, assets);
            player.advance(dt, assets);
            return;
        }
        if let Some(speed) = self.walk.advance(&mut player.position, &mut player.yaw, dt) {
            player.set_motion(Motion::Walk(speed), assets);
        } else {
            match self.arrival {
                Arrival::Travel(destination) => {
                    self.pending_travel = Some(destination);
                    player.set_motion(Motion::Idle, assets);
                }
                Arrival::Seat(index) => self.sit(index, player, assets),
                Arrival::Idle => {
                    player.set_motion(Motion::Idle, assets);
                }
            }
            self.arrival = Arrival::Idle;
        }
        player.advance(dt, assets);
    }

    fn handle_pointer(&mut self, input: &Input, player: &mut Character) {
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
        if input.right_pressed {
            self.walk.stop();
            self.arrival = Arrival::Idle;
            return;
        }
        if !input.left_pressed {
            return;
        }
        // Choose the closest clickable target on the ray: doors, toilet seats
        // or the floor plane.
        let mut best: Option<(f32, Arrival)> = floor.map(|distance| (distance, Arrival::Idle));
        let mut best_goal: Option<Vec2> = floor.map(|distance| {
            let hit = origin + direction * distance;
            Vec2::new(hit.x, hit.z)
        });
        let door = match self.room {
            Room::Corridor => Some(CORRIDOR_DOOR),
            Room::Toilet => Some(TOILET_EXIT),
            Room::Office => None,
        };
        if let Some(door) = door
            && let Some(distance) = self.door_hit(door, origin, direction, floor.unwrap_or(100.0))
            && best.is_none_or(|(best_distance, _)| distance < best_distance)
        {
            best = Some((distance, Arrival::Travel(door.destination)));
            best_goal = Some(door.approach);
        }
        if self.room == Room::Toilet {
            for (index, seat) in self.seats.iter().enumerate() {
                if let Some(distance) = ray_box(
                    origin,
                    direction,
                    seat.click_center,
                    seat.click_half,
                    glam::Quat::IDENTITY,
                    floor.unwrap_or(100.0),
                ) && best.is_none_or(|(best_distance, _)| distance < best_distance)
                {
                    best = Some((distance, Arrival::Seat(index)));
                    best_goal = Some(seat.approach);
                }
            }
        }
        match (best, best_goal) {
            (Some((_, arrival)), Some(goal)) => {
                if let Arrival::Travel(destination) = arrival {
                    self.upcoming_travel = Some(destination);
                }
                self.set_destination(player, goal, arrival);
            }
            (Some((_, Arrival::Idle)), None) => {
                // Clicking the sky does nothing.
            }
            _ => {}
        }
    }

    /// Automation helper: put the player on a toilet seat immediately.
    pub fn debug_sit_toilet(
        &mut self,
        index: usize,
        player: &mut Character,
        assets: &mut astrae_assets::Assets,
    ) {
        self.sit(index, player, assets);
    }

    fn sit(&mut self, index: usize, player: &mut Character, assets: &astrae_assets::Assets) {
        let Some(seat) = self.seats.get(index) else {
            return;
        };
        self.walk.stop();
        self.arrival = Arrival::Idle;
        let (position, yaw) = seat.pose(player.scale);
        player.position = position;
        player.yaw = yaw;
        self.walk.yaw = yaw;
        self.seated = Some(index);
        self.chapter_started = true;
        self.chapter_phase = ChapterPhase::Waiting(CHAPTER_WAIT_SECONDS);
        player.set_motion(Motion::Sit, assets);
        player.set_ground_seated(true);
    }

    /// Automation helper: start the chapter ending dialogue once the wait ends.
    pub fn debug_chapter_ready(&mut self) {
        self.chapter_phase = ChapterPhase::Ready;
        self.chapter_ready = true;
    }

    fn update_chapter(
        &mut self,
        dt: f32,
        player: &mut Character,
        assets: &mut astrae_assets::Assets,
        root: &Path,
    ) {
        use ChapterPhase::*;
        match &mut self.chapter_phase {
            Idle | Ready => {}
            Waiting(remaining) => {
                *remaining -= dt;
                if *remaining <= 0.0 {
                    let seat = self.seated.and_then(|index| self.seats.get(index)).copied();
                    let spawned = seat.and_then(|seat| {
                        let target = seat.approach + Vec2::new(0.0, 1.2);
                        let path = self.nav.path(INTRUDER_ENTRANCE.xz(), target)?;
                        Character::spawn(
                            assets,
                            &root.join(INTRUDER_MODEL),
                            INTRUDER_ENTRANCE,
                            0.0,
                            INTRUDER_SCALE,
                        )
                        .ok()
                        .map(|character| (character, path.into()))
                    });
                    if let Some((character, path)) = spawned {
                        self.intruder = Some(character);
                        self.chapter_phase = IntruderWalking(path);
                    } else {
                        self.chapter_phase = HeroStanding;
                    }
                }
            }
            IntruderWalking(path) => {
                if let Some(intruder) = &mut self.intruder {
                    if advance_intruder(intruder, path, 1.1 * dt) {
                        if let Some(seat) = self.seated.and_then(|index| self.seats.get(index)) {
                            let delta = seat.transform.w_axis.truncate() - intruder.position;
                            intruder.yaw = delta.x.atan2(delta.z);
                        }
                        intruder.set_motion(Motion::Idle, assets);
                        self.chapter_phase = IntruderOpening(INTRUDER_DOOR_SECONDS);
                    } else {
                        intruder.set_motion(Motion::Walk(0.8), assets);
                    }
                } else {
                    self.chapter_phase = HeroStanding;
                }
            }
            IntruderOpening(remaining) => {
                *remaining -= dt;
                if *remaining <= 0.0 {
                    self.chapter_phase = IntruderLook(INTRUDER_LOOK_SECONDS);
                }
            }
            IntruderLook(remaining) => {
                *remaining -= dt;
                if *remaining <= 0.0 {
                    let from = self.intruder.as_ref().map_or(0.0, |intruder| intruder.yaw);
                    self.chapter_phase = IntruderTurning {
                        elapsed: 0.0,
                        from,
                        to: from + std::f32::consts::PI,
                    };
                }
            }
            IntruderTurning { elapsed, from, to } => {
                *elapsed += dt;
                let t = (*elapsed / INTRUDER_TURN_SECONDS).clamp(0.0, 1.0);
                if let Some(intruder) = &mut self.intruder {
                    intruder.yaw = *from + (*to - *from) * t;
                }
                if t >= 1.0 {
                    let start = self
                        .intruder
                        .as_ref()
                        .map_or(INTRUDER_ENTRANCE, |npc| npc.position);
                    if let Some(path) = self.nav.path(start.xz(), INTRUDER_ENTRANCE.xz()) {
                        self.chapter_phase = IntruderLeaving(path.into());
                    } else {
                        self.intruder = None;
                        self.chapter_phase = HeroStanding;
                    }
                }
            }
            IntruderLeaving(path) => {
                if let Some(intruder) = &mut self.intruder
                    && !advance_intruder(intruder, path, 2.8 * dt)
                {
                    intruder.set_motion(Motion::Walk(1.0), assets);
                } else {
                    self.intruder = None;
                    self.chapter_phase = HeroStanding;
                }
            }
            HeroStanding => {
                if self
                    .seated
                    .is_none_or(|seat| self.door_amounts()[seat] <= 0.001)
                {
                    self.finish_chapter(player, assets);
                }
            }
            HeroWalking => {
                if self.walk.path.is_empty() && self.walk.speed <= 0.02 {
                    self.walk.stop();
                    player.set_motion(Motion::Idle, assets);
                    self.chapter_phase = Ready;
                    self.chapter_ready = true;
                }
            }
        }
    }

    fn finish_chapter(&mut self, player: &mut Character, assets: &mut astrae_assets::Assets) {
        let mut walking = false;
        if let Some(seat) = self.seated.and_then(|index| self.seats.get(index)).copied() {
            player.position = Vec3::new(seat.approach.x, 0.0, seat.approach.y);
            player.yaw = seat.pose(player.scale).1;
            player.set_motion(Motion::Stand, assets);
            player.set_ground_seated(false);
            // The original lets the doctor walk out of the cubicle before the
            // ending dialogue starts.
            let goal = seat.approach + Vec2::new(0.0, 1.5);
            self.walk.stop();
            if let Some(path) = self.nav.path(seat.approach, goal) {
                self.walk.path = path.into();
                self.walk.yaw = player.yaw;
                self.walk.speed = 0.0;
                walking = true;
            }
        }
        self.seated = None;
        if walking {
            self.chapter_phase = ChapterPhase::HeroWalking;
            self.chapter_ready = false;
        } else {
            self.chapter_phase = ChapterPhase::Ready;
            self.chapter_ready = true;
        }
    }
}

fn advance_intruder(actor: &mut Character, path: &mut VecDeque<Vec2>, mut remaining: f32) -> bool {
    while let Some(&target) = path.front() {
        let difference = target - actor.position.xz();
        let distance = difference.length();
        if distance > 0.001 {
            actor.yaw = difference.x.atan2(difference.y);
        }
        if distance <= remaining {
            actor.position.x = target.x;
            actor.position.z = target.y;
            remaining -= distance;
            path.pop_front();
        } else {
            let step = difference * (remaining / distance);
            actor.position.x += step.x;
            actor.position.z += step.y;
            break;
        }
    }
    path.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use astrae_assets::Assets;

    #[test]
    fn room_camera_keeps_the_saved_orientation_and_reversible_zoom() {
        let root = crate::test_assets_root();
        let mut level = crate::scene::load(
            &root.join(Room::Corridor.asset()),
            &root,
            &mut Assets::default(),
        )
        .unwrap();
        let shot = level.cameras.get_mut("gameplay").unwrap();
        let rotation = shot.rotation * Quat::from_rotation_z(0.25);
        shot.rotation = rotation;
        let mut camera = TravelCamera::from_level(Room::Corridor, &level);
        let screen = Vec2::new(1280.0, 720.0);
        let (_, ray) = camera
            .ray(screen * 0.5, screen, screen.x / screen.y)
            .unwrap();
        assert!(ray.distance(rotation * Vec3::NEG_Z) < 1e-6);
        let initial_eye = camera.eye();
        camera.zoom(2.0);
        assert!(camera.zoom < 1.0);
        camera.zoom(-2.0);
        assert!(camera.eye().distance(initial_eye) < 1e-5);
    }

    #[test]
    fn intrusion_opens_the_occupied_cubicle_before_the_visitor_leaves() {
        let root = crate::test_assets_root();
        let mut game = crate::game::Game::silent(&root);
        game.start_game().unwrap();
        for seat_index in 0..2 {
            game.debug_travel(Room::Toilet).unwrap();
            assert!(game.debug_sit_toilet(seat_index));
            let room = game.location.as_ref().unwrap();
            let actor = &game.office.as_ref().unwrap().player;
            let seat = room.seats[seat_index];
            let world_contact = actor
                .root_matrix()
                .transform_point3(Vec3::new(0.0, 0.43, 0.042));
            assert!(
                world_contact.distance(
                    seat.transform
                        .transform_point3(Vec3::new(0.0, 0.706, -0.14))
                ) < 1e-5
            );
            assert!((Quat::from_rotation_y(actor.yaw) * Vec3::Z).dot(Vec3::Z) > 0.999);
            let door = room
                .doors
                .iter()
                .find(|door| door.seat == seat_index)
                .unwrap();
            let parts = door.indices.clone();
            let original = door.bases.clone();
            assert!(parts.len() >= 3, "leaf, top and handle");

            let mut closed_during_wait = false;
            let mut opened_while_visited = false;
            let mut completed = false;
            for _ in 0..(60 * 20) {
                game.update(1.0 / 60.0, &Input::default());
                let room = game.location.as_ref().unwrap();
                let amount = room.door_amounts()[seat_index];
                if matches!(room.chapter_phase, ChapterPhase::Waiting(_)) && amount > 0.99 {
                    closed_during_wait = true;
                    for (&part, baseline) in parts.iter().zip(&original) {
                        assert_ne!(room.level.objects[part].transform, *baseline);
                    }
                }
                if matches!(room.chapter_phase, ChapterPhase::IntruderLook(_)) {
                    assert!(amount < 0.01);
                    assert!(room.intruder.is_some());
                    assert_eq!(room.seated, Some(seat_index));
                    opened_while_visited = true;
                }
                if room.chapter_ready {
                    assert!(room.seated.is_none());
                    assert!(room.intruder.is_none());
                    completed = true;
                    break;
                }
            }
            assert!(
                closed_during_wait && opened_while_visited && completed,
                "cubicle {seat_index}"
            );
        }
    }
}
