//! GPU materials used by the dialogue workspace.
use super::ui_material::{Kind, Params, paint, tint};
use egui::{Color32, Painter, Pos2, Rect, Vec2};

pub fn canvas(painter: &Painter, rect: Rect, pan: Vec2, zoom: f32, time: f32) {
    let mut values = Params::default();
    values[2] = [pan.x, pan.y, zoom, time];
    paint(painter, rect, Kind::Canvas, values);
}

#[derive(Clone, Copy)]
pub enum Wire {
    Normal {
        selected: bool,
        highlighted: bool,
        replaced: bool,
    },
    Arrive(f32),
    Break(f32),
    Drag {
        time: f32,
        valid: bool,
    },
}

pub fn connection(painter: &Painter, a: Pos2, b: Pos2, zoom: f32, wire: Wire) {
    use crate::theme::{FOCUS, OK};
    let bend = Vec2::X * ((b.x - a.x).abs() * 0.5).max(75. * zoom);
    let (c1, c2) = (a + bend, b - bend);
    let rect = Rect::from_min_max(
        a.min(b).min(c1).min(c2).floor(),
        a.max(b).max(c1).max(c2).ceil(),
    )
    .expand(18.);
    let (color, width, motion) = match wire {
        Wire::Normal { replaced: true, .. } => (tint(FOCUS, 0.14), 1.7, [1., 0., 0., 0.]),
        Wire::Normal {
            highlighted: true, ..
        } => (tint(OK, 1.), 2.8, [1., 0., 0., 1.]),
        Wire::Normal { selected, .. } => (
            tint(FOCUS, if selected { 0.85 } else { 0.48 }),
            1.7,
            [1., 0., 0., 0.],
        ),
        Wire::Arrive(t) => (tint(FOCUS, 0.85), 1.7, [t, 0., 1., 0.]),
        Wire::Break(t) => (tint(FOCUS, 0.7), 1.7, [t, 0., 2., 0.]),
        Wire::Drag { time, valid } => (
            tint(if valid { OK } else { FOCUS }, 1.),
            1.7,
            [1., time, 3., 0.],
        ),
    };
    let pair = |a: Pos2, b: Pos2| {
        [
            a.x - rect.min.x,
            a.y - rect.min.y,
            b.x - rect.min.x,
            b.y - rect.min.y,
        ]
    };
    let mut values = Params::default();
    values[2] = [rect.width(), rect.height(), width, 0.];
    values[3] = color;
    values[4] = motion;
    values[5] = pair(a, b);
    values[6] = pair(c1, c2);
    paint(painter, rect, Kind::Connection, values);
}

pub fn card(painter: &Painter, rect: Rect, color: Color32, zoom: f32, phase: f32, removing: bool) {
    let rect = rect.expand(20.);
    let mut values = Params::default();
    values[2] = [rect.width(), rect.height(), phase, f32::from(removing)];
    values[3] = tint(color, zoom);
    paint(painter, rect, Kind::Effect, values);
}

pub enum Picker {
    Panel,
    Row { selected: bool, hover: f32 },
    Confirm,
}

pub fn picker(painter: &Painter, rect: Rect, step: Picker, phase: f32, opacity: f32) {
    let mut values = Params::default();
    let (selected, hover, mode) = match step {
        Picker::Panel => (0., 0., 0.),
        Picker::Row { selected, hover } => (f32::from(selected), hover, 1.),
        Picker::Confirm => (0., 0., 2.),
    };
    values[2] = [rect.width(), rect.height(), opacity, hover];
    values[3] = tint(crate::theme::FOCUS, 1.);
    values[4] = [phase, selected, mode, 0.];
    paint(painter, rect, Kind::Picker, values);
}
