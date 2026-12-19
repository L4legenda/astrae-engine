use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use astrae_assets::{
    Assets, MaterialId, MeshId, SceneLighting,
    model::{ModelMesh, ModelMeshId, ModelVertex, PbrMaterial, PbrMaterialId},
};
use glam::{Mat4, Vec3};

use crate::pbr::StaticGeometry;
use crate::{Frame, Gpu, Light, PbrFrame, PbrObject, PbrRenderer, PostProcess, Tonemap};

#[derive(Default)]
struct PreparedGeometry {
    objects: Vec<PbrObject<'static>>,
    palettes: Vec<Option<Arc<[Mat4]>>>,
}

impl PreparedGeometry {
    fn push(&mut self, object: PbrObject<'static>, palette: Option<Arc<[Mat4]>>) {
        self.objects.push(object);
        self.palettes.push(palette);
    }
}

/// An optional PBR pass for scenes containing imported materials. Simple
/// scenes stay on the existing static renderer, including its instancing.
#[derive(Default)]
pub struct SceneMaterials {
    renderer: Option<PbrRenderer>,
    probe: Option<PathBuf>,
    probe_loaded: bool,
    meshes: HashMap<MeshId, ModelMeshId>,
    reversed_meshes: HashMap<ModelMeshId, ModelMeshId>,
    materials: HashMap<MaterialId, PbrMaterialId>,
    geometry: Arc<PreparedGeometry>,
    revision: u64,
}

impl SceneMaterials {
    pub fn prepare(&mut self, assets: &mut Assets, frame: &Frame, authored_lighting: bool) {
        self.revision = self.revision.wrapping_add(1);
        if !authored_lighting
            && !frame
                .objects
                .iter()
                .any(|object| assets.scene_model(object.key().mesh).is_some())
        {
            self.geometry = Arc::default();
            return;
        }

        let mut geometry = PreparedGeometry::default();
        for object in &frame.objects {
            let key = object.key();
            if let Some(id) = assets.scene_model(key.mesh) {
                let model = assets.model(id);
                let world = model.world_matrices(&model.rest_pose());
                for (node, matrix) in model.nodes.iter().zip(&world) {
                    if !node.visible || node.primitives.is_empty() {
                        continue;
                    }
                    let joints = node
                        .skin
                        .map(|skin| Arc::from(model.joint_matrices(skin, &world)));
                    let transform = if joints.is_some() {
                        object.model
                    } else {
                        object.model * *matrix * node.mesh_transform
                    };
                    for part in &node.primitives {
                        geometry.push(
                            PbrObject::new(part.mesh, part.material, transform),
                            joints.clone(),
                        );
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
                geometry.push(PbrObject::new(mesh, material, object.model), None);
            }
        }
        // Reversed winding keeps mirrored single-sided instances visible.
        for object in &mut geometry.objects {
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
        self.geometry = Arc::new(geometry);
    }

    /// Reuse CPU scene geometry while keeping an independent set of GPU targets and uniforms.
    pub fn share_geometry(&mut self, prepared: &Self) {
        if !Arc::ptr_eq(&self.geometry, &prepared.geometry) {
            self.geometry = Arc::clone(&prepared.geometry);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn active(&self) -> bool {
        !self.geometry.objects.is_empty()
    }

    pub fn invalidate_probe(&mut self) {
        self.probe = None;
        self.probe_loaded = false;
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
        lighting: Option<&SceneLighting>,
        clear: wgpu::Color,
        shading: crate::EditorShading,
    ) -> Result<()> {
        let lit = shading == crate::EditorShading::Lit;
        let probe = lighting.and_then(|lighting| lighting.probe.as_deref());
        let renderer = self
            .renderer
            .get_or_insert_with(|| PbrRenderer::new(gpu, format, size[0], size[1]));
        if lit && self.probe.as_deref() != probe {
            self.probe = probe.map(Path::to_path_buf);
            self.probe_loaded = probe
                .and_then(|path| std::fs::read(path).ok())
                .is_some_and(|bytes| renderer.load_environment_ktx2(gpu, &bytes).is_ok());
        }
        let (lights, ambient, post) = if lit {
            lighting_settings(frame, lighting)
        } else {
            (
                Vec::new(),
                [0.; 3],
                PostProcess {
                    tonemap: Tonemap::Linear,
                    ..Default::default()
                },
            )
        };
        renderer.render_scene_into(
            gpu,
            assets,
            encoder,
            target,
            &PbrFrame {
                view_projection: frame.view_projection,
                camera_position: eye,
                ambient,
                clear,
                lights: &lights,
                objects: &self.geometry.objects,
                viewport: size.map(|value| value as f32),
                clip_plane: [0., 0., 0., 1.],
                time: 0.,
                post,
                environment: [if lit && self.probe_loaded { 0.32 } else { 0. }, 0.],
            },
            lit,
            Some(StaticGeometry {
                revision: self.revision,
                palettes: &self.geometry.palettes,
            }),
        )
    }
}

fn lighting_settings(
    frame: &Frame,
    lighting: Option<&SceneLighting>,
) -> (Vec<Light>, [f32; 3], PostProcess) {
    let fallback = |color| Light::directional(frame.light_direction, color, 3.);
    let Some(lighting) = lighting else {
        return (
            vec![fallback(frame.light_color)],
            [0.35; 3],
            PostProcess::default(),
        );
    };

    let mut lights: Vec<_> = lighting
        .lights
        .iter()
        .filter_map(|light| {
            let color = light.color.into();
            let source = match light.kind.as_str() {
                "directional" => {
                    Light::directional(light.direction.into(), color, light.intensity.max(0.5))
                }
                "point" | "spot" => Light::point(
                    light.position.into(),
                    color,
                    light.intensity.max(0.002),
                    light.range.max(0.1),
                ),
                _ => return None,
            };
            Some(if light.shadows {
                source.with_shadows()
            } else {
                source
            })
        })
        .collect();
    if lights.is_empty() {
        lights.push(fallback(frame.light_color.map(srgb_to_linear)));
    }
    let (ambient, exposure) =
        lighting
            .environment
            .as_ref()
            .map_or(([0.22, 0.24, 0.27], 1.2), |environment| {
                (
                    environment.ambient_color.map(|channel| {
                        srgb_to_linear(channel) * environment.ambient_brightness * 0.004
                    }),
                    1.15 * 2.0_f32.powf((environment.exposure_ev100 - 5.65) * 0.5),
                )
            });
    let post = PostProcess {
        tonemap: Tonemap::AgX,
        exposure,
        saturation: 1.18,
        contrast: 1.03,
        gamma: 0.96,
        tint: [1.02, 1.0, 0.97],
        bloom_intensity: 0.05,
        bloom_threshold: 1.6,
        bloom_softness: 0.5,
        ao_strength: 0.62,
        ao_radius: 0.25,
        ao_bias: 0.02,
        anti_aliasing: crate::AntiAliasing::Fxaa,
        temporal_view: 0,
        skybox: false,
        deband_dither: false,
        contact_shadows: None,
        transparent_background: false,
    };
    (lights, ambient, post)
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}
