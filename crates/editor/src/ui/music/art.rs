//! Procedural artwork. The same title seeds the sleeve and the light field.
//! Geometry is batched into a single egui mesh, independent of the audio thread.
use super::widgets::PALETTE;
use egui::{Color32, Mesh, Painter, Rect, Shape, Stroke, pos2, vec2};

pub fn seed(title: &str) -> u32 {
    title
        .bytes()
        .fold(17u32, |a, c| a.wrapping_mul(31).wrapping_add(u32::from(c)))
}

fn random(s: &mut u32) -> f32 {
    *s = s.wrapping_mul(1664525).wrapping_add(1013904223);
    (*s >> 8) as f32 / 16777216.
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let c = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(c(a.r(), b.r()), c(a.g(), b.g()), c(a.b(), b.b()))
}

fn light(c: Color32, amount: f32) -> Color32 {
    let f = |x: u8| (x as f32 * amount) as u8;
    Color32::from_rgba_premultiplied(f(c.r()), f(c.g()), f(c.b()), 0)
}

pub fn sleeve(p: &Painter, r: Rect, mut s: u32) {
    let c = PALETTE[s as usize % PALETTE.len()];
    let dusk = blend(c, PALETTE[((s / 11) as usize + 3) % PALETTE.len()], 0.68);
    let base = Color32::from_rgb(16, 18, 30);
    let w = r.width();
    let h = r.height();
    let p = p.with_clip_rect(r);
    p.rect_filled(r, 5., blend(base, dusk, 0.22));
    let sun = pos2(
        r.left() + w * (0.24 + random(&mut s) * 0.53),
        r.top() + h * (0.24 + random(&mut s) * 0.28),
    );
    let radius = w * (0.10 + random(&mut s) * 0.145);
    for j in 1..=7 {
        p.circle_filled(sun, radius * (1. + 0.24 * j as f32), light(c, 0.043));
    }
    p.circle_filled(sun, radius, blend(c, Color32::WHITE, 0.32));
    for _ in 0..17 {
        let center = r.min
            + vec2(
                w * (0.1 + random(&mut s) * 0.8),
                h * (0.09 + random(&mut s) * 0.55),
            );
        p.circle_filled(center, 0.6, light(c, random(&mut s)));
    }
    let mut m = Mesh::default();
    for j in 0..4 {
        let phase = random(&mut s) * 6.;
        let col = blend(base, c, [0.67, 0.41, 0.25, 0.09][j]);
        for i in 0..=36 {
            let x = i as f32 / 36.;
            let y = 0.5
                + j as f32 * 0.11
                + (x * 6. + phase).sin() * 0.112
                + (x * 12. + phase).cos() * 0.044
                + random(&mut s) * 0.02;
            let top = r.min + vec2(x * w, y * h);
            let b = m.vertices.len() as u32;
            m.colored_vertex(top, col);
            m.colored_vertex(pos2(top.x, r.bottom() - 0.6), base);
            if i > 0 {
                quad(&mut m, b - 2, 2);
            }
        }
    }
    p.add(m);
    p.rect_stroke(
        r,
        5.,
        Stroke::new(1.0_f32, Color32::from_white_alpha(26)),
        egui::StrokeKind::Inside,
    );
}

// Two horizontally adjacent columns, each with 'stride' vertices.
fn quad(m: &mut Mesh, b: u32, stride: u32) {
    let c = b + stride;
    m.indices.extend_from_slice(&[b, b + 1, c, c, c + 1, b + 1]);
}

const HUES: [Color32; 6] = [
    Color32::from_rgb(128, 126, 234),
    Color32::from_rgb(112, 207, 255),
    Color32::from_rgb(124, 141, 255),
    Color32::from_rgb(206, 135, 244),
    Color32::from_rgb(255, 160, 155),
    Color32::from_rgb(255, 207, 132),
];

fn spectrum(x: f32) -> Color32 {
    let x = x.clamp(0., 1.) * 5.;
    let i = (x as usize).min(4);
    blend(HUES[i], HUES[i + 1], x - i as f32)
}

pub struct Field {
    pub seed: u32,
    /// Stable while paused, advances with the transport or the creation animation.
    pub time: f32,
    pub energy: [f32; 3],
    pub reveal: Option<f32>,
}

impl Field {
    pub fn paint(&self, p: &Painter, r: Rect) {
        if r.width() < 8. || r.height() < 18. {
            return;
        }
        let p = p.with_clip_rect(r);
        let mut s = self.seed;
        let phase = random(&mut s) * std::f32::consts::TAU;
        let t = self.time * 0.65;
        let steps = (r.width() * 0.38).clamp(96., 600.) as usize;
        let mut mesh = Mesh::default();
        let h = r.height();
        let base = r.center().y;
        let edge = self.reveal.unwrap_or(1.2);
        let [lo, mid, hi] = self.energy;
        let power = 1. + lo * 0.21 + mid * 0.09;
        let at = |x: f32| r.left() + r.width() * x;

        // Each strand follows the same wavefront with a small time delay. The
        // bass drives the broad waves, mids the folds and treble the sparks.
        let coord = |x: f32, u: f32, layer: usize| {
            let k = layer as f32;
            let scroll = phase * 0.39 + t * 0.73;
            let a = x * 13.7 - scroll + u * 2.3 + k * 2.25;
            let b = x * 23.1 + scroll * 0.64 - u * 1.7 + phase + k * 1.45;
            let wave = a.sin() * 0.56
                + b.sin() * 0.28
                + (x * 31. + t + phase + u * 4.2 + mid * 0.24).cos() * 0.135;
            let swell = (x * 9.7 + phase * 0.88 + t * 0.3 + u - k * 1.1).cos() * 0.23 + 0.76;
            let spread = (x * std::f32::consts::PI).sin().max(0.).sqrt();
            base + h
                * ((0.034 + 0.32 * spread * swell) * wave * power
                    + (u - 0.5) * (0.13 + 0.12 * spread)
                    + 0.022 * k)
        };
        let brightness = |x: f32| {
            let side = (x * (1. - x) * 4.).max(0.).sqrt();
            let build = ((edge - x) * 16. + 0.5).clamp(0., 1.);
            (0.2 + side * 0.8) * (0.18 + 0.82 * build)
        };

        for layer in (0..3).rev() {
            // Broad radiance, fading to full transparency at each side.
            let halo = [
                (-0.42, 0.),
                (-0.19, 0.03),
                (-0.055, 0.112),
                (0., 0.21),
                (0.055, 0.11),
                (0.19, 0.03),
                (0.42, 0.),
            ];
            for i in 0..=steps {
                let x = i as f32 / steps as f32;
                let y = coord(x, 0.38, layer);
                let c = spectrum(x + layer as f32 * 0.045);
                let b = mesh.vertices.len() as u32;
                for (j, (offset, weight)) in halo.iter().enumerate() {
                    mesh.colored_vertex(
                        pos2(at(x), y + offset * h),
                        light(c, weight * brightness(x) * 1.45),
                    );
                    if i > 0 && j > 0 {
                        quad(
                            &mut mesh,
                            b + j as u32 - 1 - halo.len() as u32,
                            halo.len() as u32,
                        );
                    }
                }
            }
            let lines = if h < 88. { 10 } else { 19 };
            for j in 0..lines {
                let u = j as f32 / (lines - 1) as f32;
                let rim = j == 0 || j == lines - 1;
                let gain = if rim { 1.22 } else { 0.47 - u * 0.24 };
                let width = if rim { 1.3 } else { 0.84 };
                let strength = [1., 0.88, 0.72][layer];
                let mut previous = coord(0., u, layer);
                for i in 0..=steps {
                    let x = i as f32 / steps as f32;
                    let y = coord(x, u, layer);
                    let normal = (1. + ((previous - y) * steps as f32 / r.width()).powi(2)).sqrt();
                    let half = width * normal * 0.6;
                    let b = mesh.vertices.len() as u32;
                    let c = spectrum(x + 0.07 * (layer as f32 - u));
                    let color = light(c, gain * strength * brightness(x));
                    for (offset, col) in [
                        (-1.65, Color32::TRANSPARENT),
                        (0., color),
                        (1.65, Color32::TRANSPARENT),
                    ] {
                        mesh.colored_vertex(pos2(at(x), y + offset * half), col);
                    }
                    if i > 0 {
                        quad(&mut mesh, b - 3, 3);
                        quad(&mut mesh, b - 2, 3);
                    }
                    previous = y;
                }
            }
        }
        p.add(Shape::mesh(mesh));
        for _ in 0..(r.width() * 0.45) as usize {
            let x = random(&mut s);
            let y = random(&mut s);
            let rate = random(&mut s);
            let twinkle = (rate * 43. + t * (1. + rate)).sin() * 0.25 + 0.69;
            let dist = (y - 0.5) * 2.;
            let pull = (1. - (x - edge).abs() * 14.).max(0.);
            let point = pos2(
                at(x),
                coord(x, rate, 0)
                    + h * dist * dist.abs() * 0.41
                    + (t * 0.35 + rate * 79.).sin() * 3.,
            );
            let c = spectrum(x);
            let glow = twinkle * brightness(x) * (0.39 + hi * 0.45 + rate * 0.65 + pull);
            let size = 0.43 + rate * rate * 0.82 + pull;
            if rate > 0.92 {
                p.circle_filled(point, size * 3., light(c, glow * 0.11));
            }
            p.circle_filled(point, size, light(c, glow));
        }
        if self.reveal.is_some() {
            let point = pos2(at(edge), coord(edge, 0., 0));
            for (rad, a) in [(28., 0.035), (16., 0.09), (9., 0.2), (5., 0.6), (2., 1.)] {
                p.circle_filled(point, rad, light(spectrum(edge), a));
            }
        }
    }
}
