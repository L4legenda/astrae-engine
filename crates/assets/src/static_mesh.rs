//! Project decoded model geometry into the static scene's position/normal mesh.
//! The full Model remains available for materials, skinning and animation.
use anyhow::{Context, Result, ensure};
use glam::{Mat3, Mat4, Vec3};

use crate::{
    Assets, Mesh, Vertex,
    model::{ModelId, ModelMesh, ModelVertex},
};

impl Assets {
    pub(super) fn static_mesh(&self, id: ModelId) -> Result<Mesh> {
        let model = self.model(id);
        let world = model.world_matrices(&model.rest_pose());
        let mut mesh = Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            radius: 0.,
        };
        for (node, world_matrix) in model.nodes.iter().zip(&world) {
            if !node.visible || node.primitives.is_empty() {
                continue;
            }
            let transform = *world_matrix * node.mesh_transform;
            let joints = node.skin.map(|skin| model.joint_matrices(skin, &world));
            for primitive in &node.primitives {
                append(
                    &mut mesh,
                    self.model_mesh(primitive.mesh),
                    transform,
                    joints.as_deref(),
                    &node.weights,
                )?;
            }
        }
        ensure!(
            !mesh.indices.is_empty(),
            "model contains no visible triangles"
        );
        u32::try_from(mesh.indices.len()).context("too many indices")?;
        Ok(mesh)
    }

    /// Base color of the first visible primitive, for the lightweight previews.
    pub(super) fn preview_color(&self, id: ModelId) -> Option<Vec3> {
        let primitive = self
            .model(id)
            .nodes
            .iter()
            .filter(|node| node.visible)
            .find_map(|node| node.primitives.first())?;
        let [r, g, b, _] = self.pbr_material(primitive.material).base_color;
        Some(Vec3::new(r, g, b))
    }
}

fn append(
    target: &mut Mesh,
    source: &ModelMesh,
    transform: Mat4,
    joints: Option<&[Mat4]>,
    morph_weights: &[f32],
) -> Result<()> {
    let base = u32::try_from(target.vertices.len())?;
    let count = u32::try_from(source.vertices.len())?;
    base.checked_add(count).context("too many vertices")?;
    let mirrored = Mat3::from_mat4(transform).determinant().is_sign_negative();
    let weights = if morph_weights.is_empty() {
        &source.default_weights
    } else {
        morph_weights
    };
    for (index, vertex) in source.vertices.iter().enumerate() {
        let mut position = Vec3::from_array(vertex.position);
        let mut normal = Vec3::from_array(vertex.normal);
        for (target, weight) in source.morph_targets.iter().zip(weights) {
            if let Some(delta) = target.positions.get(index) {
                position += Vec3::from_array(*delta) * *weight;
            }
            if let Some(delta) = target.normals.get(index) {
                normal += Vec3::from_array(*delta) * *weight;
            }
        }
        let transform = skin_transform(joints, vertex).unwrap_or(transform);
        position = transform.transform_point3(position);
        normal = Mat3::from_mat4(transform)
            .inverse()
            .transpose()
            .mul_vec3(normal)
            .try_normalize()
            .unwrap_or(Vec3::Y);
        let radius = position.length();
        ensure!(
            radius.is_finite(),
            "model contains invalid transformed positions"
        );
        target.radius = target.radius.max(radius);
        target.vertices.push(Vertex {
            position: position.to_array(),
            normal: normal.to_array(),
        });
    }
    ensure!(
        source.indices.len().is_multiple_of(3),
        "invalid triangle count"
    );
    for triangle in source.indices.chunks_exact(3) {
        ensure!(
            triangle.iter().all(|&index| index < count),
            "invalid triangle index"
        );
        let [a, b, c] = [base + triangle[0], base + triangle[1], base + triangle[2]];
        target.indices.extend(if mirrored && joints.is_none() {
            [a, c, b]
        } else {
            [a, b, c]
        });
    }
    Ok(())
}

fn skin_transform(joints: Option<&[Mat4]>, vertex: &ModelVertex) -> Option<Mat4> {
    let joints = joints?;
    let mut matrix = Mat4::ZERO;
    let mut total = 0.;
    for (&index, &weight) in vertex.joints.iter().zip(&vertex.weights) {
        if weight > 0.
            && let Some(joint) = joints.get(usize::from(index))
        {
            matrix += *joint * weight;
            total += weight;
        }
    }
    (total > 0.).then(|| matrix * total.recip())
}
