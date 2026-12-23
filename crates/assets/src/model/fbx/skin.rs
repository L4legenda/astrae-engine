//! FBX weights are indexed by control point, shared across material and UV seams.
use super::*;

pub(super) fn skeleton(deformer: &ufbx::SkinDeformer, mesh: &ufbx::Node) -> Result<ModelSkin> {
    ensure!(
        deformer.clusters.len() <= u16::MAX as usize,
        "FBX: too many skin clusters"
    );
    let mut skin = ModelSkin {
        joints: Vec::new(),
        inverse_bind: Vec::new(),
    };
    for cluster in &deformer.clusters {
        let (joint, bind) = match &cluster.bone_node {
            Some(bone) => (bone.element.typed_id, fbx_matrix(cluster.geometry_to_bone)),
            None => (mesh.element.typed_id, Mat4::IDENTITY),
        };
        ensure!(bind.is_finite(), "FBX: invalid inverse bind matrix");
        skin.joints.push(joint as usize);
        skin.inverse_bind.push(bind);
    }
    // Points outside all clusters must stay attached to the mesh, not bone 0.
    skin.joints.push(mesh.element.typed_id as usize);
    skin.inverse_bind.push(Mat4::IDENTITY);
    Ok(skin)
}

pub(super) fn influences(skin: Option<&ufbx::SkinDeformer>, point: usize) -> ([u16; 4], [f32; 4]) {
    let rigid = [1., 0., 0., 0.];
    let Some(skin) = skin else {
        return ([0; 4], rigid);
    };
    let mut joints = [0; 4];
    let mut weights = [0.; 4];
    if let Some(vertex) = skin.vertices.get(point) {
        // ufbx sorts influences by descending weight. Astrae stores four per vertex.
        let start = vertex.weight_begin as usize;
        for (slot, weight) in skin
            .weights
            .iter()
            .skip(start)
            .take(vertex.num_weights as usize)
            .filter(|w| {
                (w.cluster_index as usize) < skin.clusters.len()
                    && w.weight > 0.
                    && w.weight.is_finite()
            })
            .take(4)
            .enumerate()
        {
            joints[slot] = weight.cluster_index as u16;
            weights[slot] = weight.weight as f32;
        }
    }
    let sum: f32 = weights.iter().sum();
    if sum > 0. && sum.is_finite() {
        (joints, weights.map(|v| v / sum))
    } else {
        ([skin.clusters.len() as u16, 0, 0, 0], rigid)
    }
}
