//! Pointer intersections with the same meshes and joint poses used for drawing.

use astrae_assets::Assets;
use astrae_assets::model::{ModelMeshId, ModelVertex};
use glam::{Mat4, Vec3};

use crate::navigation::first_box_hit;
use crate::scene::Level;

#[derive(Clone, Copy)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

pub struct Hit {
    pub distance: f32,
    pub normal: Vec3,
    pub joint: Option<usize>,
}

impl Ray {
    pub fn level(self, assets: &Assets, level: &Level) -> Option<(usize, Hit)> {
        let mut best = f32::INFINITY;
        let mut result = None;
        for (index, object) in level.objects.iter().enumerate() {
            if level.hidden_objects.contains(&index) {
                continue;
            }
            let joints = object.skin.map(|slot| level.joint_sets[slot].as_slice());
            let double_sided = assets.pbr_material(object.material).double_sided;
            if let Some(hit) = self.mesh(
                assets,
                object.mesh,
                object.transform,
                joints,
                double_sided,
                best,
            ) {
                best = hit.distance;
                result = Some((index, hit));
            }
        }
        result
    }

    pub fn mesh(
        self,
        assets: &Assets,
        id: ModelMeshId,
        transform: Mat4,
        joints: Option<&[Mat4]>,
        double_sided: bool,
        mut limit: f32,
    ) -> Option<Hit> {
        let joints = joints.filter(|palette| !palette.is_empty());
        let bounds = assets.model_mesh_bounds(id, joints)?;
        let world = bounds.transformed(transform);
        first_box_hit(
            self.origin.to_array(),
            self.direction.to_array(),
            world.min.to_array(),
            world.max.to_array(),
            limit,
        )?;
        let inverse = transform.inverse();
        if !inverse.is_finite() {
            return None;
        }
        // Do not renormalise after the inverse transform. The intersection
        // parameter stays in world units across differently scaled FBX nodes.
        let origin = inverse.transform_point3(self.origin);
        let direction = inverse.transform_vector3(self.direction);
        let mesh = assets.model_mesh(id);
        let posed = joints.map(|palette| {
            mesh.vertices
                .iter()
                .map(|v| skin(v, palette).transform_point3(v.position.into()))
                .collect::<Vec<_>>()
        });
        let position = |index: usize| match &posed {
            Some(points) => points[index],
            None => Vec3::from_array(mesh.vertices[index].position),
        };
        let mut nearest = None;
        let flipped = transform.determinant() < 0.0;
        for tri in mesh.indices.chunks_exact(3) {
            let indices = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            let [a, b, c] = indices.map(position);
            let ab = b - a;
            let ac = c - a;
            let p = direction.cross(ac);
            let det = ab.dot(p);
            if det.abs() < 1e-10 || (!double_sided && (det < 0.0) != flipped) {
                continue;
            }
            let offset = origin - a;
            let u = offset.dot(p) / det;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let q = offset.cross(ab);
            let v = direction.dot(q) / det;
            let distance = ac.dot(q) / det;
            if v >= 0.0 && u + v <= 1.0 && distance > 1e-4 && distance < limit {
                limit = distance;
                nearest = Some((indices, [1.0 - u - v, u, v]));
            }
        }
        let (indices, weights) = nearest?;
        let mut normal = Vec3::ZERO;
        for (index, weight) in indices.into_iter().zip(weights) {
            let vertex = &mesh.vertices[index];
            let n = Vec3::from_array(vertex.normal);
            normal +=
                weight * joints.map_or(n, |palette| skin(vertex, palette).transform_vector3(n));
        }
        normal = inverse
            .transpose()
            .transform_vector3(normal)
            .normalize_or_zero();
        if normal.dot(self.direction) > 0.0 {
            normal = -normal;
        }
        let joint = joints.and_then(|_| {
            let point = self.origin + self.direction * limit;
            let distance = |i| {
                transform
                    .transform_point3(position(i))
                    .distance_squared(point)
            };
            let index = indices
                .into_iter()
                .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))?;
            let vertex = &mesh.vertices[index];
            let dominant =
                (0..4).max_by(|&a, &b| vertex.weights[a].total_cmp(&vertex.weights[b]))?;
            Some(vertex.joints[dominant] as usize)
        });
        Some(Hit {
            distance: limit,
            normal,
            joint,
        })
    }
}

fn skin(vertex: &ModelVertex, palette: &[Mat4]) -> Mat4 {
    let mut matrix = Mat4::ZERO;
    for (joint, weight) in vertex.joints.into_iter().zip(vertex.weights) {
        // model_mesh_bounds has validated all nonzero palette indices.
        if weight > 0.0 {
            matrix += palette[joint as usize] * weight;
        }
    }
    matrix
}
