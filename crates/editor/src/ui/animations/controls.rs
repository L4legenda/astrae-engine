use super::{AnimationTarget, Player, picker};
use crate::{
    components::{
        button::Button,
        icon,
        transport::{self, Control},
    },
    mcp::inspect,
    theme::{DISABLED_TEXT, EDGE, ERROR, FOCUS, Icon, MUTED, TEXT},
};
use egui::{Align2, FontId, Rect, Stroke, Ui, Vec2, pos2, vec2};

pub(super) fn seconds(t: f32) -> String {
    format!("{t:.2}").replace('.', ",")
}

impl Player {
    pub(super) fn transport(&mut self, ui: &mut Ui, r: Rect, target: &AnimationTarget, now: f64) {
        let button = |x: f32, size: f32| {
            Rect::from_center_size(r.left_center() + vec2(x, 0.), Vec2::splat(size))
        };
        let count = target.clips.len();
        if Control::Previous.button(
            ui,
            button(14., 28.),
            "animation.previous",
            "Предыдущая анимация",
            count > 1,
            false,
        ) {
            self.start(target, (self.clip + count - 1) % count, now);
        }
        let (play, label) = if self.last_tick.is_some() {
            (Control::Pause, "Пауза · Пробел")
        } else if target.clips[self.clip].duration == 0. {
            (Control::Play, "Показать позу · Пробел")
        } else {
            (Control::Play, "Воспроизвести · Пробел")
        };
        if play.button(ui, button(50., 34.), "animation.play", label, true, false) {
            self.toggle(target.clips[self.clip].duration, now);
        }
        let stop = button(86., 30.);
        if self.active {
            let response = Button::icon_only(Icon::Stop, "Остановить и вернуть исходную позу")
                .tint(ERROR)
                .show_at(ui, stop, "animation.stop");
            inspect::response(ui, "animation.stop", "button", &response);
            if response.clicked() {
                self.stop();
            }
        } else {
            icon::paint(ui, Icon::Stop, DISABLED_TEXT, stop.center(), 16.);
        }
        if Control::Next.button(
            ui,
            button(119., 28.),
            "animation.next",
            "Следующая анимация",
            count > 1,
            false,
        ) {
            self.start(target, (self.clip + 1) % count, now);
        }
        let hint = if self.repeat {
            "Отключить повтор"
        } else {
            "Повторять анимацию"
        };
        let duration = target.clips[self.clip].duration;
        if Control::Repeat.button(
            ui,
            button(159., 30.),
            "animation.repeat",
            hint,
            duration > 0.,
            self.repeat,
        ) {
            self.repeat = !self.repeat;
        }
        let speed = Rect::from_center_size(r.left_center() + vec2(221., 0.), vec2(72., 30.));
        picker::speed(ui, speed, &mut self.speed);
        let caption = if duration > 0. {
            format!("{} / {} с", seconds(self.time), seconds(duration))
        } else {
            "Поза".to_owned()
        };
        ui.painter_at(r.with_min_x(speed.right() + 4.)).text(
            r.right_center(),
            Align2::RIGHT_CENTER,
            caption,
            FontId::proportional(13.),
            if self.active { TEXT } else { MUTED },
        );
    }

    pub(super) fn timeline(&mut self, ui: &mut Ui, r: Rect, duration: f32) {
        if !r.is_positive() {
            return;
        }
        let p = ui.painter_at(r.expand(6.));
        if duration <= 0. {
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                "Один кадр",
                FontId::proportional(12.),
                MUTED,
            );
            return;
        }
        let (input, next) = transport::slider(
            ui,
            r,
            "animation.seek",
            "Позиция анимации",
            self.time / duration,
            1. / (duration * 30.).max(1.),
        );
        if let Some(fraction) = next {
            self.seek(duration * fraction);
        }
        let y = if r.height() >= 35. {
            r.bottom() - 9.
        } else {
            r.center().y
        };
        if r.height() >= 35. {
            // Label human-friendly intervals (1, 2, 5 × powers of ten).
            let ideal = duration * 70. / r.width();
            let unit = 10_f32.powf(ideal.log10().floor());
            let step = [1., 2., 5., 10.]
                .into_iter()
                .find(|&n| n * unit >= ideal)
                .unwrap_or(10.)
                * unit;
            let ticks = (duration / step * 5.).floor().min(r.width()) as usize;
            for tick in 0..=ticks {
                let t = tick as f32 * step / 5.;
                let x = r.left() + (t / duration) * r.width();
                let major = tick % 5 == 0;
                p.vline(
                    x,
                    (y - if major { 16. } else { 10. })..=y - 5.,
                    Stroke::new(1., if major { MUTED } else { EDGE }),
                );
                if major {
                    let align = if tick == 0 {
                        Align2::LEFT_BOTTOM
                    } else if x > r.right() - 26. {
                        Align2::RIGHT_BOTTOM
                    } else {
                        Align2::CENTER_BOTTOM
                    };
                    let label = format!("{t:.3}")
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .replace('.', ",");
                    p.text(
                        pos2(x, y - 17.),
                        align,
                        label,
                        FontId::proportional(11.),
                        MUTED,
                    );
                }
            }
        }
        let track = Rect::from_center_size(pos2(r.center().x, y), vec2(r.width(), 6.));
        transport::line(&p, track, self.time / duration, FOCUS);
        if let Some(pos) = input.hover_pos() {
            p.vline(pos.x, r.y_range(), Stroke::new(1., TEXT));
            let hover = ((pos.x - r.left()) / r.width()).clamp(0., 1.) * duration;
            input.clone().on_hover_text(format!("{} с", seconds(hover)));
        }
        transport::focus(ui, &input);
    }
}
