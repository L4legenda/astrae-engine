//! The seven UI materials used by the image workspace. Inputs are logical
//! screen coordinates and display colours. The shaders work in linear light.
use crate::{
    effects::ui_material::{Kind, Params, paint, tint},
    theme,
};
use egui::{Color32, Painter, Pos2, Rect};

fn density(p: &Painter) -> f32 {
    p.ctx().pixels_per_point()
}
fn now(p: &Painter) -> f32 {
    p.ctx().input(|i| i.time as f32)
}

pub fn brush(p: &Painter, rect: Rect, part: u8, hover: f32) {
    let mut values = Params::default();
    let color = match part {
        1 => Color32::from_rgb(143, 145, 150),
        2 => Color32::from_rgb(74, 74, 79),
        _ => theme::CHROME,
    };
    values[2] = [part as f32, hover, density(p), 1.];
    values[3] = tint(color, 1.);
    paint(p, rect, Kind::BrushRail, values);
}

pub fn timeline(p: &Painter, rect: Rect, film: bool, playing: f32, travel: f32) {
    let mut values = Params::default();
    values[2] = [f32::from(film), now(p), density(p), 1.];
    values[3] = tint(theme::FOCUS, 1.);
    values[4] = [playing, travel, 0., 0.];
    values[6][0] = if film { 10. } else { 16. };
    paint(p, rect, Kind::Film, values);
}

pub fn gradient(p: &Painter, rect: Rect, ends: [Pos2; 2], colors: [Color32; 2], radial: bool) {
    let mut values = Params::default();
    let [start, end] = ends.map(|pt| pt - rect.min);
    values[2] = [start.x, start.y, end.x, end.y];
    values[3] = [density(p), 1., now(p), f32::from(radial)];
    for (i, color) in colors.into_iter().enumerate() {
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        values[i + 4] = tint(Color32::from_rgb(r, g, b), a as f32 / 255.);
    }
    paint(p, rect, Kind::Gradient, values);
}

pub enum DropEffect {
    Hold(f32),
    Bead {
        scale: egui::Vec2,
        angle: f32,
        opacity: f32,
    },
    Target,
    Splash(f32),
}

pub fn color_drop(p: &Painter, pt: Pos2, effect: DropEffect, color: Color32, valid: bool) {
    let mut values = Params::default();
    let (side, part, age, reveal) = match effect {
        DropEffect::Hold(progress) => (72., 0., 0., progress),
        DropEffect::Bead {
            scale,
            angle,
            opacity,
        } => {
            let (sin, cos) = angle.sin_cos();
            values[4] = [cos, sin, scale.x.recip(), scale.y.recip()];
            (80., 1., 0., opacity)
        }
        DropEffect::Target => (24., 2., 0., 1.),
        DropEffect::Splash(age) => (184., 3., age, 1.),
    };
    values[2] = [part, age, reveal, f32::from(valid)];
    values[3] = tint(color, density(p));
    paint(
        p,
        Rect::from_center_size(pt, egui::Vec2::splat(side)),
        Kind::Drop,
        values,
    );
}

pub fn layer(p: &Painter, rect: Rect, part: u8, start: f64) {
    let mut values = Params::default();
    let (age, speed) = p.ctx().input(|i| {
        (
            (i.time - start) as f32,
            (i.pointer.velocity().length() / 1200.).min(1.),
        )
    });
    values[2] = [age, 1., speed, density(p)];
    values[3] = tint(theme::FOCUS, part as f32);
    values[6][0] = if part == 3 { 1. } else { 6. };
    paint(p, rect, Kind::LayerDrag, values);
}

pub fn flyout(p: &Painter, rect: Rect, reveal: f32, slot: egui::layers::ShapeIdx) {
    let mut values = Params::default();
    values[2] = [reveal, 1., density(p), 0.];
    values[3] = tint(theme::PANEL, 1.);
    values[4] = tint(theme::FOCUS, 1.);
    values[6][0] = 9.;
    crate::effects::ui_material::paint_at(p, rect, Kind::Flyout, values, Some(slot));
}

pub fn parameter(
    p: &Painter,
    rect: Rect,
    current: f32,
    neutral: f32,
    spectrum: bool,
    colors: Option<[Color32; 2]>,
) {
    let mut values = Params::default();
    values[2] = [
        current,
        neutral,
        if spectrum {
            2.
        } else {
            f32::from(colors.is_some())
        },
        density(p),
    ];
    if let Some([a, b]) = colors {
        values[3] = tint(a, 1.);
        values[4] = tint(b, 1.);
    }
    paint(p, rect, Kind::Parameter, values);
}
