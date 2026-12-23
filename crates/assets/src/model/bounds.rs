use std::sync::OnceLock;

use glam::{Mat3, Mat4, Vec3};

use super::{Assets, ModelMesh, ModelMeshId, ModelVertex};

/// Local axis-aligned bounds, including the current joint pose when supplied.
#[derive(Clone, Copy, Debug)]
pub struct MeshBounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl MeshBounds {
    const EMPTY: Self = Self {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };

    fn include(&mut self, point: Vec3) {
        self.min = self.min.min(point);
        self.max = self.max.max(point);
    }

    pub fn transformed(self, matrix: Mat4) -> Self {
        let center = matrix.transform_point3((self.min + self.max) * 0.5);
        let half = Mat3::from_mat4(matrix).abs() * ((self.max - self.min) * 0.5);
        Self {
            min: center - half,
            max: center + half,
        }
    }
}

pub(crate) struct StoredMesh {
    pub(super) mesh: ModelMesh,
    pub(super) version: u64,
    rest: MeshBounds,
    joints: OnceLock<Option<Vec<(usize, MeshBounds)>>>,
}

impl StoredMesh {
    pub(super) fn new(mesh: ModelMesh, version: u64) -> Self {
        let mut rest = MeshBounds::EMPTY;
        for vertex in &mesh.vertices {
            rest.include(vertex.position.into());
        }
        Self {
            mesh,
            version,
            rest,
            joints: OnceLock::new(),
        }
    }

    pub(super) fn edit_vertices(&mut self, edit: impl FnOnce(&mut [ModelVertex])) {
        edit(&mut self.mesh.vertices);
        let mut radius_squared = 0.0_f32;
        self.rest = MeshBounds::EMPTY;
        for vertex in &self.mesh.vertices {
            let point = Vec3::from(vertex.position);
            self.rest.include(point);
            radius_squared = radius_squared.max(point.length_squared());
        }
        self.mesh.radius = radius_squared.sqrt();
        self.joints.take();
        self.version = self.version.wrapping_add(1);
    }

    fn joint_bounds(&self) -> Option<Vec<(usize, MeshBounds)>> {
        // A normalised blend of transformed positions lies in their convex hull.
        // Include a vertex in every influencing joint, even for small weights.
        let mut boxes = Vec::new();
        for vertex in &self.mesh.vertices {
            let sum: f32 = vertex.weights.iter().sum();
            if !sum.is_finite() || (sum - 1.0).abs() > 1e-5 {
                return None;
            }
            for (joint, weight) in vertex.joints.into_iter().zip(vertex.weights) {
                if weight < 0.0 {
                    return None;
                }
                if weight > 0.0 {
                    let index = usize::from(joint);
                    if index >= boxes.len() {
                        boxes.resize(index + 1, MeshBounds::EMPTY);
                    }
                    boxes[index].include(vertex.position.into());
                }
            }
        }
        Some(
            boxes
                .into_iter()
                .enumerate()
                .filter(|(_, b)| b.min.is_finite())
                .collect(),
        )
    }
}

impl Assets {
    /// Edit a dynamic mesh without reallocating its topology or vertex storage.
    /// Invalidate both CPU culling bounds and the renderer's cached buffers.
    pub fn edit_model_vertices(
        &mut self,
        id: ModelMeshId,
        edit: impl FnOnce(&mut [ModelVertex]),
    ) -> bool {
        let Some(slot) = self.model_meshes.get_mut(id.0) else {
            return false;
        };
        slot.edit_vertices(edit);
        self.pbr_revision = self.pbr_revision.wrapping_add(1);
        true
    }

    /// Rest-space boxes of vertices influenced by each joint, cached until
    /// the mesh changes. A weighted vertex lies in the convex hull of the
    /// corresponding posed boxes, allowing a tight projection into a view.
    pub fn model_mesh_joint_bounds(&self, id: ModelMeshId) -> Option<&[(usize, MeshBounds)]> {
        let mesh = self.model_meshes.get(id.0)?;
        mesh.joints.get_or_init(|| mesh.joint_bounds()).as_deref()
    }

    /// Query the same conservative bounds for picking, camera and shadow culling.
    /// Missing or invalid palettes disable culling instead of hiding geometry.
    pub fn model_mesh_bounds(
        &self,
        id: ModelMeshId,
        joints: Option<&[Mat4]>,
    ) -> Option<MeshBounds> {
        let mesh = self.model_meshes.get(id.0)?;
        let Some(joints) = joints.filter(|joints| !joints.is_empty()) else {
            return mesh.rest.min.is_finite().then_some(mesh.rest);
        };
        let boxes = self.model_mesh_joint_bounds(id)?;
        let mut result = MeshBounds::EMPTY;
        for &(index, bounds) in boxes {
            let joint = bounds.transformed(*joints.get(index)?);
            result.include(joint.min);
            result.include(joint.max);
        }
        result.min.is_finite().then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelVertex;

    #[test]
    fn bounds_follow_both_joints_and_replacement_after_append() {
        let mesh = |x| ModelMesh {
            vertices: vec![ModelVertex {
                position: [x, 0.0, 0.0],
                weights: [0.99, 0.01, 0.0, 0.0],
                joints: [0, 2, 0, 0],
                ..Default::default()
            }],
            indices: vec![0, 0, 0],
            radius: x,
            morph_targets: vec![],
            default_weights: vec![],
        };
        let mut incoming = Assets::default();
        incoming.add_model_mesh(mesh(1.0));
        let mut assets = Assets::default();
        assets.add_model_mesh(mesh(2.0));
        let id = ModelMeshId(assets.append(incoming).model_mesh);
        let mut joints = [Mat4::IDENTITY; 3];
        joints[2] = Mat4::from_translation(Vec3::Y * 10.0);
        let bounds = assets.model_mesh_bounds(id, Some(&joints)).unwrap();
        assert_eq!(bounds.min, Vec3::X);
        assert_eq!(bounds.max, Vec3::new(1.0, 10.0, 0.0));
        assert!(assets.model_mesh_bounds(id, Some(&joints[..2])).is_none());
        assets.replace_model_mesh(id, mesh(3.0));
        joints[0] = Mat4::from_scale(Vec3::splat(-2.0));
        let bounds = assets.model_mesh_bounds(id, Some(&joints)).unwrap();
        assert_eq!(bounds.min.x, -6.0);
        assert_eq!(bounds.max.x, 3.0);
    }
}
