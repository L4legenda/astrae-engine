//! Interactive handbook controller. The office shows the animated
//! `desk_handbook.glb` (morph targets `Open`, `Page01`, `Page02`) on the desk;
//! this state machine drives its morph weights, page turns and the small
//! on-screen reading hint.

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};

const SPREADS: usize = 3;
const OPEN_SECONDS: f32 = 1.4;
const PAGE_SECONDS: f32 = 0.8;
const CLOSE_SECONDS: f32 = 1.4;

/// Morph weights for the three handbook clips, each in `0..=1`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BookFractions {
    pub open: f32,
    pub page01: f32,
    pub page02: f32,
}

struct Turn {
    from: usize,
    to: usize,
    elapsed: f32,
}

struct Closing {
    elapsed: f32,
    from: BookFractions,
}

#[derive(Default)]
pub struct Handbook {
    open: bool,
    spread: usize,
    opening: f32,
    turn: Option<Turn>,
    closing: Option<Closing>,
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Handbook {
    pub fn new() -> Self {
        Self::default()
    }

    /// Logically open (the 3D book is open or opening).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Playing the reverse `Open` animation after closing.
    pub fn is_closing(&self) -> bool {
        self.closing.is_some()
    }

    /// True while the book or its furniture should keep the reader camera.
    pub fn is_visible(&self) -> bool {
        self.open || self.closing.is_some()
    }

    #[cfg(test)]
    pub fn spread(&self) -> usize {
        self.spread
    }

    pub fn open(&mut self) {
        if !self.open {
            self.open = true;
            self.spread = 0;
            self.opening = 0.0;
            self.turn = None;
            self.closing = None;
        }
    }

    /// Drop any open/close animation immediately (room changes, restarts).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn close(&mut self) {
        if self.open {
            let from = self.fractions();
            self.open = false;
            self.turn = None;
            self.closing = Some(Closing { elapsed: 0.0, from });
        }
    }

    /// Advance opening, page-turn and closing timers.
    pub fn advance(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        if self.open {
            self.opening = (self.opening + dt / OPEN_SECONDS).min(1.0);
            if let Some(turn) = &mut self.turn {
                turn.elapsed += dt;
                if turn.elapsed >= PAGE_SECONDS {
                    self.spread = turn.to;
                    self.turn = None;
                }
            }
        }
        if let Some(closing) = &mut self.closing {
            closing.elapsed += dt;
            if closing.elapsed >= CLOSE_SECONDS {
                self.closing = None;
            }
        }
    }

    /// Current morph fractions for the 3D book prop.
    pub fn fractions(&self) -> BookFractions {
        if self.open {
            let open = ease(self.opening);
            let (mut page01, mut page02) = match self.spread {
                0 => (0.0, 0.0),
                1 => (1.0, 0.0),
                _ => (1.0, 1.0),
            };
            if let Some(turn) = &self.turn {
                let progress = ease(turn.elapsed / PAGE_SECONDS);
                if turn.to > turn.from {
                    if turn.from == 0 {
                        page01 = progress;
                        page02 = 0.0;
                    } else {
                        page01 = 1.0;
                        page02 = progress;
                    }
                } else if turn.to == 0 {
                    page01 = 1.0 - progress;
                    page02 = 0.0;
                } else {
                    page01 = 1.0;
                    page02 = 1.0 - progress;
                }
            }
            BookFractions {
                open,
                page01,
                page02,
            }
        } else if let Some(closing) = &self.closing {
            let keep = 1.0 - ease(closing.elapsed / CLOSE_SECONDS);
            BookFractions {
                open: closing.from.open * keep,
                page01: closing.from.page01 * keep,
                page02: closing.from.page02 * keep,
            }
        } else {
            BookFractions::default()
        }
    }

    /// True once the cover and any page turn have finished animating, so page
    /// clicks can be accepted.
    pub fn is_settled(&self) -> bool {
        self.open && self.opening >= 1.0 && self.turn.is_none()
    }

    /// Turn one spread forward. Returns `true` when already on the last spread
    /// (the caller plays the page-limit sound).
    pub fn next(&mut self) -> bool {
        if !self.open || self.turn.is_some() || self.opening < 1.0 {
            return false;
        }
        if self.spread + 1 >= SPREADS {
            return true;
        }
        self.turn = Some(Turn {
            from: self.spread,
            to: self.spread + 1,
            elapsed: 0.0,
        });
        false
    }

    /// Turn one spread back, or close the book when on the first spread.
    /// Returns `true` when the page-limit sound should play (never here, kept
    /// for symmetry with [`Self::next`]).
    pub fn back(&mut self) -> bool {
        if !self.open || self.turn.is_some() || self.opening < 1.0 {
            return false;
        }
        if self.spread == 0 {
            self.close();
            return false;
        }
        self.turn = Some(Turn {
            from: self.spread,
            to: self.spread - 1,
            elapsed: 0.0,
        });
        false
    }

    /// Draw the small reading hint / page indicator over the 3D book.
    pub fn show(&mut self, ctx: &egui::Context) {
        if !self.is_visible() {
            return;
        }
        let screen = ctx.content_rect();
        let scale = (screen.width() / 1920.0).min(screen.height() / 1080.0);
        if scale <= 0.0 {
            return;
        }
        egui::Area::new(egui::Id::unique("handbook_hud"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::ZERO)
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                ui.set_clip_rect(screen);
                let painter = ui.painter().clone();
                let pill = Rect::from_center_size(
                    Pos2::new(screen.center().x, screen.max.y - 44.0 * scale),
                    Vec2::new(860.0 * scale, 48.0 * scale),
                );
                painter.rect_filled(
                    pill,
                    19.0 * scale,
                    Color32::from_rgba_unmultiplied(9, 14, 12, 215),
                );
                painter.rect_stroke(
                    pill,
                    19.0 * scale,
                    Stroke::new(
                        1.0 * scale,
                        Color32::from_rgba_unmultiplied(179, 209, 189, 70),
                    ),
                    egui::StrokeKind::Inside,
                );
                let page_text = format!("{} / {}", self.spread + 1, SPREADS);
                painter.text(
                    Pos2::new(pill.min.x + 34.0 * scale, pill.center().y),
                    Align2::LEFT_CENTER,
                    page_text,
                    FontId::new(
                        21.0 * scale,
                        egui::FontFamily::Name("LiberationSansBold".into()),
                    ),
                    Color32::from_rgb(155, 214, 184),
                );
                let hint = if self.is_open() {
                    "ЛКМ по странице или ← / → — листать · Esc — закрыть"
                } else {
                    "Закрываем книгу…"
                };
                painter.text(
                    Pos2::new(pill.center().x + 34.0 * scale, pill.center().y),
                    Align2::CENTER_CENTER,
                    hint,
                    FontId::proportional(19.0 * scale),
                    Color32::from_rgba_unmultiplied(236, 240, 234, 235),
                );
            });
    }
}
