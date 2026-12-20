use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Result;
use astrae_assets::{
    Assets, MaterialId, MeshId, SceneLighting,
    lighting::{LightKind, Lighting, WorldLight},
    model::{ModelMesh, ModelMeshId, ModelVertex, PbrMaterial, PbrMaterialId},
};
use glam::{Mat4, Vec3};

use crate::pbr::StaticGeometry;
use crate::{Frame, Gpu, Light, PbrFrame, PbrObject, PbrRenderer, PostProcess, Tonemap};

#[derive(Clone, Default)]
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
    studio: Option<Arc<crate::EnvironmentMaps>>,
    probe: Option<PathBuf>,
    probe_loaded: bool,
    environment_error: Option<String>,
    background_requested: bool,
    meshes: HashMap<MeshId, ModelMeshId>,
    reversed_meshes: HashMap<ModelMeshId, ModelMeshId>,
    materials: HashMap<MaterialId, PbrMaterialId>,
    geometry: Arc<PreparedGeometry>,
    animated_since: Option<std::time::Instant>,
    revision: u64,
}

impl SceneMaterials {
    pub fn prepare_with_legacy(
        &mut self,
        assets: &mut Assets,
        frame: &Frame,
        lighting: &Lighting,
        has_legacy_lighting: bool,
    ) {
        self.background_requested =
            lighting.environment.background && lighting.environment.map.is_some();
        if !lighting.needs_pbr()
            && !has_legacy_lighting
            && !frame.objects.iter().any(|object| {
                assets.scene_model(object.key().mesh).is_some()
                    || assets.prepared_materials(object.key().material).is_some()
            })
        {
            self.geometry = Arc::default();
            self.animated_since = None;
            return;
        }

        self.prepare_all(assets, frame);
    }

    pub fn prepare_all(&mut self, assets: &mut Assets, frame: &Frame) {
        self.revision = self.revision.wrapping_add(1);
        let mut geometry = PreparedGeometry::default();
        for object in &frame.objects {
            let key = object.key();
            let overrides = assets.prepared_materials(key.material);
            let model_id = if overrides.is_some() {
                assets.surface_model(key.mesh)
            } else {
                assets.scene_model(key.mesh)
            };
            if let Some(id) = model_id {
                let mut surface = 0;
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
                        let materials = overrides
                            .map(|slots| slots.surface(surface))
                            .filter(|ids| !ids.is_empty())
                            .unwrap_or(std::slice::from_ref(&part.material));
                        for &id in materials {
                            let mut primitive = PbrObject::new(part.mesh, id, transform);
                            primitive.casts_shadows = object.casts_shadows
                                && assets
                                    .surface_data(id)
                                    .is_none_or(|data| data.params.cast_shadows);
                            geometry.push(primitive, joints.clone());
                        }
                        surface += 1;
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
                let mut primitive = PbrObject::new(mesh, material, object.model);
                primitive.casts_shadows = object.casts_shadows;
                geometry.push(primitive, None);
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
                    let reversed = assets.add_model_mesh(mesh);
                    if let Some(uvs) = assets.secondary_uvs(object.mesh) {
                        assets.set_secondary_uvs(reversed, uvs.to_vec());
                    }
                    reversed
                });
            }
        }
        if geometry.objects.iter().any(|object| {
            assets
                .surface_data(object.material)
                .is_some_and(|m| m.params.animated())
        }) {
            self.animated_since
                .get_or_insert_with(std::time::Instant::now);
        } else {
            self.animated_since = None;
        }
        self.geometry = Arc::new(geometry);
    }

    /// Reuse CPU scene geometry while keeping an independent set of GPU targets and uniforms.
    pub fn share_geometry(&mut self, prepared: &Self) {
        self.background_requested = prepared.background_requested;
        self.animated_since = prepared.animated_since;
        if !Arc::ptr_eq(&self.geometry, &prepared.geometry) {
            self.geometry = Arc::clone(&prepared.geometry);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn material_time(&self) -> Option<f32> {
        self.animated_since
            .map(|start| start.elapsed().as_secs_f32())
    }

    pub fn active(&self) -> bool {
        !self.geometry.objects.is_empty() || self.background_requested
    }

    pub fn translate(&mut self, offset: Vec3) {
        for object in &mut Arc::make_mut(&mut self.geometry).objects {
            object.transform.w_axis += offset.extend(0.);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn environment_error(&self) -> Option<&str> {
        self.environment_error.as_deref()
    }

    pub fn invalidate_probe(&mut self) {
        self.probe = None;
        self.probe_loaded = false;
        self.environment_error = None;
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
        legacy_lighting: Option<&SceneLighting>,
        clear: wgpu::Color,
        shading: crate::EditorShading,
        show_background: bool,
    ) -> Result<()> {
        let lit = shading == crate::EditorShading::Lit;
        let preview = shading == crate::EditorShading::Material;
        if preview && self.studio.is_none() {
            self.studio = Some(Arc::new(crate::hdri::preview_studio()?));
        }
        let environment = &lighting.environment;
        let authored_probe = environment.map.as_deref();
        let probe =
            authored_probe.or_else(|| legacy_lighting.and_then(|light| light.probe.as_deref()));
        let time = self.material_time().unwrap_or_default();
        let renderer = self
            .renderer
            .get_or_insert_with(|| PbrRenderer::new(gpu, format, size[0], size[1]));
        renderer.use_environment_maps(gpu, if preview { self.studio.as_ref() } else { None });
        if lit && self.probe.as_deref() != probe {
            self.probe = probe.map(Path::to_path_buf);
            self.environment_error = probe.and_then(|path| {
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
            self.probe_loaded = probe.is_some() && self.environment_error.is_none();
        }
        let (lights, ambient, post) = if lit && lighting.needs_pbr() {
            (
                authored_lights(frame, lighting),
                environment
                    .ambient_color
                    .map(|channel| channel * environment.ambient),
                PostProcess {
                    exposure: environment.exposure.exp2(),
                    fog: environment.fog,
                    skybox: show_background
                        && environment.background
                        && authored_probe.is_some()
                        && self.probe_loaded,
                    transparent_background: clear.a == 0.0 && !show_background,
                    ..Default::default()
                },
            )
        } else if lit {
            let (lights, ambient, mut post) = lighting_settings(frame, legacy_lighting);
            post.transparent_background = clear.a == 0.0 && !show_background;
            (lights, ambient, post)
        } else {
            (
                Vec::new(),
                [0.; 3],
                PostProcess {
                    tonemap: if preview {
                        Tonemap::AgX
                    } else {
                        Tonemap::Linear
                    },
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
                time,
                post,
                environment: if preview {
                    [1., 0.]
                } else {
                    [
                        if !lit || !self.probe_loaded {
                            0.
                        } else if authored_probe.is_some() {
                            environment.intensity
                        } else {
                            0.32
                        },
                        environment.rotation_degrees.to_radians(),
                    ]
                },
            },
            lit || preview,
            Some(StaticGeometry {
                revision: self.revision,
                palettes: &self.geometry.palettes,
            }),
            None,
        )
    }
}

fn authored_lights(frame: &Frame, lighting: &Lighting) -> Vec<Light> {
    let mut lights = Vec::new();
    if !lighting
        .lights
        .iter()
        .any(|light| light.light.kind == LightKind::Directional)
    {
        lights.push(Light::directional(
            frame.light_direction,
            frame.light_color,
            3.,
        ));
    }
    lights.extend(lighting.lights.iter().map(Light::from));
    lights
}

impl From<&WorldLight> for Light {
    fn from(world: &WorldLight) -> Self {
        let source = world.light;
        let color = source.color.into();
        let light = match source.kind {
            LightKind::Directional => Light::directional(world.direction, color, source.intensity),
            LightKind::Point => Light::point(world.position, color, source.intensity, source.range),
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
                    astrae_assets::lighting::imported_exposure(environment.exposure_ev100).exp2(),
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
        fog: Default::default(),
        deband_dither: false,
        contact_shadows: None,
        transparent_background: false,
        reveal: None,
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
