//! One input tick per GUI frame. All events stay inside the owning editor instance.
use super::*;
use crate::navigation::SceneInput;
use api::{Button, Step};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Vec2};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

fn button(which: Option<Button>) -> PointerButton {
    match which.unwrap_or(Button::Left) {
        Button::Left => PointerButton::Primary,
        Button::Right => PointerButton::Secondary,
        Button::Middle => PointerButton::Middle,
    }
}
fn chord(name: &str) -> Result<(Key, Modifiers)> {
    let mut parts = name.split('+').collect::<Vec<_>>();
    let text = parts.pop().context("Нужна клавиша")?;
    let key = Key::from_name(text)
        .or_else(|| Key::from_name(&text.to_ascii_uppercase()))
        .context("Неизвестная клавиша")?;
    let mut mods = Modifiers::NONE;
    for m in parts {
        match m.to_ascii_lowercase().as_str() {
            "shift" => mods.shift = true,
            "ctrl" | "control" | "cmd" => {
                mods.ctrl = true;
                mods.command = true
            }
            "alt" => mods.alt = true,
            _ => anyhow::bail!("Неизвестный модификатор"),
        }
    }
    Ok((key, mods))
}

pub(super) struct Script {
    pub task: jobs::Task,
    steps: Vec<Step>,
    base: u64,
    pub index: usize,
    tick: u32,
    waiting: Option<Instant>,
    down: Option<PointerButton>,
    keys: HashSet<Key>,
    pointer: Option<Pos2>,
    drag: Option<(Pos2, Pos2)>,
    complete_step: bool,
    pub waiting_pixels: bool,
    pub single: bool,
    pub min_frame: u64,
    pub actions: Vec<Value>,
    pub images: Vec<Value>,
    pub deadline: Instant,
    pub revision: u64,
}

impl Script {
    pub fn new(task: jobs::Task, frame: &inspect::Frame, cmd: &Command) -> Result<Self> {
        let (base, steps, single, min_frame) = match cmd {
            Command::Capture(a) => {
                let after = a.after_frame.unwrap_or(frame.id);
                ensure!(after <= frame.id + 120, "Слишком далёкий номер кадра");
                (
                    frame.id,
                    vec![Step::Capture {
                        target: a.target,
                        camera_id: a.camera_id,
                        label: None,
                    }],
                    true,
                    after,
                )
            }
            Command::UiRun(a) => {
                if a.frame_id == 0
                    || a.frame_id > frame.id
                    || a.frame_id < frame.identity_since
                    || frame.layout > frame.id
                {
                    return Err(reject("stale_frame", "Получите свежий кадр ui_inspect"));
                }
                ensure!((1..=128).contains(&a.steps.len()), "Нужно 1–128 шагов");
                let mut count = 0;
                for step in &a.steps {
                    match step {
                        Step::Capture { .. } => count += 1,
                        Step::Drag {
                            frames: Some(n), ..
                        } => ensure!(
                            (2..=120).contains(n),
                            "Перетаскивание занимает 2–120 кадров"
                        ),
                        Step::WaitFor {
                            target,
                            frames,
                            timeout_ms,
                            ..
                        } => {
                            ensure!(
                                frames.is_some() || target.is_some(),
                                "Нужна цель или длительность ожидания"
                            );
                            ensure!(
                                frames.unwrap_or(1) <= 600 && timeout_ms.unwrap_or(5000) <= 15000,
                                "Слишком долгое ожидание"
                            )
                        }
                        Step::Text { text } => {
                            ensure!(text.len() <= 16384, "Длина текста ограничена")
                        }
                        Step::Key { key, .. } => {
                            chord(key)?;
                        }
                        _ => {}
                    }
                }
                ensure!(count <= 16, "Не более 16 снимков за один сценарий");
                (a.frame_id, a.steps.clone(), false, 0)
            }
            _ => unreachable!(),
        };
        Ok(Self {
            task,
            steps,
            base,
            index: 0,
            tick: 0,
            waiting: None,
            down: None,
            keys: HashSet::new(),
            pointer: None,
            drag: None,
            complete_step: false,
            waiting_pixels: false,
            single,
            min_frame,
            actions: vec![],
            images: vec![],
            deadline: Instant::now() + Duration::from_secs(60),
            revision: frame.rev,
        })
    }
    pub fn progress(&self) -> Value {
        json!({"completed_steps":self.index,"total_steps":self.steps.len(),"last_completed":self.index.checked_sub(1),
            "actions":self.actions,"frames":self.images})
    }
    pub fn done(&self) -> bool {
        self.index == self.steps.len()
    }
    pub fn held(&self) -> bool {
        self.down.is_some() || !self.keys.is_empty()
    }
    /// PNG encoding can complete several repaints after the texture was read.
    /// Use the submitted frame's metadata so the trace and the image agree.
    pub fn finish_capture(&mut self, image: &Value) {
        self.images.push(image.clone());
        self.waiting_pixels = false;
        self.finish_step(json!({
            "frame_id": image["frame_id"], "revision": image["revision"],
            "time": image["time"], "zoom": image["graph_zoom"], "path": image["path"]
        }));
    }
    fn finish_step(&mut self, mut action: Value) {
        let op = serde_json::to_value(&self.steps[self.index]).unwrap();
        action["op"] = op["op"].clone();
        action["step"] = op;
        self.actions.push(action);
        self.index += 1;
        self.tick = 0;
        self.waiting = None;
        self.complete_step = false;
        self.drag = None;
        if !self.done() {
            let mut running = Reply::pending(Status::Running, &self.task.id, "frames");
            running.data["completed_steps"] = json!(self.index);
            running.data["total_steps"] = json!(self.steps.len());
            self.task.finish(running);
        }
    }
    pub fn enter(
        &mut self,
        frame: &inspect::Frame,
        raw: &mut RawInput,
        keys: &mut SceneInput,
    ) -> Result<()> {
        if self.done() || self.waiting_pixels || frame.id < self.min_frame {
            return Ok(());
        }
        if self.single {
            self.tick = 1;
            return Ok(());
        }
        let step = &self.steps[self.index];
        let locate = |a| frame.locate(a, Some(self.base));
        let mut move_to = |pos: Pos2, action: Option<(PointerButton, bool)>| -> Result<()> {
            if self.down == Some(PointerButton::Secondary)
                && let Some(old) = self.pointer
            {
                keys.motion((pos - old) * frame.scale)
            }
            self.pointer = Some(pos);
            raw.events.push(Event::PointerMoved(pos));
            if let Some((button, pressed)) = action {
                if pressed {
                    ensure!(self.down.is_none(), "Кнопка мыши уже нажата");
                    self.down = Some(button)
                } else {
                    ensure!(self.down == Some(button), "Нет соответствующего нажатия");
                    self.down = None
                }
                raw.events.push(Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            Ok(())
        };
        self.complete_step = true;
        match step {
            Step::Hover { target } | Step::Move { target } => move_to(locate(target)?, None)?,
            Step::Press { target, button: b } | Step::Release { target, button: b } => {
                move_to(
                    locate(target)?,
                    Some((button(*b), matches!(step, Step::Press { .. }))),
                )?;
            }
            Step::Click { target, button: b } => {
                let at = locate(target)?;
                move_to(at, Some((button(*b), self.tick == 0)))?;
                self.complete_step = self.tick == 1;
            }
            Step::Drag {
                from,
                to,
                frames,
                button: b,
            } => {
                let count = frames.unwrap_or(8);
                if self.tick == 0 {
                    self.drag = Some((locate(from)?, locate(to)?))
                }
                let (origin, end) = self.drag.context("Нет начала жеста")?;
                let position = origin.lerp(end, (self.tick as f32 / count as f32).min(1.));
                let release = self.tick > count;
                move_to(
                    position,
                    (self.tick == 0 || release).then_some((button(*b), !release)),
                )?;
                self.complete_step = release;
            }
            Step::Scroll { target, delta } => {
                move_to(locate(target)?, None)?;
                ensure!(
                    delta.iter().all(|v| v.is_finite() && v.abs() <= 10000.),
                    "Некорректная прокрутка"
                );
                raw.events.push(Event::MouseWheel {
                    source: egui::MouseWheelSource::Trackpad,
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::from(*delta),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                });
            }
            Step::Key { key, down } => {
                let (key, modifiers) = chord(key)?;
                raw.events.push(Event::ModifiersChanged(modifiers));
                for pressed in [true, false] {
                    if down.is_some_and(|d| d != pressed) {
                        continue;
                    }
                    if pressed {
                        ensure!(self.keys.insert(key), "Клавиша уже нажата")
                    } else {
                        ensure!(self.keys.remove(&key), "Клавиша не нажата")
                    }
                    raw.events.push(Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers,
                    });
                    keys.inject(key, pressed);
                }
            }
            Step::Text { text } => raw.events.push(Event::Text(text.clone())),
            Step::WaitFor {
                target,
                visible,
                frames,
                timeout_ms,
            } => {
                let start = *self.waiting.get_or_insert_with(Instant::now);
                let ready = target
                    .as_ref()
                    .is_none_or(|id| frame.matches(id, *visible, None, None));
                self.complete_step = ready && self.tick + 1 >= frames.unwrap_or(1);
                if !self.complete_step
                    && start.elapsed() > Duration::from_millis(timeout_ms.unwrap_or(5000) as u64)
                {
                    return Err(reject("timeout", "Условие ожидания не выполнено"));
                }
            }
            Step::Assert {
                target,
                visible,
                enabled,
                rect,
                hovered,
                pressed,
            } => {
                if !frame.phase(target, *hovered, *pressed)
                    || !frame.matches(target, *visible, *enabled, *rect)
                {
                    return Err(reject(
                        "assertion_failed",
                        format!("Условие для {target} не выполнено"),
                    ));
                }
            }
            Step::Capture { .. } => self.complete_step = false,
        }
        self.tick += 1;
        Ok(())
    }

    pub fn after(
        &mut self,
        frame: &inspect::Frame,
    ) -> Option<(api::CaptureTarget, Option<u64>, Option<String>)> {
        if self.done() || self.waiting_pixels || self.tick == 0 {
            return None;
        }
        if let Step::Capture {
            target,
            camera_id,
            label,
        } = &self.steps[self.index]
        {
            if frame.loading {
                return None;
            }
            self.waiting_pixels = true;
            return Some((*target, *camera_id, label.clone()));
        }
        if self.complete_step {
            self.finish_step(json!({
                "frame_id":frame.id, "revision":frame.rev, "time":frame.clock, "zoom":frame.zoom
            }))
        }
        None
    }
}
