//! WebGPU clip-volume tests shared by both renderers, shadows and reflections.
use glam::{Mat4, Vec3, Vec4};

const MARGIN: f32 = 0.001;

pub(crate) struct Frustum {
    // One lane per side plane. Keep near and far separate for WebGPU's 0..w depth.
    sides: Mat4,
    depth: [Vec4; 2],
}

impl Frustum {
    pub(crate) fn new(matrix: Mat4) -> Self {
        let [x, y, z, w] = matrix.transpose().to_cols_array_2d().map(Vec4::from_array);
        let normalize = |plane: Vec4| plane / plane.truncate().length();
        let [left, right, bottom, top] = [w + x, w - x, w + y, w - y].map(normalize);
        Self {
            sides: Mat4::from_cols(left, right, bottom, top).transpose(),
            depth: [z, w - z].map(normalize),
        }
    }

    #[inline]
    fn side_distances(&self, x: Vec4, y: Vec4, z: Vec4) -> Vec4 {
        let p = &self.sides;
        // Preserve the pairwise sums of glam's SSE2 Vec4::dot at grazing angles.
        (p.x_axis * x + p.z_axis * z) + (p.y_axis * y + p.w_axis)
    }

    #[inline]
    pub(crate) fn contains_sphere(&self, center: Vec3, radius: f32) -> bool {
        let min = -radius - MARGIN;
        let distance = self.side_distances(
            Vec4::splat(center.x),
            Vec4::splat(center.y),
            Vec4::splat(center.z),
        );
        distance.cmpge(Vec4::splat(min)).all()
            && self
                .depth
                .iter()
                .all(|plane| plane.dot(center.extend(1.)) >= min)
    }

    #[inline]
    pub(crate) fn intersects_bounds(&self, min: Vec3, max: Vec3) -> bool {
        let farthest = |axis: Vec4, lo, hi| {
            Vec4::select(axis.cmpge(Vec4::ZERO), Vec4::splat(hi), Vec4::splat(lo))
        };
        let distance = self.side_distances(
            farthest(self.sides.x_axis, min.x, max.x),
            farthest(self.sides.y_axis, min.y, max.y),
            farthest(self.sides.z_axis, min.z, max.z),
        );
        distance.cmpge(Vec4::splat(-MARGIN)).all()
            && self.depth.iter().all(|plane| {
                let point = Vec3::select(plane.truncate().cmpge(Vec3::ZERO), max, min);
                plane.dot(point.extend(1.)) >= -MARGIN
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_tests_match_six_independent_planes() {
        let view = Mat4::look_at_rh(Vec3::new(3., -2., 4.), Vec3::ZERO, Vec3::Y);
        for matrix in [
            Mat4::IDENTITY,
            Mat4::perspective_rh(1.1, 1.6, 0.3, 20.) * view,
            Mat4::orthographic_rh(-2., 4., -3., 1., 0.1, 12.) * view,
        ] {
            let [x, y, z, w] = matrix.transpose().to_cols_array_2d().map(Vec4::from_array);
            let planes = [w + x, w - x, w + y, w - y, z, w - z].map(|p| p / p.truncate().length());
            let frustum = Frustum::new(matrix);
            for i in 0..4096 {
                let axis = |step| ((i * step) % 127) as f32 * 0.13 - 8.;
                let center = Vec3::new(axis(17), axis(31), axis(61));
                let r = (i % 23) as f32 * 0.075;
                let extent = Vec3::new(r, 0.5 * r, 1.5 * r);
                let (min, max) = (center - extent, center + extent);
                assert_eq!(
                    frustum.contains_sphere(center, r),
                    planes
                        .iter()
                        .all(|plane| plane.dot(center.extend(1.)) >= -r - MARGIN)
                );
                assert_eq!(
                    frustum.intersects_bounds(min, max),
                    planes.iter().all(|plane| {
                        let p = Vec3::select(plane.truncate().cmpge(Vec3::ZERO), max, min);
                        plane.dot(p.extend(1.)) >= -MARGIN
                    })
                );
            }
        }
    }

    #[test]
    fn frustum_uses_webgpu_depth_and_keeps_grazing_spheres() {
        let view_projection = Mat4::perspective_rh(90.0_f32.to_radians(), 1.0, 1.0, 10.0);
        let frustum = Frustum::new(view_projection);
        assert!(frustum.contains_sphere(Vec3::new(0.0, 0.0, -5.0), 0.0));
        assert!(frustum.contains_sphere(Vec3::new(0.0, 0.0, -0.75), 0.25));
        assert!(frustum.contains_sphere(Vec3::new(0.0, 0.0, -10.25), 0.25));
        assert!(frustum.contains_sphere(Vec3::new(5.2, 0.0, -5.0), 0.2));
        assert!(!frustum.contains_sphere(Vec3::new(5.5, 0.0, -5.0), 0.2));
        assert!(!frustum.contains_sphere(Vec3::new(0.0, 0.0, -0.5), 0.25));
        assert!(!frustum.contains_sphere(Vec3::new(0.0, 0.0, -11.0), 0.25));
        assert!(!frustum.contains_sphere(Vec3::new(0.0, 0.0, 5.0), 0.25));
    }

    #[test]
    fn static_bounds_keep_a_batch_that_crosses_the_frustum() {
        let frustum = Frustum::new(Mat4::perspective_rh(90_f32.to_radians(), 1.0, 1.0, 10.0));
        assert!(frustum.intersects_bounds(Vec3::new(2.0, -0.5, -4.0), Vec3::new(6.0, 0.5, -3.0)));
        assert!(!frustum.intersects_bounds(Vec3::new(5.0, -0.5, -4.0), Vec3::new(6.0, 0.5, -3.0)));
    }
}
