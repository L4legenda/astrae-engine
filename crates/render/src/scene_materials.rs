use std::collections::HashMap;

use anyhow::Result;
use astrae_assets::{
    Assets, MaterialId, MeshId,
    model::{ModelMesh, ModelMeshId, ModelVertex, PbrMaterial, PbrMaterialId},
};
use glam::{Mat4, Vec3};

use crate::{Frame, Gpu, Light, PbrFrame, PbrObject, PbrRenderer, PostProcess};

/// An optional PBR pass for scenes containing imported materials. Simple
/// scenes stay on the existing static renderer, including its instancing.
#[derive(Default)]
pub struct SceneMaterials {
    renderer: Option<PbrRenderer>,
    meshes: HashMap<MeshId, ModelMeshId>,
    reversed_meshes: HashMap<ModelMeshId, ModelMeshId>,
    materials: HashMap<MaterialId, PbrMaterialId>,
    objects: Vec<(PbrObject<'static>, Option<Vec<Mat4>>)>,
}

impl SceneMaterials {
    pub fn prepare(&mut self, assets: &mut Assets, frame: &Frame) {
        self.objects.clear();
        if !frame
            .objects
            .iter()
            .any(|object| assets.scene_model(object.key().mesh).is_some())
        {
            return;
        }

        for object in &frame.objects {
            let key = object.key();
            if let Some(id) = assets.scene_model(key.mesh) {
                let model = assets.model(id);
                let world = model.world_matrices(&model.rest_pose());
                for (node, matrix) in model.nodes.iter().zip(&world) {
                    if !node.visible || node.primitives.is_empty() {
                        continue;
                    }
                    let joints = node.skin.map(|skin| model.joint_matrices(skin, &world));
                    let transform = if joints.is_some() {
                        object.model
                    } else {
                        object.model * *matrix * node.mesh_transform
                    };
                    for part in &node.primitives {
                        self.objects.push((
                            PbrObject::new(part.mesh, part.material, transform),
                            joints.clone(),
                        ));
                    }
                }
            } else {
                let mesh = *self.meshes.entry(key.mesh).or_insert_with(|| {
                    let source = assets.mesh(key.mesh);
                    assets.add_model_mesh(ModelMesh {
                        vertices: source
                            .vertices
                            .iter()
                            .map(|vertex| ModelVertex {
                                position: vertex.position,
                                normal: vertex.normal,
                                uv: [0.; 2],
                                joints: [0; 4],
                                weights: [0.; 4],
                                color: [1.; 4],
                            })
                            .collect(),
                        indices: source.indices.clone(),
                        radius: source.radius,
                        morph_targets: Vec::new(),
                        default_weights: Vec::new(),
                    })
                });
                let material = *self.materials.entry(key.material).or_insert_with(|| {
                    let [r, g, b] = assets.material(key.material).base_color;
                    assets.add_pbr_material(PbrMaterial {
                        base_color: [r, g, b, 1.],
                        ..Default::default()
                    })
                });
                self.objects
                    .push((PbrObject::new(mesh, material, object.model), None));
            }
        }
        // Reversed winding keeps mirrored single-sided instances visible.
        for (object, _) in &mut self.objects {
            if object.transform.determinant() < 0. {
                object.mesh = *self.reversed_meshes.entry(object.mesh).or_insert_with(|| {
                    let mut mesh = assets.model_mesh(object.mesh).clone();
                    for triangle in mesh.indices.chunks_exact_mut(3) {
                        triangle.swap(1, 2);
                    }
                    assets.add_model_mesh(mesh)
                });
            }
        }
    }

    pub fn active(&self) -> bool {
        !self.objects.is_empty()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: [u32; 2],
        frame: &Frame,
        format: wgpu::TextureFormat,
        eye: Vec3,
        clear: wgpu::Color,
    ) -> Result<()> {
        let renderer = self
            .renderer
            .get_or_insert_with(|| PbrRenderer::new(gpu, format, size[0], size[1]));
        let objects = self
            .objects
            .iter()
            .map(|(object, joints)| PbrObject {
                joints: joints.as_deref(),
                ..*object
            })
            .collect::<Vec<_>>();
        renderer.render_into(
            gpu,
            assets,
            encoder,
            target,
            &PbrFrame {
                view_projection: frame.view_projection,
                camera_position: eye,
                ambient: [0.35; 3],
                clear,
                lights: &[Light::directional(
                    frame.light_direction,
                    frame.light_color,
                    3.,
                )],
                objects: &objects,
                viewport: size.map(|value| value as f32),
                clip_plane: [0., 0., 0., 1.],
                time: 0.,
                post: PostProcess::default(),
                environment: [0.; 2],
            },
        )
    }
}
