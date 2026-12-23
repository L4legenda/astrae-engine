use astrae_assets::{MaterialId, MeshId};
use glam::{Mat4, Vec3, Vec4};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RenderOptions {
    pub culling: bool,
    pub instancing: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            culling: true,
            instancing: true,
        }
    }
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct DrawKey {
    pub material: MaterialId,
    pub mesh: MeshId,
}

#[derive(Clone, Copy)]
pub struct RenderObject {
    key: DrawKey,
    pub(crate) model: Mat4,
    radius: f32,
    pub casts_shadows: bool,
}

impl RenderObject {
    pub fn new(mesh: MeshId, material: MaterialId, model: Mat4, world_radius: f32) -> Self {
        Self {
            key: DrawKey { material, mesh },
            model,
            radius: world_radius,
            casts_shadows: true,
        }
    }

    /// Substitute an instance-local vertex stream that can move beyond the
    /// static mesh's bounds. Other copies of the mesh retain normal batching.
    pub fn with_dynamic_mesh(mut self, mesh: MeshId) -> Self {
        self.key.mesh = mesh;
        self.radius = f32::MAX / 2.;
        self
    }

    pub(crate) fn key(&self) -> DrawKey {
        self.key
    }
}

pub struct Frame {
    pub view_projection: Mat4,
    pub light_direction: Vec3,
    pub light_color: Vec3,
    pub objects: Vec<RenderObject>,
}

impl Frame {
    pub fn visible_count(&self) -> usize {
        let frustum = Frustum::new(self.view_projection);
        self.objects
            .iter()
            .filter(|object| frustum.contains(object))
            .count()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FrameStats {
    pub submitted: usize,
    pub draws: usize,
}

pub(crate) struct Frustum([Vec4; 6]);

impl Frustum {
    pub(crate) fn new(matrix: Mat4) -> Self {
        let [x, y, z, w] = matrix.transpose().to_cols_array_2d().map(Vec4::from_array);
        // WebGPU clip depth runs from 0 to w. Expand slightly to keep grazing spheres.
        Self([w + x, w - x, w + y, w - y, z, w - z].map(|plane| plane / plane.truncate().length()))
    }

    pub(crate) fn contains_sphere(&self, center: Vec3, radius: f32) -> bool {
        self.0
            .iter()
            .all(|plane| plane.dot(center.extend(1.0)) >= -radius - 0.001)
    }

    fn contains(&self, object: &RenderObject) -> bool {
        self.contains_sphere(object.model.w_axis.truncate(), object.radius)
    }

    pub(crate) fn intersects_bounds(&self, min: Vec3, max: Vec3) -> bool {
        self.0.iter().all(|plane| {
            let farthest = Vec3::select(plane.truncate().cmpge(Vec3::ZERO), max, min);
            plane.dot(farthest.extend(1.0)) >= -0.001
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Batch {
    pub key: DrawKey,
    pub start: u32,
    pub end: u32,
}

pub(crate) struct StaticBatch {
    draw: Batch,
    min: Vec3,
    max: Vec3,
}

#[derive(Default)]
pub(crate) struct Prepared {
    scratch: Vec<(DrawKey, usize)>,
    pub instances: Vec<[[f32; 4]; 4]>,
    pub batches: Vec<Batch>,
}

impl Prepared {
    pub fn build_static(&mut self, frame: &Frame) -> Vec<StaticBatch> {
        self.build(
            frame.view_projection,
            &frame.objects,
            RenderOptions {
                culling: false,
                instancing: true,
            },
        );
        self.batches
            .iter()
            .map(|&draw| {
                let mut min = Vec3::splat(f32::INFINITY);
                let mut max = Vec3::splat(f32::NEG_INFINITY);
                for &(_, index) in &self.scratch[draw.start as usize..draw.end as usize] {
                    let object = &frame.objects[index];
                    let center = object.model.w_axis.truncate();
                    let radius = Vec3::splat(object.radius);
                    min = min.min(center - radius);
                    max = max.max(center + radius);
                }
                StaticBatch { draw, min, max }
            })
            .collect()
    }

    pub fn select_static(&mut self, view_projection: Mat4, groups: &[StaticBatch]) -> FrameStats {
        let frustum = Frustum::new(view_projection);
        self.batches.clear();
        let mut submitted = 0;
        for group in groups {
            if frustum.intersects_bounds(group.min, group.max) {
                submitted += (group.draw.end - group.draw.start) as usize;
                self.batches.push(group.draw);
            }
        }
        FrameStats {
            submitted,
            draws: self.batches.len(),
        }
    }

    pub fn build(
        &mut self,
        view_projection: Mat4,
        objects: &[RenderObject],
        options: RenderOptions,
    ) -> FrameStats {
        self.scratch.clear();
        self.instances.clear();
        self.batches.clear();
        let frustum = options.culling.then(|| Frustum::new(view_projection));
        for (index, object) in objects.iter().enumerate() {
            if frustum
                .as_ref()
                .is_some_and(|frustum| !frustum.contains(object))
            {
                continue;
            }
            self.scratch.push((object.key, index));
        }
        if options.instancing {
            self.scratch.sort_unstable_by_key(|&(key, _)| key);
        }
        for (instance, &(key, index)) in self.scratch.iter().enumerate() {
            let start = instance as u32;
            self.instances.push(objects[index].model.to_cols_array_2d());
            if options.instancing
                && let Some(batch) = self.batches.last_mut()
                && batch.key == key
            {
                batch.end = start + 1;
            } else {
                self.batches.push(Batch {
                    key,
                    start,
                    end: start + 1,
                });
            }
        }
        FrameStats {
            submitted: self.instances.len(),
            draws: self.batches.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
