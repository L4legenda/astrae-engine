//! In-game HUD: stress meter with ECG pulse, earnings panel and the
//! end-of-shift notice. Layout and colours follow the Bevy game; rendering
//! uses egui instead of Bevy UI materials.

use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2};

const METER_WIDTH: f32 = 328.486_48;
const METER_HEIGHT: f32 = 118.0;
const EARNINGS_WIDTH: f32 = 328.0;
const EARNINGS_HEIGHT: f32 = 109.333_336;
const REVEAL_FADE: f32 = 1.0;
const VALUE_CHANGE: f32 = 1.5;
const ALARM_THRESHOLD: f32 = 80.0;
const CUE_COOLDOWN: f32 = 0.3;

#[derive(Default)]
pub struct StressCues {
    pub change: Option<&'static str>,
    pub alarm: bool,
}

const WAVEFORM: [(f32, f32); 14] = [
    (0.00, 0.00),
    (0.18, 0.00),
    (0.23, -0.06),
    (0.28, 0.00),
    (0.37, 0.00),
    (0.43, -0.11),
    (0.49, 0.25),
    (0.56, -0.45),
    (0.63, 0.44),
    (0.71, 0.00),
    (0.82, 0.00),
    (0.88, -0.08),
    (0.94, 0.00),
    (1.00, 0.00),
];

pub struct HudState {
    root: std::path::PathBuf,
    texture_empty: Option<TextureHandle>,
    texture_full: Option<TextureHandle>,
    texture_earnings: Option<TextureHandle>,
    beat_time: f32,
    cue_cooldown: f32,
    stress_revealed: bool,
    opacity: f32,
    displayed: f32,
    target: u8,
    from: f32,
    elapsed: f32,
    earnings_displayed: u32,
    completion_timer: Option<f32>,
    completion_pending: bool,
}

impl HudState {
    pub fn new(root: impl Into<std::path::PathBuf>) -> Self {
        Self {
            root: root.into(),
            texture_empty: None,
            texture_full: None,
            texture_earnings: None,
            beat_time: 0.0,
            cue_cooldown: 0.0,
            stress_revealed: false,
            opacity: 0.0,
            displayed: 0.0,
            target: 0,
            from: 0.0,
            elapsed: VALUE_CHANGE,
            earnings_displayed: u32::MAX,
            completion_timer: None,
            completion_pending: false,
        }
    }

    pub fn reset(&mut self) {
        let root = self.root.clone();
        *self = Self::new(root);
    }

    fn texture(&self, ctx: &egui::Context, path: &str) -> Option<TextureHandle> {
        let color = crate::ui::load_color_image(&self.root, path, 2048)?;
        Some(ctx.load_texture(format!("hud/{path}"), color, TextureOptions::LINEAR))
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        if self.texture_empty.is_none() {
            self.texture_empty = self.texture(ctx, "stress/meter_empty.png");
        }
        if self.texture_full.is_none() {
            self.texture_full = self.texture(ctx, "stress/meter_full.png");
        }
        if self.texture_earnings.is_none() {
            self.texture_earnings = self.texture(ctx, "ui/hud/earnings_panel.png");
        }
    }

    pub fn update(&mut self, dt: f32, stress: u8, earnings: u32, complete: bool) -> StressCues {
        let mut cues = StressCues::default();
        self.cue_cooldown = (self.cue_cooldown - dt).max(0.0);
        let previous = self.displayed;
        if !self.stress_revealed && stress > 0 {
            self.stress_revealed = true;
        }
        if stress != self.target {
            if self.cue_cooldown <= 0.0 {
                cues.change = Some(if stress > self.target {
                    "stress/audio/stress_up.ogg"
                } else {
                    "stress/audio/stress_down.ogg"
                });
                self.cue_cooldown = CUE_COOLDOWN;
            }
            self.target = stress;
            self.from = self.displayed;
            self.elapsed = 0.0;
        }
        if self.stress_revealed {
            self.elapsed = (self.elapsed + dt).min(VALUE_CHANGE);
            let fraction = if self.elapsed >= VALUE_CHANGE {
                1.0
            } else {
                self.elapsed / VALUE_CHANGE
            };
            self.displayed = self.from + (self.target as f32 - self.from) * fraction;
            self.opacity = (self.opacity + dt / REVEAL_FADE).min(1.0);
        }
        self.earnings_displayed = earnings;
        if complete {
            if self.completion_timer.is_none() && !self.completion_pending {
                self.completion_pending = true;
                self.completion_timer = Some(2.5);
            }
        } else {
            self.completion_pending = false;
            self.completion_timer = None;
        }
        if let Some(timer) = &mut self.completion_timer {
            *timer = (*timer - dt).max(0.0);
        }
        // Keep the current beat continuous as the displayed rate changes.
        self.beat_time = (self.beat_time + dt).rem_euclid(self.period());
        cues.alarm = previous < ALARM_THRESHOLD && self.displayed >= ALARM_THRESHOLD;
        cues
    }

    fn period(&self) -> f32 {
        1.0 - 0.005 * self.displayed
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        complete: bool,
        patient_count: usize,
        opacity: f32,
    ) {
        self.ensure_textures(ctx);
        let screen = ctx.content_rect();
        let scale = (screen.width() / 1920.0).min(screen.height() / 1080.0);
        if scale <= 0.0 {
            return;
        }
        let point = |x: f32, y: f32| Pos2::new(x * scale, y * scale);
        let rect = |x: f32, y: f32, w: f32, h: f32| {
            Rect::from_min_size(point(x, y), Vec2::new(w * scale, h * scale))
        };
        // Keep the full-screen HUD below interactive dialogue and report panels.
        egui::Area::new(egui::Id::unique("hud_overlay"))
            .order(egui::Order::Middle)
            .fixed_pos(Pos2::ZERO)
            .interactable(false)
            .show(ctx, |ui| {
                ui.multiply_opacity(opacity);
                ui.set_min_size(screen.size());
                ui.set_clip_rect(screen);
                let painter = ui.painter().clone();
                if self.stress_revealed {
                    let meter = rect(31.0, 24.0, METER_WIDTH, METER_HEIGHT);
                    let alpha = (self.opacity * 255.0) as u8;
                    if let Some(empty) = &self.texture_empty {
                        painter.image(
                            empty.id(),
                            meter,
                            uv(),
                            Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
                        );
                    }
                    let fill = ((self.displayed + 6.0) / 130.0).clamp(0.0, 1.0);
                    if let Some(full) = &self.texture_full {
                        let clip = Rect::from_min_max(
                            meter.min,
                            Pos2::new(meter.min.x + meter.width() * fill, meter.max.y),
                        );
                        painter.with_clip_rect(clip).image(
                            full.id(),
                            meter,
                            uv(),
                            Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
                        );
                    }
                    self.draw_pulse(&painter, meter, alpha);
                    let percentage = self.displayed.round() as u8;
                    let text_rect = rect(274.5 + 31.0, 64.0 + 24.0, 44.0, 20.0);
                    painter.text(
                        text_rect.center(),
                        Align2::CENTER_CENTER,
                        format!("{percentage}%"),
                        FontId::new(16.0 * scale, egui::FontFamily::Name("Calculator".into())),
                        Color32::from_rgba_unmultiplied(54, 230, 122, alpha),
                    );
                }
                if self.earnings_displayed != u32::MAX && self.earnings_displayed > 0 {
                    let panel = rect(31.0, 150.0, EARNINGS_WIDTH, EARNINGS_HEIGHT);
                    if let Some(earnings_texture) = &self.texture_earnings {
                        ui.painter()
                            .image(earnings_texture.id(), panel, uv(), Color32::WHITE);
                    }
                    let caption = rect(31.0 + 120.0, 150.0 + 28.0, 200.0, 20.0);
                    painter.text(
                        caption.left_center(),
                        Align2::LEFT_CENTER,
                        "ЗАРАБОТАНО",
                        FontId::proportional(12.0 * scale),
                        Color32::from_rgb(101, 109, 83),
                    );
                    let amount = self.earnings_displayed;
                    let size = match amount {
                        0..=999_999 => 28.0,
                        1_000_000..=9_999_999 => 26.0,
                        10_000_000..=999_999_999 => 23.0,
                        _ => 20.0,
                    };
                    let value = rect(31.0 + 120.0, 150.0 + 58.0, 240.0, 34.0);
                    painter.text(
                        value.left_center(),
                        Align2::LEFT_CENTER,
                        format!("{} руб.", grouped_amount(amount)),
                        FontId::new(
                            size * scale,
                            egui::FontFamily::Name("LiberationSansBold".into()),
                        ),
                        Color32::from_rgb(45, 65, 52),
                    );
                }
                if complete
                    && let Some(timer) = self.completion_timer
                    && timer > 0.0
                {
                    let text_rect = rect(0.0, 48.0, 1920.0, 56.0);
                    painter.text(
                        Pos2::new(text_rect.center().x, text_rect.center().y),
                        Align2::CENTER_CENTER,
                        format!("Приём окончен. Пациентов принято: {patient_count}"),
                        FontId::proportional(30.0 * scale),
                        Color32::WHITE,
                    );
                }
            });
    }

    fn draw_pulse(&self, painter: &Painter, meter: Rect, alpha: u8) {
        if alpha == 0 {
            return;
        }
        let scale = meter.width() / METER_WIDTH;
        let amplitude = (10.0 + 0.4 * self.displayed) * scale;
        let phase = self.beat_time / self.period();
        let origin = Pos2::new(meter.min.x + 20.0 * scale, meter.min.y + 67.0 * scale);
        let color = Color32::from_rgba_unmultiplied(54, 230, 122, alpha);
        let mut points = Vec::with_capacity(6 * WAVEFORM.len());
        // Clip the original line segments rather than resampling the peaks.
        for cycle in -1..5 {
            let start = (cycle as f32 + phase) * 49.0;
            for segment in WAVEFORM.windows(2) {
                let (a, b) = (segment[0], segment[1]);
                let x0 = start + a.0 * 49.0;
                let x1 = start + b.0 * 49.0;
                if x1 <= 0.0 || x0 >= 245.0 {
                    continue;
                }
                let point = |x: f32| {
                    let y = a.1 + (b.1 - a.1) * ((x - x0) / (x1 - x0));
                    Pos2::new(origin.x + x * scale, origin.y + y * amplitude)
                };
                if points.is_empty() {
                    points.push(point(x0.max(0.0)));
                }
                points.push(point(x1.min(245.0)));
            }
        }
        painter.add(egui::Shape::line(
            points,
            egui::Stroke::new(2.0 * scale, color),
        ));
    }
}

pub fn travel_hint(ctx: &egui::Context, text: &str, opacity: f32) {
    let screen = ctx.content_rect();
    let mut painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("travel_hint"),
    ));
    painter.set_opacity(opacity);
    let scale = (screen.width() / 1920.0).min(screen.height() / 1080.0);
    if scale <= 0.0 {
        return;
    }
    let position = screen.left_bottom() + Vec2::new(28.0, -22.0) * scale;
    let font = FontId::proportional(18.0 * scale);
    painter.text(
        position + Vec2::splat(1.0),
        Align2::LEFT_BOTTOM,
        text,
        font.clone(),
        Color32::BLACK,
    );
    painter.text(
        position,
        Align2::LEFT_BOTTOM,
        text,
        font,
        Color32::from_rgb(232, 242, 240),
    );
}

fn uv() -> Rect {
    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0))
}

fn grouped_amount(amount: u32) -> String {
    let digits = amount.to_string();
    let first_group = (digits.len() - 1) % 3 + 1;
    let mut formatted = digits[..first_group].to_owned();
    for offset in (first_group..digits.len()).step_by(3) {
        formatted.push(' ');
        formatted.push_str(&digits[offset..offset + 3]);
    }
    formatted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stress_cues_follow_the_animated_meter_and_respect_cooldown() {
        let mut hud = HudState::new(".");
        let step = |hud: &mut HudState, dt, value| hud.update(dt, value, 0, false);
        let initial = step(&mut hud, 0.1, 95);
        assert_eq!(initial.change, Some("stress/audio/stress_up.ogg"));
        assert!(!initial.alarm);
        assert_eq!(step(&mut hud, 0.1, 100).change, None);
        assert!(!step(&mut hud, 0.9, 100).alarm);
        assert!(step(&mut hud, 0.4, 100).alarm);
        assert!(!step(&mut hud, 0.6, 100).alarm);
        assert_eq!(
            step(&mut hud, 1.6, 0).change,
            Some("stress/audio/stress_down.ogg")
        );
        assert!(step(&mut hud, 1.6, 80).alarm);
        hud.reset();
        assert!(!hud.stress_revealed);
        assert!(!step(&mut hud, 1.0, 0).alarm);
    }
}
