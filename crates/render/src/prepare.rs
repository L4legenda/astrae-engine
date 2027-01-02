use super::frustum::Frustum;
use astrae_assets::{MaterialId, MeshId};
use glam::{Mat4, Vec3};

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

    fn visible_in(&self, frustum: &Frustum) -> bool {
        frustum.contains_sphere(self.model.w_axis.truncate(), self.radius)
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
            .filter(|object| object.visible_in(&frustum))
            .count()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FrameStats {
    pub submitted: usize,
    pub draws: usize,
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
    // Sorted key -> source row. Transforms and visibility are never cached here.
    order: Vec<(DrawKey, usize)>,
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
                for &(_, index) in &self.order[draw.start as usize..draw.end as usize] {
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
        self.instances.clear();
        self.batches.clear();
        let frustum = options.culling.then(|| Frustum::new(view_projection));
        let visible = |object: &RenderObject| frustum.as_ref().is_none_or(|f| object.visible_in(f));
        if !options.instancing {
            // Preserve source order and skip the key/index buffer altogether.
            for object in objects.iter().filter(|o| visible(o)) {
                let start = self.instances.len() as u32;
                self.instances.push(object.model.to_cols_array_2d());
                self.batches.push(Batch {
                    key: object.key,
                    start,
                    end: start + 1,
                });
            }
        } else {
            // With no culling a complete permutation remains valid across pose
            // changes. A previous culled frame may contain indices past the end
            // of a now smaller scene, so validate the source rows as well.
            if options.culling
                || self.order.len() != objects.len()
                || !self
                    .order
                    .iter()
                    .all(|&(key, row)| objects.get(row).is_some_and(|o| o.key == key))
            {
                self.order.clear();
                self.order.extend(
                    objects
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| visible(o))
                        .map(|(index, object)| (object.key, index)),
                );
                self.order.sort_unstable_by_key(|&(key, _)| key);
            }
            self.instances.reserve(self.order.len());
            for (instance, &(key, index)) in self.order.iter().enumerate() {
                let start = instance as u32;
                self.instances.push(objects[index].model.to_cols_array_2d());
                if let Some(batch) = self.batches.last_mut()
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
    fn dynamic_batches_track_pose_material_visibility_and_scene_changes() {
        use astrae_assets::{Assets, Material, Mesh};
        let mut assets = Assets::default();
        let mesh = assets.add_mesh(Mesh {
            vertices: vec![],
            indices: vec![],
            radius: 0.1,
        });
        let mut material = || {
            assets.add_material(Material {
                version: 1,
                base_color: [1.; 3],
            })
        };
        let (a, b) = (material(), material());
        let object = |material, x| {
            RenderObject::new(
                mesh,
                material,
                Mat4::from_translation(Vec3::new(x, 0., 0.5)),
                0.1,
            )
        };
        let mut objects = [object(b, 2.), object(a, 0.), object(b, 0.5)];
        let mut prepared = Prepared::default();
        let all = RenderOptions {
            culling: false,
            instancing: true,
        };
        let unbatched = RenderOptions {
            culling: true,
            instancing: false,
        };
        let build = |p: &mut Prepared, objects: &[RenderObject], options| {
            let stats = p.build(Mat4::IDENTITY, objects, options);
            (stats.submitted, stats.draws)
        };
        assert_eq!(build(&mut prepared, &objects, all), (3, 2));
        objects[1] = object(a, -0.5);
        assert_eq!(build(&mut prepared, &objects, all), (3, 2));
        assert_eq!(prepared.instances[0], objects[1].model.to_cols_array_2d());
        objects[1] = object(b, -0.5);
        assert_eq!(build(&mut prepared, &objects, all), (3, 1));
        assert_eq!(build(&mut prepared, &objects, unbatched), (2, 2));
        assert_eq!(prepared.instances[0], objects[1].model.to_cols_array_2d());
        assert_eq!(
            build(&mut prepared, &objects, RenderOptions::default()),
            (2, 1)
        );
        assert_eq!(build(&mut prepared, &objects[..2], all), (2, 1));
        assert!(
            prepared
                .instances
                .contains(&objects[0].model.to_cols_array_2d())
        );
        assert_eq!(build(&mut prepared, &[], all), (0, 0));
    }
}
