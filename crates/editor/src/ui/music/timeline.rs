use super::{instrument, library::Decoded, widgets::*};
use crate::{
    components::region,
    mcp::inspect,
    theme::{CHROME, EDGE, FOCUS, MUTED, PANEL, TEXT, WELL},
};
use astrae_music::{Instrument, Score, Track};
use egui::{
    Align2, Color32, FontId, Painter, Rect, ScrollArea, Sense, Shape, Stroke, Ui, pos2,
    scroll_area::ScrollSource, vec2,
};

pub struct Timeline<'a> {
    pub score: Option<&'a Score>,
    pub audio: Option<&'a Decoded>,
    pub seconds: f64,
    pub position: f32,
    pub playing: bool,
    pub seekable: bool,
    /// Number of complete parts plus the fraction of the active part.
    pub parts: Option<f32>,
}

impl Timeline<'_> {
    pub fn show(&self, ui: &mut Ui, r: Rect) -> Option<f32> {
        if r.height() < 42. || r.width() < 112. {
            return None;
        }
        let p = ui.painter_at(r);
        let ruler = if r.height() < 145. { 22. } else { 28. };
        let left = if r.width() > 660. {
            156.
        } else if r.width() > 415. {
            119.
        } else {
            89.
        };
        let grid = area(r, left, 0., r.width() - left - 18., r.height());
        let rows = area(r, 0., ruler, r.width(), r.height() - ruler);
        let lanes = self.score.map_or(2, |s| s.tracks.len()).max(1);
        p.rect_filled(r, 0., PANEL);
        p.rect_filled(area(r, 0., 0., r.width(), ruler), 0., CHROME);
        p.hline(r.x_range(), r.top(), Stroke::new(1.0_f32, EDGE));
        let legend = if self.score.is_some() {
            "Партии"
        } else {
            "Каналы"
        };
        label(ui, area(r, 16., 0., left - 22., ruler), legend, 12., MUTED);
        let bars = self.score.map_or(8, |s| s.bars as usize);
        let mut interval = 1;
        while grid.width() * (interval as f32) / (bars as f32) < 66. {
            interval *= 2;
        }
        for n in (0..bars).step_by(interval) {
            let frac = n as f32 / bars as f32;
            let x = grid.left() + frac * grid.width();
            let tick = self.seconds * n as f64 / bars as f64;
            p.text(
                pos2(x + 5., r.top() + ruler * 0.47),
                Align2::LEFT_CENTER,
                clock(tick),
                FontId::proportional(11.5),
                MUTED,
            );
            p.vline(
                x,
                r.top() + ruler - 7. ..=rows.top(),
                Stroke::new(1.0_f32, EDGE),
            );
        }
        let small = if r.height() < 190. { 26. } else { 32. };
        let row = (rows.height() / lanes as f32).max(small);
        let mut region = region::top_down(ui, "arrangement", rows);
        region.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .id_salt("lanes")
            .auto_shrink([false, false])
            .scroll_source(ScrollSource::MOUSE_WHEEL);
        if let Some(parts) = self.parts
            && row * lanes as f32 > rows.height()
        {
            let top = ((parts.floor() + 1.) * row - rows.height()).max(0.);
            scroll = scroll.vertical_scroll_offset(top);
        }
        scroll.show_rows(&mut region, row, lanes, |ui, range| {
            for index in range {
                let (_, row_rect) = ui.allocate_space(vec2(ui.available_width(), row));
                let lane = Rect::from_x_y_ranges(grid.x_range(), row_rect.y_range());
                let color = PALETTE[index % PALETTE.len()];
                let fraction = self.parts.map_or(1., |n| (n - index as f32).clamp(0., 1.));
                let drawing = self.parts.is_some() && fraction > 0. && fraction < 1.;
                let painter = ui.painter_at(row_rect);
                painter.rect_filled(row_rect, 0., if index % 2 == 0 { PANEL } else { WELL });
                painter.rect_filled(
                    lane,
                    0.,
                    color.gamma_multiply(if drawing { 0.105 } else { 0.036 }),
                );
                painter.hline(row_rect.x_range(), lane.top(), Stroke::new(1.0_f32, EDGE));
                let skip = (interval / 4).max(1);
                for bar in (0..=bars).step_by(skip) {
                    let x = lane.left() + lane.width() * bar as f32 / bars as f32;
                    let alpha = if bar % interval == 0 { 26 } else { 12 };
                    painter.vline(
                        x,
                        lane.y_range(),
                        Stroke::new(1.0_f32, Color32::from_white_alpha(alpha)),
                    );
                }
                let name = area(row_rect, 0., 0., left - 2., row);
                let offset = if left >= 100. { 44. } else { 12. };
                let track = self.score.and_then(|s| s.tracks.get(index));
                let title = match track {
                    Some(track) => instrument(track.instrument),
                    None if index == 0 => "Левый",
                    None => "Правый",
                };
                let c = if fraction == 0. { MUTED } else { color };
                if offset > 20. {
                    let icon = Rect::from_center_size(
                        pos2(name.left() + 25., name.center().y),
                        vec2(19., 18.),
                    );
                    glyph(&painter, icon, c, track.map(|t| t.instrument));
                } else {
                    painter.rect_filled(area(name, 4., row * 0.3, 2., row * 0.4), 1., c);
                }
                label(
                    ui,
                    area(name, offset, 0., name.width() - offset - 5., row),
                    title,
                    13.,
                    if drawing { c } else { TEXT },
                );
                let tip = ui.interact(
                    name,
                    ui.scope_id().with(("music.lane", index)),
                    Sense::hover(),
                );
                inspect::response(ui, format!("music.lane.{index}"), "track", &tip);
                if let (Some(score), Some(track)) = (self.score, track) {
                    tip.on_hover_text(format!(
                        "{} · {}",
                        title,
                        plural(track.notes.len(), ["нота", "ноты", "нот"])
                    ));
                    notes(
                        &painter,
                        lane,
                        score,
                        track,
                        color,
                        fraction,
                        self.playing.then_some(self.position),
                    );
                } else if let Some(audio) = self.audio {
                    peaks(
                        &painter,
                        lane.shrink2(vec2(0., 5.)),
                        &audio.peaks,
                        Some(index),
                        self.position,
                    );
                }
            }
        });
        if !self.seekable {
            return None;
        }
        let (response, seek) = slider(
            ui,
            grid,
            "music.timeline",
            "Позиция на шкале",
            self.position,
            1. / self.seconds.max(1.) as f32,
        );
        let x = grid.left() + grid.width() * seek.unwrap_or(self.position);
        if response.hovered()
            && let Some(pointer) = response.hover_pos()
        {
            let frac = ((pointer.x - grid.left()) / grid.width()).clamp(0., 1.);
            p.vline(
                pointer.x,
                grid.y_range(),
                Stroke::new(1.0_f32, Color32::from_white_alpha(95)),
            );
            response
                .clone()
                .on_hover_text(clock(self.seconds * frac as f64));
        }
        p.vline(x, rows.y_range(), Stroke::new(1.4_f32, FOCUS));
        p.add(Shape::convex_polygon(
            vec![
                pos2(x - 5., rows.top() - 5.),
                pos2(x + 5., rows.top() - 5.),
                pos2(x, rows.top() + 3.),
            ],
            FOCUS,
            Stroke::NONE,
        ));
        focus(ui, &response);
        seek
    }
}

fn glyph(p: &Painter, r: Rect, c: Color32, inst: Option<Instrument>) {
    let stroke = Stroke::new(1.55_f32, c);
    let center = r.center();
    match inst {
        Some(Instrument::Piano) => {
            let keys = r.shrink2(vec2(0., 2.));
            p.rect_stroke(keys, 2., stroke, egui::StrokeKind::Inside);
            for i in -1..=1 {
                let x = center.x + i as f32 * 4.4;
                p.vline(x, keys.y_range(), Stroke::new(1.0_f32, c));
                if i != 0 {
                    p.vline(x, keys.top()..=keys.center().y, Stroke::new(3.0_f32, c));
                }
            }
        }
        Some(Instrument::Pad | Instrument::Strings | Instrument::Air) => {
            for i in [-4., 0., 4.] {
                p.add(Shape::line(
                    (0..=12)
                        .map(|j| {
                            let x = j as f32 / 12.;
                            pos2(
                                r.left() + x * r.width(),
                                center.y + i - (x * std::f32::consts::TAU).sin() * 1.85,
                            )
                        })
                        .collect(),
                    stroke,
                ));
            }
        }
        Some(
            Instrument::Kick
            | Instrument::Hat
            | Instrument::Snare
            | Instrument::Metal
            | Instrument::Bell,
        ) => {
            p.circle_stroke(center, 7., stroke);
            p.circle_filled(center, 2.5, c);
        }
        _ => {
            for (i, v) in [2., 5., 8., 4., 2.].into_iter().enumerate() {
                p.vline(
                    center.x - 8. + i as f32 * 4.,
                    center.y - v..=center.y + v,
                    stroke,
                );
            }
        }
    }
}

fn notes(
    p: &Painter,
    lane: Rect,
    score: &Score,
    t: &Track,
    color: Color32,
    progress: f32,
    playing: Option<f32>,
) {
    let p = p.with_clip_rect(lane);
    let span = t.repeat.unwrap_or(score.beats());
    let copies = (score.beats() / span).ceil() as usize;
    let lit = progress * (copies * t.notes.len()) as f32;
    let (min, max) = t.notes.iter().fold((127u8, 0u8), |(lo, hi), n| {
        (lo.min(n.pitch), hi.max(n.pitch))
    });
    let range = f32::from(max - min).max(5.);
    let center = (f32::from(max) + f32::from(min)) * 0.5;
    let scale = lane.width() / score.beats() as f32;
    let thickness = (lane.height() * 0.11).clamp(2.4, 5.);
    for j in 0..copies {
        for (k, n) in t.notes.iter().enumerate() {
            let at = n.at + j as f64 * span;
            if at >= score.beats() {
                continue;
            }
            let y = lane.center().y
                - (f32::from(n.pitch) - center) / range * (lane.height() - 16.).min(68.);
            let order = (j * t.notes.len() + k) as f32;
            let seen = (lit - order).clamp(0., 1.);
            let paint = |start: f64, end: f64| {
                let x = lane.left() + start as f32 * scale;
                let width = ((end - start) as f32 * scale - 1.6).max(2.);
                let rect =
                    Rect::from_min_size(pos2(x, y - thickness * 0.5), vec2(width, thickness));
                if seen < 1. {
                    p.rect_filled(rect, 2., color.gamma_multiply(0.14));
                }
                if seen <= 0. {
                    return;
                }
                let active = playing.is_some_and(|f| {
                    let beat = f as f64 * score.beats();
                    beat >= start && beat < end
                });
                let note = rect.with_max_x(x + width * seen);
                let glow = active || seen < 1.;
                if glow {
                    p.rect_filled(note.expand(2.), 3., color.gamma_multiply(0.19));
                }
                p.rect_filled(
                    note,
                    2.,
                    if glow {
                        color
                    } else {
                        color.gamma_multiply(0.53 + n.velocity * 0.44)
                    },
                );
                if seen < 1. {
                    p.circle_filled(note.right_center(), 2.7, Color32::WHITE);
                }
            };
            paint(at, (at + n.beats).min(score.beats()));
            if score.looping && at + n.beats > score.beats() {
                paint(0., at + n.beats - score.beats());
            }
        }
    }
}

/// Downsample by peak instead of skipping transient sounds between pixels.
pub fn peaks(p: &Painter, r: Rect, data: &[[f32; 2]], channel: Option<usize>, position: f32) {
    if data.is_empty() || !r.is_positive() {
        return;
    }
    let count = (r.width() / if channel.is_some() { 2. } else { 3. }).max(1.) as usize;
    let dx = r.width() / count as f32;
    for i in 0..count {
        let start = i * data.len() / count;
        let end = ((i + 1) * data.len() / count).max(start + 1);
        let v = data[start..end]
            .iter()
            .map(|v| channel.map_or(v[0].max(v[1]), |j| v[j]))
            .fold(0f32, f32::max);
        let half = (r.height() * 0.48 * v.sqrt()).max(1.);
        let frac = (i as f32 + 0.5) / count as f32;
        let x = r.left() + frac * r.width();
        let c = if let Some(j) = channel {
            PALETTE[j].gamma_multiply(if frac < position { 1. } else { 0.64 })
        } else if frac <= position {
            FOCUS
        } else {
            Color32::from_rgb(97, 102, 121)
        };
        p.rect_filled(
            Rect::from_center_size(pos2(x, r.center().y), vec2((dx - 1.).max(1.), half * 2.)),
            1.,
            c,
        );
    }
}
