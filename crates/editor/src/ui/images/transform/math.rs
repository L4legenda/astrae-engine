//! Handles and constrained transforms shared with the bevy-editor image tools.
use glam::Vec2;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum TransformMode {
    #[default]
    Free,
    Scale,
    Rotate,
    Skew,
    Distort,
    Perspective,
}
pub fn frame_quad(frame: [f32; 4]) -> [Vec2; 4] {
    [
        Vec2::new(frame[0], frame[1]),
        Vec2::new(frame[2], frame[1]),
        Vec2::new(frame[2], frame[3]),
        Vec2::new(frame[0], frame[3]),
    ]
}
pub fn handles(quad: [Vec2; 4], scale: f32) -> [Vec2; 9] {
    let top = (quad[0] + quad[1]) * 0.5;
    let outward = (top - (quad[2] + quad[3]) * 0.5).normalize_or_zero();
    [
        quad[0],
        top,
        quad[1],
        (quad[1] + quad[2]) * 0.5,
        quad[2],
        (quad[2] + quad[3]) * 0.5,
        quad[3],
        (quad[3] + quad[0]) * 0.5,
        top + outward * super::ROTATION_ARM / scale.max(0.0001),
    ]
}
pub fn hit(quad: [Vec2; 4], point: Vec2, scale: f32) -> Option<usize> {
    if let Some((i, _)) = handles(quad, scale)
        .iter()
        .enumerate()
        .map(|(i, p)| (i, p.distance(point)))
        .filter(|(_, d)| *d * scale <= 9.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
    {
        return Some(i);
    }
    let mut positive = false;
    let mut negative = false;
    for i in 0..4 {
        let cross = (quad[(i + 1) % 4] - quad[i]).perp_dot(point - quad[i]);
        positive |= cross > 0.0;
        negative |= cross < 0.0;
    }
    if !(positive && negative) {
        Some(9)
    } else {
        None
    }
}
/// Stop a dragged corner just before a quad folds, as PhotoCraft does.
fn keep_convex(from: [Vec2; 4], to: [Vec2; 4]) -> [Vec2; 4] {
    let turns = |q: [Vec2; 4]| -> [f32; 4] {
        std::array::from_fn(|i| (q[(i + 1) % 4] - q[i]).perp_dot(q[(i + 2) % 4] - q[(i + 1) % 4]))
    };
    let before = turns(from);
    let sign = before[0].signum();
    let minimum = before.iter().map(|v| v.abs()).fold(f32::INFINITY, f32::min) * 0.001;
    let valid = |q| turns(q).iter().all(|v| *v * sign > minimum);
    if minimum <= 0.0 || !minimum.is_finite() || valid(to) {
        return to;
    }
    let at = |t| std::array::from_fn(|i| from[i].lerp(to[i], t));
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (low + high) * 0.5;
        if valid(at(mid)) {
            low = mid
        } else {
            high = mid
        }
    }
    at(low)
}

#[allow(clippy::too_many_arguments)]
pub fn transformed_quad(
    quad: [Vec2; 4],
    hit: usize,
    start: Vec2,
    end: Vec2,
    mode: TransformMode,
    linked: bool,
    shift: bool,
    alt: bool,
    control: bool,
) -> [Vec2; 4] {
    let center = quad.iter().copied().sum::<Vec2>() * 0.25;
    let mut delta = end - start;
    if hit == 9 {
        if shift {
            if delta.x.abs() > delta.y.abs() {
                delta.y = 0.0
            } else {
                delta.x = 0.0
            }
        }
        return quad.map(|p| p + delta.round());
    }
    if hit == 8 || mode == TransformMode::Rotate {
        let a = start - center;
        let b = end - center;
        let mut angle = a.perp_dot(b).atan2(a.dot(b));
        if shift {
            angle = (angle / (std::f32::consts::PI / 12.0)).round() * (std::f32::consts::PI / 12.0);
        }
        let rotation = glam::Mat2::from_angle(angle);
        return quad.map(|p| center + rotation * (p - center));
    }
    if hit >= 8 {
        return quad;
    }
    let corner = hit.is_multiple_of(2);
    let i = hit / 2;
    let paired_axis = || {
        let horizontal = [1, 0, 3, 2][i];
        let vertical = [3, 2, 1, 0][i];
        let along = |j: usize| {
            let axis = (quad[i] - quad[j]).normalize_or_zero();
            axis * delta.dot(axis)
        };
        let (h, v) = (along(horizontal), along(vertical));
        if h.length_squared() >= v.length_squared() {
            (h, horizontal)
        } else {
            (v, vertical)
        }
    };
    if corner && (mode == TransformMode::Perspective || (control && shift && alt)) {
        let (movement, partner) = paired_axis();
        let mut out = quad;
        out[i] += movement;
        out[partner] -= movement;
        return keep_convex(quad, out);
    }
    if corner && mode == TransformMode::Skew {
        let (movement, _) = paired_axis();
        let mut out = quad;
        out[i] += movement;
        if alt {
            out[(i + 2) % 4] -= movement
        }
        return keep_convex(quad, out);
    }
    if mode == TransformMode::Distort || (control && corner) {
        let mut out = quad;
        if corner {
            out[i] += delta;
        } else {
            out[i] += delta;
            out[(i + 1) % 4] += delta;
        }
        return keep_convex(quad, out);
    }
    if !corner && (mode == TransformMode::Skew || mode == TransformMode::Perspective || control) {
        let tangent = (quad[(i + 1) % 4] - quad[i]).normalize_or_zero();
        let movement = if shift || mode != TransformMode::Free && mode != TransformMode::Scale {
            tangent * delta.dot(tangent)
        } else {
            delta
        };
        let mut out = quad;
        out[i] += movement;
        out[(i + 1) % 4] += movement;
        if alt {
            out[(i + 2) % 4] -= movement;
            out[(i + 3) % 4] -= movement;
        }
        return keep_convex(quad, out);
    }
    let locations = handles(quad, 1.0);
    let anchor = if alt {
        center
    } else {
        locations[(hit + 4) % 8]
    };
    let x = quad[1] - quad[0];
    let y = quad[3] - quad[0];
    let determinant = x.perp_dot(y);
    if determinant.abs() < 0.0001 {
        return quad;
    }
    let local = |p: Vec2| Vec2::new(p.perp_dot(y) / determinant, x.perp_dot(p) / determinant);
    let before = local(locations[hit] - anchor);
    let after = local(locations[hit] + delta - anchor);
    let mut sx = if before.x.abs() > 0.00001 {
        after.x / before.x
    } else {
        1.0
    };
    let mut sy = if before.y.abs() > 0.00001 {
        after.y / before.y
    } else {
        1.0
    };
    if linked != shift {
        if corner {
            let diagonal = locations[hit] - anchor;
            let scale = (locations[hit] + delta - anchor).dot(diagonal)
                / diagonal.length_squared().max(0.00001);
            sx = scale;
            sy = scale;
        } else {
            if before.x.abs() > 0.00001 {
                sy = sx.abs()
            } else {
                sx = sy.abs()
            }
        }
    }
    let bounded = |v: f32| {
        if v < 0.0 {
            -v.abs().clamp(0.01, 256.0)
        } else {
            v.clamp(0.01, 256.0)
        }
    };
    sx = bounded(sx);
    sy = bounded(sy);
    quad.map(|p| {
        let q = local(p - anchor);
        anchor + x * q.x * sx + y * q.y * sy
    })
}
