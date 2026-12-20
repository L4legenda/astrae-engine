use super::{Music, timeline, widgets::*};
use crate::theme::{self, DISABLED_TEXT, EDGE, FOCUS, HOVER, MUTED, TEXT, WELL};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2, pos2, vec2};

enum Control {
    Previous,
    Next,
    Play,
    Pause,
    Repeat,
    Sound,
    Mute,
}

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
        let r = hit(ui, rect, id, hint, enabled).on_hover_text(hint);
        let p = ui.painter_at(rect);
        let c = rect.center();
        let hover = enabled && r.hovered();
        let main = matches!(self, Play | Pause);
        if main {
            let fill = if !enabled {
                EDGE
            } else if hover {
                Color32::from_rgb(254, 222, 166)
            } else {
                FOCUS
            };
            p.circle_filled(c, rect.width() * 0.48, fill);
        } else if hover || active {
            p.rect_filled(rect, 6., if hover { HOVER } else { theme::ACTIVE });
        }
        let fg = if !enabled {
            DISABLED_TEXT
        } else if main {
            WELL
        } else if active {
            FOCUS
        } else if hover {
            Color32::WHITE
        } else {
            TEXT
        };
        let stroke = Stroke::new(1.65_f32, fg);
        let polygon = |points: &[(f32, f32)]| {
            p.add(Shape::convex_polygon(
                points.iter().map(|&(x, y)| c + vec2(x, y)).collect(),
                fg,
                Stroke::NONE,
            ));
        };
        match self {
            Play => polygon(&[(-4.5, -7.5), (8., 0.), (-4.5, 7.5)]),
            Pause => {
                for dx in [-4., 4.] {
                    p.rect_filled(
                        Rect::from_center_size(c + vec2(dx, 0.), vec2(4., 14.)),
                        1.,
                        fg,
                    );
                }
            }
            Previous | Next => {
                let d = if matches!(self, Previous) { -1. } else { 1. };
                polygon(&[(-d * 5.7, -6.), (d * 4., 0.), (-d * 5.7, 6.)]);
                p.vline(
                    c.x + d * 5.5,
                    c.y - 6. ..=c.y + 6.,
                    Stroke::new(2.0_f32, fg),
                );
            }
            Repeat => {
                for d in [1., -1.] {
                    let points = [(-8., -0.3), (-8., -3.), (-6., -5.), (6., -5.)];
                    p.add(Shape::line(
                        points.map(|(x, y)| c + vec2(x * d, y * d)).to_vec(),
                        stroke,
                    ));
                    polygon(&[(4. * d, -8.5 * d), (8.5 * d, -5. * d), (4. * d, -1.5 * d)]);
                }
            }
            Sound | Mute => {
                polygon(&[
                    (-8., -3.),
                    (-5., -3.),
                    (-0.7, -7.),
                    (-0.7, 7.),
                    (-5., 3.),
                    (-8., 3.),
                ]);
                if matches!(self, Mute) {
                    for d in [-3., 3.] {
                        p.line_segment([c + vec2(3., d), c + vec2(9., -d)], stroke);
                    }
                } else {
                    for radius in [5., 9.] {
                        p.add(Shape::line(
                            (0..=8)
                                .map(|i| {
                                    let a = (i as f32 - 4.) * 0.188;
                                    c + vec2(a.cos() * radius - 1., a.sin() * radius)
                                })
                                .collect(),
                            stroke,
                        ));
                    }
                }
            }
        }
        focus(ui, &r);
        enabled && r.clicked()
    }
}

pub fn line(p: &Painter, r: Rect, value: f32, accent: Color32) {
    let x = r.left() + r.width() * value;
    p.rect_filled(
        Rect::from_center_size(r.center(), vec2(r.width(), 4.)),
        2.,
        Color32::from_rgb(58, 59, 69),
    );
    p.rect_filled(
        Rect::from_center_size(
            pos2((r.left() + x) * 0.5, r.center().y),
            vec2(x - r.left(), 4.),
        ),
        2.,
        accent,
    );
    p.circle_filled(pos2(x, r.center().y), 4.8, accent);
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
