use glam::{Vec2, Vec4};
/// Map document UVs back to the unmodified source rectangle. Solving in f64
/// avoids jitter at large zoom; only the final three rows are GPU uniforms.
pub(super) fn inverse(quad: [Vec2; 4], size: Vec2) -> Option<[Vec4; 3]> {
    if !size.is_finite() || size.min_element() <= 0.0 || quad.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let mut a = [[0.0f64; 9]; 8];
    for (i, (p, uv)) in quad
        .into_iter()
        .zip([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])
        .enumerate()
    {
        let x = (p.x / size.x) as f64;
        let y = (p.y / size.y) as f64;
        let [u, v] = uv;
        a[i * 2] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[i * 2 + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for col in 0..8 {
        let pivot = (col..8).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        let d = a[col][col];
        for v in &mut a[col][col..] {
            *v /= d;
        }
        let pivot = a[col];
        for (row, line) in a.iter_mut().enumerate() {
            if row != col {
                let factor = line[col];
                for (item, base) in line[col..].iter_mut().zip(&pivot[col..]) {
                    *item -= factor * base;
                }
            }
        }
    }
    let x = a.map(|r| r[8] as f32);
    Some([
        Vec4::new(x[0], x[1], x[2], 0.0),
        Vec4::new(x[3], x[4], x[5], 0.0),
        Vec4::new(x[6], x[7], 1.0, 0.0),
    ])
}

#[cfg(test)]
mod tests {
    use super::super::frame_quad;
    use super::*;
    #[test]
    fn live_transform_inverse_maps_perspective_mirrors_and_rejects_degenerate_frames() {
        let size = Vec2::new(2048.0, 1024.0);
        for quad in [
            frame_quad([30.0, -20.0, 1500.0, 800.0]),
            [
                Vec2::new(300.0, 100.0),
                Vec2::new(1600.0, 250.0),
                Vec2::new(1300.0, 900.0),
                Vec2::new(400.0, 700.0),
            ],
            [
                Vec2::new(1400.0, 100.0),
                Vec2::new(100.0, 100.0),
                Vec2::new(100.0, 800.0),
                Vec2::new(1400.0, 800.0),
            ],
        ] {
            let rows = inverse(quad, size).unwrap();
            for (p, expected) in quad
                .into_iter()
                .zip([Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y])
            {
                let p = (p / size).extend(1.0);
                let uv = Vec2::new(rows[0].truncate().dot(p), rows[1].truncate().dot(p))
                    / rows[2].truncate().dot(p);
                assert!(uv.abs_diff_eq(expected, 0.00001), "{uv:?} != {expected:?}");
            }
        }
        assert!(inverse([Vec2::ONE; 4], size).is_none());
        assert!(inverse(frame_quad([0.0, 0.0, 10.0, 10.0]), Vec2::ZERO).is_none());
    }
}
