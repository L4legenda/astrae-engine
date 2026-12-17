use std::{collections::HashMap, path::PathBuf};

use anyhow::Result;
use astrae_assets::{
    Assets, MaterialId, MeshId,
    lighting::{LightKind, Lighting},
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
    lights: Vec<Light>,
    environment_map: Option<PathBuf>,
    environment_error: Option<String>,
    background_requested: bool,
}

impl SceneMaterials {
    pub fn prepare(&mut self, assets: &mut Assets, frame: &Frame, lighting: &Lighting) {
        self.background_requested =
            lighting.environment.background && lighting.environment.map.is_some();
        if !lighting.needs_pbr()
            && !frame
                .objects
                .iter()
                .any(|object| assets.scene_model(object.key().mesh).is_some())
        {
            self.objects.clear();
            return;
        }
        self.prepare_all(assets, frame);
    }

    pub fn prepare_all(&mut self, assets: &mut Assets, frame: &Frame) {
        self.objects.clear();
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
        !self.objects.is_empty() || self.background_requested
    }

    pub fn translate(&mut self, offset: Vec3) {
        for (object, _) in &mut self.objects {
            object.transform.w_axis += offset.extend(0.);
        }
    }

    pub fn environment_error(&self) -> Option<&str> {
        self.environment_error.as_deref()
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
        lighting: &Lighting,
        format: wgpu::TextureFormat,
        eye: Vec3,
        clear: wgpu::Color,
        show_background: bool,
    ) -> Result<()> {
        let renderer = self
            .renderer
            .get_or_insert_with(|| PbrRenderer::new(gpu, format, size[0], size[1]));
        let environment = &lighting.environment;
        if self.environment_map != environment.map {
            self.environment_error = environment.map.as_ref().and_then(|path| {
                let result = if path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("hdr") || ext.eq_ignore_ascii_case("exr")
                }) {
                    renderer.load_environment_panorama(gpu, path)
                } else {
                    std::fs::read(path)
                        .map_err(anyhow::Error::from)
                        .and_then(|bytes| renderer.load_environment_ktx2(gpu, &bytes))
                };
                result
                    .err()
                    .map(|error| format!("{}: {error:#}", path.display()))
            });
            self.environment_map.clone_from(&environment.map);
        }
        self.lights.clear();
        if !lighting
            .lights
            .iter()
            .any(|light| light.light.kind == LightKind::Directional)
        {
            self.lights.push(Light::directional(
                frame.light_direction,
                frame.light_color,
                3.,
            ));
        }
        self.lights.extend(lighting.lights.iter().map(|world| {
            let source = world.light;
            let color = source.color.into();
            let light = match source.kind {
                LightKind::Directional => {
                    Light::directional(world.direction, color, source.intensity)
                }
                LightKind::Point => {
                    Light::point(world.position, color, source.intensity, source.range)
                }
                LightKind::Spot => Light::spot(
                    world.position,
                    world.direction,
                    color,
                    source.intensity,
                    source.range,
                    [source.inner_angle_degrees, source.outer_angle_degrees],
                ),
                LightKind::Rect => Light::rect(
                    world.position,
                    world.direction,
                    color,
                    source.intensity,
                    source.range,
                    [
                        world.right * source.width * 0.5,
                        world.up * source.height * 0.5,
                    ],
                ),
            };
            if source.shadows {
                light.with_shadows()
            } else {
                light
            }
        }));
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
                ambient: environment
                    .ambient_color
                    .map(|channel| channel * environment.ambient),
                clear,
                lights: &self.lights,
                objects: &objects,
                viewport: size.map(|value| value as f32),
                clip_plane: [0., 0., 0., 1.],
                time: 0.,
                post: PostProcess {
                    exposure: environment.exposure.exp2(),
                    ..Default::default()
                },
                environment: [
                    if environment.map.is_some() && self.environment_error.is_none() {
                        environment.intensity
                    } else {
                        0.
                    },
                    environment.rotation_degrees.to_radians(),
                ],
                environment_background: show_background
                    && environment.background
                    && environment.map.is_some()
                    && self.environment_error.is_none(),
            },
        )
    }
}
