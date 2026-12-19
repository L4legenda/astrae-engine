//! Injection filling mini-game: the orthographic filling camera shows the
//! syringe and vial; this overlay provides the current dose, target band,
//! reset and return-to-desk controls.

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};

pub const CAPACITY: f32 = 5.0;
pub const TARGET: f32 = 3.0;
pub const TOLERANCE: f32 = 0.1;

pub const INITIAL_SOLUTION: f32 = 10.0;
pub const PLUNGER_TRAVEL: f32 = 0.0585;

pub struct Injection {
    open: bool,
    pub docked: bool,
    pub aligning: bool,
    chamber: f32,
    volume: f32,
    vial_volume: f32,
    spilled: f32,
    reset_requested: bool,
}

impl Injection {
    pub fn new() -> Self {
        Self {
            open: false,
            docked: false,
            aligning: false,
            chamber: 0.0,
            volume: 0.0,
            vial_volume: INITIAL_SOLUTION,
            spilled: 0.0,
            reset_requested: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn reset(&mut self) {
        self.chamber = 0.0;
        self.volume = 0.0;
        self.vial_volume = INITIAL_SOLUTION;
        self.docked = false;
        self.aligning = false;
        self.spilled = 0.0;
        self.reset_requested = true;
    }

    pub fn take_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset_requested)
    }

    pub fn ready(&self) -> bool {
        (self.volume - TARGET).abs() <= TOLERANCE
    }

    pub fn chamber(&self) -> f32 {
        self.chamber
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn vial_fraction(&self) -> f32 {
        self.vial_volume / INITIAL_SOLUTION
    }

    pub fn set_chamber(&mut self, chamber: f32) {
        let chamber = chamber.clamp(0.0, CAPACITY);
        let delta = chamber - self.chamber;
        if delta > 0.0 && self.docked {
            let transfer = delta.min(self.vial_volume);
            self.volume += transfer;
            self.vial_volume -= transfer;
        } else if delta < 0.0 {
            let expelled = (-delta).min(self.volume);
            self.volume -= expelled;
            if self.docked {
                self.vial_volume += expelled;
            } else {
                self.spilled += expelled;
            }
        }
        self.chamber = chamber;
    }

    /// Draw the overlay. Returns true when "К столу" was clicked.
    pub fn show(&mut self, ctx: &egui::Context, guide: Option<egui::Shape>) -> bool {
        if !self.open {
            return false;
        }
        let screen = ctx.content_rect();
        let scale = (screen.width() / 1920.0).min(screen.height() / 1080.0);
        if scale <= 0.0 {
            return false;
        }
        let panel_size = Vec2::new(760.0 * scale, 170.0 * scale);
        let panel = Rect::from_min_size(
            Pos2::new(
                screen.center().x - panel_size.x * 0.5,
                screen.max.y - 44.0 * scale - panel_size.y,
            ),
            panel_size,
        );
        let bar = Rect::from_min_size(
            Pos2::new(panel.min.x + 40.0 * scale, panel.min.y + 64.0 * scale),
            Vec2::new(panel.width() - 80.0 * scale, 16.0 * scale),
        );
        let close_rect = Rect::from_min_size(
            Pos2::new(panel.max.x - 148.0 * scale, panel.max.y - 43.0 * scale),
            Vec2::new(116.0 * scale, 30.0 * scale),
        );
        let reset_rect = Rect::from_min_size(
            Pos2::new(panel.min.x + 32.0 * scale, panel.max.y - 43.0 * scale),
            Vec2::new(116.0 * scale, 30.0 * scale),
        );
        let mut close = false;
        egui::Area::new(egui::Id::new("injection_overlay"))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .movable(false)
            .fixed_pos(panel.min)
            .default_size(panel.size())
            .constrain(false)
            .show(ctx, |ui| {
                ui.set_min_size(panel.size());
                ui.set_clip_rect(screen);
                let painter = ui.painter().clone();
                if let Some(guide) = guide {
                    painter.add(guide);
                }
                painter.rect_filled(
                    panel,
                    12.0 * scale,
                    Color32::from_rgba_unmultiplied(9, 17, 15, 225),
                );
                painter.rect_stroke(
                    panel,
                    12.0 * scale,
                    Stroke::new(
                        1.0 * scale,
                        Color32::from_rgba_unmultiplied(179, 209, 189, 89),
                    ),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    Pos2::new(panel.min.x + 32.0 * scale, panel.min.y + 24.0 * scale),
                    Align2::LEFT_CENTER,
                    "НАБОР РАСТВОРА",
                    FontId::new(
                        17.0 * scale,
                        egui::FontFamily::Name("LiberationSansBold".into()),
                    ),
                    Color32::from_rgb(155, 214, 184),
                );
                painter.text(
                    Pos2::new(panel.max.x - 32.0 * scale, panel.min.y + 24.0 * scale),
                    Align2::RIGHT_CENTER,
                    format!(
                        "Шприц {:.2} · Склянка {:.2} · Вылито {:.2} мл",
                        self.volume, self.vial_volume, self.spilled
                    ),
                    FontId::new(
                        24.0 * scale,
                        egui::FontFamily::Name("LiberationSansBold".into()),
                    ),
                    if self.ready() {
                        Color32::from_rgb(84, 229, 153)
                    } else {
                        Color32::WHITE
                    },
                );
                // Track and target band.
                painter.rect_filled(bar, 8.0 * scale, Color32::from_rgb(32, 44, 39));
                let band_start = bar.min.x + bar.width() * ((TARGET - TOLERANCE) / CAPACITY);
                let band_end = bar.min.x + bar.width() * ((TARGET + TOLERANCE) / CAPACITY);
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(band_start, bar.min.y),
                        Pos2::new(band_end, bar.max.y),
                    ),
                    0.0,
                    Color32::from_rgba_unmultiplied(84, 229, 153, 70),
                );
                painter.rect_stroke(
                    Rect::from_min_max(
                        Pos2::new(band_start, bar.min.y),
                        Pos2::new(band_end, bar.max.y),
                    ),
                    0.0,
                    Stroke::new(1.0 * scale, Color32::from_rgb(84, 229, 153)),
                    egui::StrokeKind::Inside,
                );
                let fill_width = bar.width() * (self.volume / CAPACITY).clamp(0.0, 1.0);
                painter.rect_filled(
                    Rect::from_min_size(bar.min, Vec2::new(fill_width, bar.height())),
                    8.0 * scale,
                    Color32::from_rgb(83, 196, 166),
                );
                let status = if self.aligning {
                    "Игла выравнивается над пробкой".to_owned()
                } else if !self.docked {
                    "Перетащите шприц к склянке, чтобы соединить их".to_owned()
                } else if self.ready() {
                    "Доза набрана — можно вернуться к осмотру".to_owned()
                } else {
                    format!("Перетащите поршень и наберите {TARGET:.1} мл (±{TOLERANCE:.1})")
                };
                painter.text(
                    Pos2::new(panel.center().x, panel.min.y + 108.0 * scale),
                    Align2::CENTER_CENTER,
                    status,
                    FontId::proportional(15.0 * scale),
                    if self.ready() {
                        Color32::from_rgb(84, 229, 153)
                    } else {
                        Color32::from_rgba_unmultiplied(220, 226, 218, 200)
                    },
                );
                let reset = ui
                    .interact(
                        reset_rect,
                        ui.id().with("injection_reset"),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let close_resp = ui
                    .interact(
                        close_rect,
                        ui.id().with("injection_close"),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let reset_clicked = reset.clicked();
                let close_clicked = close_resp.clicked();
                for (rect, response, caption, primary) in [
                    (reset_rect, reset, "Сброс (R)", false),
                    (close_rect, close_resp, "К столу", true),
                ] {
                    let fill = if response.hovered() {
                        Color32::from_rgba_unmultiplied(61, 110, 87, 242)
                    } else {
                        Color32::from_rgba_unmultiplied(30, 46, 40, 230)
                    };
                    painter.rect_filled(rect, 5.0 * scale, fill);
                    painter.rect_stroke(
                        rect,
                        5.0 * scale,
                        Stroke::new(
                            1.0 * scale,
                            if primary {
                                Color32::from_rgba_unmultiplied(153, 201, 166, 217)
                            } else {
                                Color32::from_rgba_unmultiplied(120, 140, 128, 160)
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        caption,
                        FontId::proportional(14.0 * scale),
                        Color32::WHITE,
                    );
                }
                if reset_clicked {
                    self.reset();
                }
                if close_clicked {
                    close = true;
                }
            });
        close
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dose_ready_band_matches_the_target() {
        let mut injection = Injection::new();
        injection.open();
        assert!(!injection.ready());
        injection.docked = true;
        injection.set_chamber(2.8);
        assert!(!injection.ready());
        injection.set_chamber(3.0);
        assert!(injection.ready());
        injection.set_chamber(3.09);
        assert!(injection.ready());
        injection.set_chamber(3.2);
        assert!(!injection.ready());
        injection.reset();
        assert_eq!(injection.volume(), 0.0);
    }

    #[test]
    fn plunger_transfers_liquid_only_through_a_connected_vial() {
        let mut injection = Injection::new();
        injection.set_chamber(2.0);
        assert_eq!(injection.volume(), 0.0);
        injection.set_chamber(0.0);
        injection.docked = true;
        injection.set_chamber(3.0);
        assert_eq!(injection.volume(), 3.0);
        assert_eq!(injection.vial_volume, 7.0);
        injection.set_chamber(2.0);
        assert_eq!(injection.vial_volume, 8.0);
        injection.docked = false;
        injection.set_chamber(1.0);
        assert_eq!(injection.volume(), 1.0);
        assert_eq!(injection.vial_volume, 8.0);
    }
}
