//! Procedural artwork. The same title seeds the sleeve and the light field.
use super::widgets::PALETTE;
use egui::{Color32, Mesh, Painter, Rect, Stroke, pos2, vec2};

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

/// Keep the shader steady across bursts of native window moves.
/// The timeline and the audio cursor always use the real playback position.
#[derive(Default)]
pub(super) struct Motion {
    pub moved: bool,
    last: Option<f64>,
    hold_until: f64,
    phase: f64,
    bands: [f32; 3],
}

impl Motion {
    pub fn sample(
        &mut self,
        now: f64,
        playing: bool,
        position_seconds: f64,
        energy: [f32; 3],
    ) -> (f32, [f32; 3]) {
        if std::mem::take(&mut self.moved) {
            self.hold_until = now + 0.08;
        }
        if let Some(last) = self.last.replace(now) {
            if playing {
                // Never catch up a long gap in one frame, even after a modal drag.
                let dt = (now - last.max(self.hold_until)).clamp(0., 1. / 30.);
                self.phase += dt;
                // Faster attack on high notes, softer release between beats.
                for ((band, target), attack) in
                    self.bands.iter_mut().zip(energy).zip([0.065, 0.055, 0.03])
                {
                    let tau = if target > *band { attack } else { 0.14 };
                    let mix = (1. - (-dt / tau).exp()) as f32;
                    *band += (target - *band) * mix;
                }
            }
        } else {
            self.phase = position_seconds;
            self.bands = energy;
        }
        (self.phase as f32, self.bands)
    }
}
