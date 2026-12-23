use super::{Music, timeline, widgets::*};
pub(super) use crate::components::transport::line;
use crate::{
    components::transport::Control,
    theme::{FOCUS, MUTED, TEXT},
};
use egui::{Pos2, Rect, Stroke, Ui, Vec2, pos2, vec2};

impl Control {
    fn show(self, ui: &mut Ui, rect: Rect, enabled: bool, active: bool) -> bool {
        use Control::*;
        let (id, hint) = match self {
            Previous => ("music.previous", "Предыдущий трек"),
            Next => ("music.next", "Следующий трек"),
            Play => ("music.play", "Воспроизвести · Пробел"),
            Pause => ("music.play", "Пауза · Пробел"),
            Repeat => (
                "music.repeat",
                if active {
                    "Отключить повтор"
                } else {
                    "Повторять трек"
                },
            ),
            Sound => ("music.mute", "Выключить звук"),
            Mute => ("music.mute", "Включить звук"),
        };
        self.button(ui, rect, id, hint, enabled, active)
    }
}

impl Music {
    fn skip(&mut self, step: isize) {
        let Some(i) = self.selected else {
            return;
        };
        let len = self.songs.len() as isize;
        let running = self.playing() || self.player.play_on_load;
        let filter = self.query.trim().to_lowercase();
        for j in 1..=len {
            let next = (i as isize + step * j).rem_euclid(len) as usize;
            if self.songs[next].title.to_lowercase().contains(&filter) {
                self.select(next);
                self.player.play_on_load = running;
                break;
            }
        }
    }

    pub fn transport(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter_at(r);
        let compact = r.width() < 550.;
        let tiny = r.width() < 345.;
        let mid = r.center().y;
        let center = |x: f32| Pos2::new(r.left() + x, mid);
        let button = |x: f32, sz: f32| Rect::from_center_size(center(x), Vec2::splat(sz));
        let has = self.selected.is_some();
        let seconds = self.song().map_or(0., |s| s.seconds);
        let more = self.songs.len() > 1;
        let x = if tiny {
            28.
        } else if compact {
            60.
        } else {
            78.
        };
        if !tiny && Control::Previous.show(ui, button(x - 40., 32.), more, false) {
            self.skip(-1);
        }
        let play = if self.playing() || self.player.play_on_load {
            Control::Pause
        } else {
            Control::Play
        };
        if play.show(ui, button(x, if compact { 36. } else { 42. }), has, false) {
            self.play();
        }
        if !tiny && Control::Next.show(ui, button(x + 40., 32.), more, false) {
            self.skip(1);
        }
        let repeat = x + if tiny { 39. } else { 79. };
        if Control::Repeat.show(ui, button(repeat, 31.), has, self.player.repeat) {
            self.player.repeat = !self.player.repeat;
            if let Some(audio) = &self.player.preview {
                audio.repeat(self.player.repeat);
            }
        }

        let speaker = r.width() - if compact { 28. } else { 139. };
        let waveform = Rect::from_min_max(
            center(repeat + if compact { 69. } else { 91. }) - vec2(0., 16.),
            center(speaker - if compact { 68. } else { 82. }) + vec2(0., 16.),
        );
        if waveform.width() > 8. {
            let start = waveform.left() - if compact { 43. } else { 51. };
            label(
                ui,
                Rect::from_min_size(pos2(start, mid - 12.), vec2(44., 24.)),
                &clock(seconds * self.player.position as f64),
                13.,
                TEXT,
            );
            label(
                ui,
                Rect::from_min_size(
                    pos2(waveform.right() + if compact { 9. } else { 15. }, mid - 12.),
                    vec2(44., 24.),
                ),
                &clock(seconds),
                13.,
                MUTED,
            );
            if let Some(audio) = &self.player.decoded {
                timeline::peaks(&p, waveform, &audio.peaks, None, self.player.position);
                let x = waveform.left() + waveform.width() * self.player.position;
                p.vline(x, waveform.y_range(), Stroke::new(1.5_f32, FOCUS));
                let (response, seek) = slider(
                    ui,
                    waveform,
                    "music.seek",
                    "Перемотка",
                    self.player.position,
                    1. / seconds.max(1.) as f32,
                );
                if let Some(point) = response.hover_pos() {
                    let frac = ((point.x - waveform.left()) / waveform.width()).clamp(0., 1.);
                    p.vline(point.x, waveform.y_range(), Stroke::new(1.0_f32, TEXT));
                    response.clone().on_hover_text(clock(frac as f64 * seconds));
                }
                focus(ui, &response);
                if let Some(next) = seek {
                    self.replay = None;
                    self.player.seek(next);
                }
            } else {
                label(
                    ui,
                    waveform,
                    if self.player.decoding {
                        "Подготовка звука…"
                    } else {
                        "Аудио недоступно"
                    },
                    12.,
                    MUTED,
                );
            }
        }

        let sound = if self.player.level() > 0. {
            Control::Sound
        } else {
            Control::Mute
        };
        if sound.show(ui, button(speaker, 32.), true, false) {
            self.player.muted = !self.player.muted;
            if self.player.volume == 0. {
                self.player.volume = 0.6;
                self.player.muted = false;
            }
            self.player.volume_changed();
        }
        if !compact {
            let r = Rect::from_center_size(center(speaker + 69.), vec2(90., 28.));
            let (response, level) = slider(
                ui,
                r,
                "music.volume",
                "Громкость",
                self.player.level(),
                0.05,
            );
            let wheel = crate::components::number::wheel(ui, &response);
            if let Some(next) = level.or_else(|| {
                (wheel != 0).then(|| (self.player.level() + wheel as f32 * 0.05).clamp(0., 1.))
            }) {
                self.player.volume = next;
                self.player.muted = false;
                self.player.volume_changed();
            }
            line(
                &p,
                r,
                self.player.level(),
                if self.player.muted { MUTED } else { FOCUS },
            );
            focus(ui, &response);
            response.on_hover_text(format!("Громкость  {:.0} %", self.player.level() * 100.));
        }
    }
}
