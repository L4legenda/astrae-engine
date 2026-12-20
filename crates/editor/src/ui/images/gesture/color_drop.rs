//! Dragging or holding either swatch owns the pointer until release.
//! This state belongs to the image tab, just like a brush stroke.
use super::*;
use photo::controls::{DropEffect, color_drop};

const HOLD: f64 = 0.28;
const DRAG_DISTANCE: f32 = 6.;
const OFFSET: Vec2 = vec2(19., -25.);

struct Carry {
    origin: Pos2,
    started: f64,
    target: Target,
    ink: [f32; 4],
    lifted: Option<f64>,
    cursor: Pos2,
    valid: bool,
    speed: f32,
    angle: f32,
}

impl Carry {
    fn center(&self, now: f64) -> Pos2 {
        let age = (now - self.lifted.unwrap_or(now)) as f32;
        self.origin
            .lerp(self.cursor + OFFSET, (age / 0.12).clamp(0., 1.))
    }

    fn move_to(&mut self, pos: Pos2, dt: f32) {
        let dt = dt.clamp(0.001, 0.05);
        let v = (pos - self.cursor) / dt;
        self.cursor = pos;
        if v.length_sq() > 25. {
            self.angle = v.angle();
        }
        let speed = (v.length() / 1800.).min(1.);
        self.speed += (speed - self.speed) * (1. - (-dt * 18.).exp());
    }
}

enum Feedback {
    Land {
        at: Pos2,
        color: Color32,
        started: f64,
    },
    Return {
        from: Pos2,
        to: Pos2,
        color: Color32,
        started: f64,
    },
}

#[derive(Default)]
pub struct ColorDrop {
    carry: Option<Carry>,
    feedback: Option<Feedback>,
    // Egui can report a click on release even after a stationary long press.
    cancelled: bool,
}

impl ColorDrop {
    pub fn active(&self) -> bool {
        self.carry.is_some() || self.cancelled
    }

    /// Pointer motion can follow a release in the very same frame. Use the
    /// release point for both overlay hit testing and image coordinates.
    pub fn cursor(&self, input: &egui::InputState) -> Option<Pos2> {
        if !self.active() {
            return input.pointer.interact_pos();
        }
        if input.pointer.primary_released() {
            for event in &input.events {
                if let egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    pos,
                    ..
                } = event
                {
                    return Some(*pos);
                }
            }
        }
        input.pointer.hover_pos()
    }

    /// Returns true for a normal picker activation, including a keyboard click.
    pub fn swatch(&mut self, r: &Response, ink: [f32; 4], doc: &PhotoDocument) -> bool {
        let (now, pressed, released, origin) = r.ctx.input(|i| {
            (
                i.time,
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                // A very quick flick can arrive entirely between two frames.
                // On release egui has already cleared its press origin.
                i.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        pos,
                        ..
                    } if r.rect.contains(*pos) => Some(*pos),
                    _ => None,
                }),
            )
        });
        if pressed
            && r.enabled()
            && (r.is_pointer_button_down_on() || released)
            && let Some(origin) = origin
        {
            self.feedback = None;
            self.cancelled = false;
            self.carry = Some(Carry {
                origin,
                started: now,
                target: target(doc),
                ink,
                lifted: None,
                cursor: origin,
                valid: false,
                speed: 0.,
                angle: 0.,
            });
        }
        if !r.clicked() || self.cancelled {
            return false;
        }
        match &self.carry {
            Some(c) => {
                c.lifted.is_none()
                    && now - c.started < HOLD
                    && r.ctx.input(|input| {
                        self.cursor(input)
                            .is_some_and(|pos| pos.distance(c.origin) < DRAG_DISTANCE)
                    })
            }
            // If focus or the tab changed, egui may still deliver the old
            // release as a click. Accept only a new tap or keyboard activation.
            None => pressed || !released,
        }
    }

    pub fn update(
        &mut self,
        ui: &Ui,
        doc: &mut PhotoDocument,
        cursor: Option<Pos2>,
        pixel: Option<Pos2>,
        notice: &mut Option<String>,
    ) {
        let (now, dt, down, released, cancel) = ui.input(|i| {
            (
                i.time,
                i.unstable_dt,
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.key_pressed(Key::Escape)
                    || i.pointer.button_pressed(egui::PointerButton::Secondary),
            )
        });
        self.cancelled &= down;
        let Some(mut carry) = self.carry.take() else {
            return;
        };
        let Some(pos) = cursor.filter(|_| carry.target == target(doc) && (down || released)) else {
            self.cancelled = down;
            return;
        };
        if carry.lifted.is_none() {
            if cancel {
                self.cancelled = down;
                return;
            }
            if pos.distance(carry.origin) >= DRAG_DISTANCE {
                // Follow the pointer immediately when dragged. The lift
                // animation from the swatch is reserved for a stationary hold.
                carry.lifted = Some(now - 0.12);
            } else if down && now - carry.started >= HOLD {
                carry.lifted = Some(now);
            } else if released {
                return;
            }
        }
        carry.move_to(pos, dt);
        let pixel = pixel.filter(|p| {
            p.is_finite()
                && p.x >= 0.
                && p.y >= 0.
                && p.x < doc.size().width as f32
                && p.y < doc.size().height as f32
        });
        carry.valid = pixel.is_some() && doc.paintable();
        if !cancel && !released {
            self.carry = Some(carry);
            return;
        }
        self.cancelled = down;
        if carry.lifted.is_none() {
            return;
        }
        let color = palette::color(carry.ink);
        if !cancel && pixel.is_some() && !carry.valid {
            *notice = Some("Для заливки выберите видимый незаблокированный слой".into());
        }
        if !cancel && let Some(pixel) = pixel.filter(|_| carry.valid) {
            match doc.fill(pixel.x as i32, pixel.y as i32, carry.ink) {
                Ok(true) => {
                    self.feedback = Some(Feedback::Land {
                        at: pos,
                        color,
                        started: now,
                    });
                    *notice = None;
                    return;
                }
                Ok(false) => return,
                Err(error) => *notice = Some(error),
            }
        }
        self.feedback = Some(Feedback::Return {
            from: carry.center(now),
            to: carry.origin,
            color,
            started: now,
        });
    }

    pub fn overlay(&mut self, ui: &Ui) {
        if self.carry.is_none() && self.feedback.is_none() {
            return;
        }
        let now = ui.input(|i| i.time);
        // The ring starts on the tool rail, outside the canvas clip.
        let p = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            ui.scope_id().with("carried-color"),
        ));
        if let Some(c) = &self.carry {
            let color = palette::color(c.ink);
            if let Some(lifted) = c.lifted {
                let age = (now - lifted) as f32;
                let t = (age / 0.2).clamp(0., 1.) - 1.;
                let pop = 1. + 2.35 * t.powi(3) + 1.35 * t.powi(2);
                let scale = vec2(1. + c.speed * 0.19, 1. - c.speed * 0.075) * (0.65 + pop * 0.35);
                color_drop(
                    &p,
                    c.center(now),
                    DropEffect::Bead {
                        scale,
                        angle: c.angle,
                        opacity: 1.,
                    },
                    color,
                    c.valid,
                );
                if c.valid {
                    color_drop(&p, c.cursor, DropEffect::Target, color, true);
                }
                hint(&p, c.cursor, c.valid);
                if age >= 0.2 && c.speed < 0.001 {
                    return;
                }
            } else {
                let progress = ((now - c.started) / HOLD).clamp(0., 1.) as f32;
                color_drop(&p, c.origin, DropEffect::Hold(progress), color, false);
            }
        } else if let Some(feedback) = &self.feedback {
            match *feedback {
                Feedback::Land { at, color, started } if now - started < 0.52 => {
                    color_drop(
                        &p,
                        at,
                        DropEffect::Splash((now - started) as f32),
                        color,
                        true,
                    );
                }
                Feedback::Return {
                    from,
                    to,
                    color,
                    started,
                } if now - started < 0.25 => {
                    let t = ((now - started) / 0.25) as f32;
                    let center = from.lerp(to, 1. - (1. - t).powi(3));
                    color_drop(
                        &p,
                        center,
                        DropEffect::Bead {
                            scale: Vec2::splat(1. - 0.7 * t),
                            angle: 0.,
                            opacity: 1. - t * t,
                        },
                        color,
                        false,
                    );
                }
                _ => {
                    self.feedback = None;
                    return;
                }
            }
        }
        ui.ctx().request_repaint();
    }
}

fn hint(p: &Painter, pos: Pos2, valid: bool) {
    let text = if valid {
        "Залить область"
    } else {
        "Перенесите на изображение"
    };
    let galley = p.layout_no_wrap(text.to_owned(), FontId::proportional(11.), TEXT);
    let size = galley.size() + vec2(18., 10.);
    let bounds = p.ctx().viewport_rect().shrink(4.);
    let origin = (pos + vec2(27., 15.))
        .min(bounds.max - size)
        .max(bounds.min);
    p.rect(
        Rect::from_min_size(origin, size),
        8.,
        Color32::from_black_alpha(235),
        Stroke::new(1.0_f32, EDGE),
        StrokeKind::Inside,
    );
    p.galley(origin + vec2(9., 5.), galley, TEXT);
}
