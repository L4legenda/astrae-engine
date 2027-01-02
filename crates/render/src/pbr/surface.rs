//! GPU representation of the editor's standard 3D materials. Plain imported
//! materials retain their original pipelines and do not allocate extra maps.
use super::depth::Stencil;
use super::*;
use astrae_assets::materials::StencilMode;
use astrae_assets::materials::{
    Billboard, Blend, Cull, DepthDraw, DepthTest, DistanceFade, Filter, Map, SurfaceData,
    Transparency, UvTransform,
};
use std::collections::HashMap;

// Pack a second UV set into location 2. All sixteen portable vertex attributes
// are already in use by geometry and instancing.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 4],
    joints: [u16; 4],
    weights: [f32; 4],
    color: [f32; 4],
}

pub(super) fn vertices(assets: &Assets, id: ModelMeshId) -> Vec<Vertex> {
    let uv2 = assets.secondary_uvs(id);
    assets
        .model_mesh(id)
        .vertices
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let [s, t] = uv2.and_then(|u| u.get(i)).copied().unwrap_or(v.uv);
            Vertex {
                position: v.position,
                normal: v.normal,
                uv: [v.uv[0], v.uv[1], s, t],
                joints: v.joints,
                weights: v.weights,
                color: v.color,
            }
        })
        .collect()
}

const EXTRA_MAPS: [Map; 16] = [
    Map::Metallic,
    Map::Roughness,
    Map::AmbientOcclusion,
    Map::BentNormal,
    Map::Rim,
    Map::Clearcoat,
    Map::Anisotropy,
    Map::Height,
    Map::Subsurface,
    Map::Transmittance,
    Map::Backlight,
    Map::Refraction,
    Map::DetailMask,
    Map::DetailAlbedo,
    Map::DetailNormal,
    Map::ShaderMask,
];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct Uniform {
    maps: [[f32; 4]; 4],
    uv1: [[f32; 4]; 3],
    uv2: [[f32; 4]; 3],
    channels: [f32; 4],
    normal: [f32; 4],
    lighting: [f32; 4],
    shadows: [f32; 4],
    shading: [f32; 4],
    transparency: [f32; 4],
    geometry: [f32; 4],
    sprite: [f32; 4],
    detail: [f32; 4],
    emission: [f32; 4],
    rim_coat: [f32; 4],
    depth: [f32; 4],
    height: [f32; 4],
    scatter: [f32; 4],
    transmission: [f32; 4],
    backlight: [f32; 4],
    fade: [f32; 4],
    msdf: [f32; 4],
    stencil_color: [f32; 4],
    geometry_options: [f32; 4],
    k: [f32; 4],
    tint: [f32; 4],
    options: [f32; 4],
}

fn uv(t: UvTransform) -> [[f32; 4]; 3] {
    let [sx, sy, sz] = t.scale;
    let [x, y, z] = t.offset;
    let (sin, cos) = t.rotation_degrees.to_radians().sin_cos();
    [
        [sx, sy, sz, t.projection as u8 as f32],
        [x, y, z, t.sharpness],
        [sin, cos, 0., 0.],
    ]
}

impl Uniform {
    pub(super) fn new(data: &SurfaceData) -> Self {
        let m = &data.params;
        let flag = f32::from;
        let enabled = |on: bool, x: f32| if on { x } else { 0. };
        let mut maps = [[-1.; 4]; 4];
        let mut layer = 0.;
        for (i, slot) in EXTRA_MAPS.iter().enumerate() {
            if data.textures.contains_key(slot) {
                maps[i / 4][i % 4] = layer;
                layer += 1.;
            }
        }
        let [h, v] = m.frames;
        let frame = if m.loop_frames {
            m.frame % (h * v)
        } else {
            m.frame.min(h * v - 1)
        };
        let sign = |flip: bool| if flip { -1. } else { 1. };
        let [r, g, b] = m.transmittance;
        let [br, bg, bb] = m.backlight;
        Self {
            maps,
            uv1: uv(m.uv1),
            uv2: uv(m.uv2),
            channels: [
                m.metallic_channel as u8 as f32,
                m.roughness_channel as u8 as f32,
                m.ao_channel as u8 as f32,
                m.refraction_channel as u8 as f32,
            ],
            normal: [
                m.normal_scale,
                sign(m.normal_flip_y),
                flag(m.bent_normal_enabled),
                enabled(m.anisotropy_enabled, m.anisotropy),
            ],
            lighting: [
                flag(m.orm),
                flag(m.ao_enabled),
                m.ao_light_affect,
                flag(m.ao_uv2),
            ],
            shadows: [
                flag(m.receive_shadows),
                flag(m.ambient_light),
                flag(m.specular_occlusion),
                flag(m.shadow_to_opacity),
            ],
            shading: [
                m.shading as u8 as f32,
                m.diffuse as u8 as f32,
                m.specular as u8 as f32,
                m.vertex_color as u8 as f32,
            ],
            transparency: [
                m.transparency as u8 as f32,
                m.alpha_scissor,
                m.alpha_hash_scale,
                m.alpha_antialias_edge,
            ],
            geometry: [
                m.grow,
                m.billboard as u8 as f32,
                flag(m.keep_scale),
                flag(m.fixed_size),
            ],
            sprite: [
                h as f32,
                v as f32,
                frame as f32,
                m.fov_override.unwrap_or_default(),
            ],
            detail: [
                flag(m.detail_enabled),
                m.detail_blend as u8 as f32,
                flag(m.detail_uv2),
                m.blend as u8 as f32,
            ],
            emission: [
                flag(m.emission_enabled),
                m.emission_operator as u8 as f32,
                flag(m.emission_uv2),
                enabled(
                    data.textures.contains_key(&Map::Emission),
                    m.emission_scale(),
                ),
            ],
            rim_coat: [
                enabled(m.rim_enabled, m.rim),
                m.rim_tint,
                enabled(m.clearcoat_enabled, m.clearcoat),
                m.clearcoat_roughness,
            ],
            depth: [
                enabled(m.height_enabled, m.height_scale * 0.01),
                enabled(m.deep_parallax, m.min_layers as f32),
                m.max_layers as f32,
                flag(m.flip_height),
            ],
            height: [
                sign(m.flip_tangent),
                sign(m.flip_binormal),
                enabled(m.refraction_enabled, m.refraction),
                flag(m.refraction_enabled),
            ],
            scatter: [
                enabled(m.subsurface_enabled, m.subsurface),
                flag(m.skin_mode),
                m.transmittance_boost,
                flag(m.transmittance_enabled),
            ],
            transmission: [r, g, b, m.transmittance_depth],
            backlight: [br, bg, bb, flag(m.backlight_enabled)],
            fade: [
                m.distance_fade as u8 as f32,
                m.fade_min,
                m.fade_max,
                m.proximity_fade.unwrap_or_default(),
            ],
            stencil_color: [
                m.stencil_color[0],
                m.stencil_color[1],
                m.stencil_color[2],
                m.stencil_opacity,
            ],
            options: [
                flag(m.fog),
                m.point_size.unwrap_or_default(),
                m.alpha_edge as u8 as f32,
                flag(m.particle_trails),
            ],
            k: m.shader.parameters,
            tint: [m.shader.tint[0], m.shader.tint[1], m.shader.tint[2], 1.],
            geometry_options: [
                enabled(m.stencil == StencilMode::Outline, m.stencil_thickness),
                m.z_clip_scale.unwrap_or(1.),
                m.frame_rate,
                flag(m.loop_frames),
            ],
            msdf: [
                flag(m.msdf_enabled),
                m.msdf_pixel_range,
                m.msdf_outline,
                flag(data.textures.contains_key(&Map::Orm)),
            ],
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Bindings {
    maps: [Option<TextureId>; 5],
    extra: Vec<(TextureId, u64)>,
    filter: Filter,
    repeat: bool,
}

impl Bindings {
    // Extra maps are baked into a texture array, so pixel edits to them
    // require a fresh array even when the material itself has not changed.
    pub(super) fn extra_maps_current(&self, assets: &Assets) -> bool {
        self.extra
            .iter()
            .all(|&(id, version)| assets.texture_version(id) == version)
    }

    pub(super) fn new(assets: &Assets, id: PbrMaterialId, data: &SurfaceData) -> Self {
        let material = assets.pbr_material(id);
        let extra = EXTRA_MAPS
            .iter()
            .filter_map(|m| data.textures.get(m).copied())
            .map(|id| (id, assets.texture_version(id)))
            .collect();
        Self {
            maps: [
                material.base_color_texture,
                material.normal_texture,
                material.emissive_texture,
                material.metallic_roughness_texture,
                material.back_face_texture,
            ],
            extra,
            filter: data.params.filter,
            repeat: data.params.repeat,
        }
    }

    pub(super) fn sampler(&self, device: &wgpu::Device) -> wgpu::Sampler {
        use wgpu::{AddressMode, FilterMode, MipmapFilterMode};
        let address = if self.repeat {
            AddressMode::Repeat
        } else {
            AddressMode::ClampToEdge
        };
        let nearest = matches!(self.filter, Filter::Nearest | Filter::NearestMipmaps);
        let mode = if nearest {
            FilterMode::Nearest
        } else {
            FilterMode::Linear
        };
        device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Surface sampler"),
            address_mode_u: address,
            address_mode_v: address,
            address_mode_w: address,
            mag_filter: mode,
            min_filter: mode,
            mipmap_filter: if nearest {
                MipmapFilterMode::Nearest
            } else {
                MipmapFilterMode::Linear
            },
            lod_max_clamp: if matches!(self.filter, Filter::Nearest | Filter::Linear) {
                0.
            } else {
                32.
            },
            anisotropy_clamp: match self.filter {
                Filter::NearestAnisotropic => 4,
                Filter::LinearAnisotropic => 8,
                _ => 1,
            },
            ..Default::default()
        })
    }

    /// Auxiliary maps share one array binding, keeping the pipeline within the
    /// portable texture limit. Rebuilt only when an image or its binding changes.
    pub(super) fn array(
        &self,
        gpu: &Gpu,
        assets: &Assets,
        mipmaps: &mut mipmap::Mipmaps,
        sampler: &wgpu::Sampler,
    ) -> Option<wgpu::TextureView> {
        let layers = self.extra.len() as u32;
        if layers == 0 {
            return None;
        }
        let (w, h) = self.extra.iter().fold((1u32, 1u32), |(w, h), &(id, _)| {
            let texture = assets.texture(id);
            (w.max(texture.width), h.max(texture.height))
        });
        // Leave high resolution colour, normal, ORM and emission maps untouched.
        // Limit just the optional array to 16M texels, including all its layers.
        let scale = ((16_777_216. / (w as f32 * h as f32 * layers as f32)).sqrt()).min(1.);
        let width =
            ((w as f32 * scale) as u32).clamp(1, gpu.device.limits().max_texture_dimension_2d);
        let height =
            ((h as f32 * scale) as u32).clamp(1, gpu.device.limits().max_texture_dimension_2d);
        let levels = if matches!(self.filter, Filter::Nearest | Filter::Linear) {
            1
        } else {
            width.max(height).ilog2() + 1
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Surface maps"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: layers,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        for (z, &(id, _)) in self.extra.iter().enumerate() {
            let source = assets.texture(id);
            let resized;
            let bytes = if (source.width, source.height) == (width, height) {
                &source.rgba
            } else {
                let image = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
                    source.width,
                    source.height,
                    source.rgba.as_slice(),
                )?;
                resized = image::imageops::resize(
                    &image,
                    width,
                    height,
                    image::imageops::FilterType::Triangle,
                )
                .into_raw();
                &resized
            };
            let mut copy = texture.as_image_copy();
            copy.origin.z = z as u32;
            gpu.queue.write_texture(
                copy,
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        if levels > 1 {
            let mut encoder = gpu.encoder();
            mipmaps.generate(&gpu.device, &mut encoder, sampler, &texture);
            gpu.queue.submit([encoder.finish()]);
        }
        Some(array_view(&texture))
    }
}

pub(super) fn array_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct PipelineKey {
    blend: Option<Blend>,
    cull: Cull,
    depth: DepthTest,
    pub(super) write: bool,
    prepass: bool,
    stencil: Stencil,
    effect: bool,
    pub(super) points: bool,
}

impl PipelineKey {
    pub(super) fn new(data: &SurfaceData, alpha: AlphaMode) -> Self {
        let m = &data.params;
        let transparent = matches!(alpha, AlphaMode::Add | AlphaMode::Blend);
        Self {
            blend: transparent.then_some(m.blend),
            cull: m.cull,
            depth: m.depth_test,
            write: match m.depth_draw {
                DepthDraw::Opaque => !transparent,
                DepthDraw::Always => true,
                DepthDraw::Never => false,
            },
            prepass: false,
            stencil: Stencil::for_surface(m),
            effect: false,
            points: m.point_size.is_some(),
        }
    }

    pub(super) fn silhouette(self, xray: bool) -> Self {
        Self {
            blend: Some(Blend::Mix),
            cull: Cull::Disabled,
            depth: if xray {
                DepthTest::Inverted
            } else {
                DepthTest::Normal
            },
            write: false,
            prepass: false,
            stencil: Stencil::silhouette(),
            effect: true,
            points: self.points,
        }
    }

    pub(super) fn reflected(self) -> Self {
        let cull = match self.cull {
            Cull::Front => Cull::Back,
            Cull::Back => Cull::Front,
            Cull::Disabled => Cull::Disabled,
        };
        Self { cull, ..self }
    }

    pub(super) fn prepass(self) -> Self {
        Self {
            blend: None,
            write: true,
            prepass: true,
            ..self
        }
    }
    pub(super) fn faded(self) -> Self {
        if self.blend.is_none() {
            Self {
                blend: Some(Blend::Mix),
                write: false,
                ..self
            }
        } else {
            self
        }
    }
}

fn blend_state(blend: Blend) -> wgpu::BlendState {
    use wgpu::{BlendFactor as F, BlendOperation as Op, BlendState as State};
    let (src_factor, dst_factor, operation) = match blend {
        Blend::Mix => return State::ALPHA_BLENDING,
        Blend::Premultiplied => return State::PREMULTIPLIED_ALPHA_BLENDING,
        Blend::Add => (F::SrcAlpha, F::One, Op::Add),
        Blend::Subtract => (F::SrcAlpha, F::One, Op::ReverseSubtract),
        Blend::Multiply => (F::Dst, F::OneMinusSrcAlpha, Op::Add),
    };
    State {
        color: wgpu::BlendComponent {
            src_factor,
            dst_factor,
            operation,
        },
        alpha: wgpu::BlendComponent::OVER,
    }
}

/// The four combinations of faded alpha and reflected winding are resolved
/// lazily. Material edits replace Authored, invalidating just its own handles.
#[derive(Clone, Copy)]
pub(super) struct Variant {
    faded: bool,
    reflected: bool,
}

impl Variant {
    pub(super) fn new(opacity: f32, reflected: bool) -> Self {
        Self {
            faded: opacity < 1.,
            reflected,
        }
    }

    fn index(self) -> usize {
        usize::from(self.faded) + 2 * usize::from(self.reflected)
    }

    fn key(self, mut key: PipelineKey) -> PipelineKey {
        if self.faded {
            key = key.faded();
        }
        if self.reflected {
            key = key.reflected();
        }
        key
    }
}

pub(super) struct Resolved {
    pub color: wgpu::RenderPipeline,
    pub depth: Option<wgpu::RenderPipeline>,
    pub silhouette: Option<wgpu::RenderPipeline>,
}

pub(super) struct Authored {
    resolved: [Option<Box<Resolved>>; 4],
    pub key: PipelineKey,
    pub bindings: Bindings,
    pub priority: i8,
    pub program: Option<Arc<str>>,
    pub reference: u32,
    pub silhouette: Option<bool>,
    pub casts_shadows: bool,
    pub camera_dependent: bool,
    pub depth_variant: usize,
    pub prepass: bool,
    pub proximity: bool,
    pub refraction: bool,
    pub version: u64,
}

impl Authored {
    pub(super) fn resolved(&self, variant: Variant) -> Option<&Resolved> {
        self.resolved[variant.index()].as_deref()
    }

    pub(super) fn new(assets: &Assets, id: PbrMaterialId, data: &SurfaceData) -> Self {
        let m = &data.params;
        Self {
            resolved: Default::default(),
            key: PipelineKey::new(data, assets.pbr_material(id).alpha_mode),
            program: (m.shader.enabled && !m.shader.code.trim().is_empty())
                .then(|| Arc::from(m.shader.code.as_str())),
            reference: u32::from(m.stencil_reference),
            silhouette: match m.stencil {
                StencilMode::Outline => Some(false),
                StencilMode::Xray => Some(true),
                _ => None,
            },
            casts_shadows: m.cast_shadows,
            camera_dependent: m.billboard != Billboard::Disabled
                || m.fixed_size
                || m.distance_fade != DistanceFade::Disabled,
            depth_variant: match (m.point_size.is_some(), m.cull) {
                (true, _) => 3,
                (_, Cull::Back) => 0,
                (_, Cull::Disabled) => 1,
                (_, Cull::Front) => 2,
            },
            bindings: Bindings::new(assets, id, data),
            priority: m.priority,
            version: data.version,
            prepass: m.transparency == Transparency::DepthPrepass
                && m.depth_draw != DepthDraw::Never,
            proximity: m.proximity_fade.is_some(),
            refraction: m.refraction_enabled,
        }
    }
}

pub(super) struct PipelineCache {
    layout: wgpu::PipelineLayout,
    pub shader: wgpu::ShaderModule,
    entries: HashMap<(PipelineKey, Option<Arc<str>>), wgpu::RenderPipeline>,
}

impl PipelineCache {
    pub(super) fn new(layout: wgpu::PipelineLayout, shader: wgpu::ShaderModule) -> Self {
        Self {
            layout,
            shader,
            entries: HashMap::new(),
        }
    }

    pub(super) fn retain_programs(&mut self, materials: &[GpuMaterial]) {
        self.entries.retain(|(_, program), _| {
            program.as_ref().is_none_or(|code| {
                materials
                    .iter()
                    .any(|m| m.surface.as_ref().and_then(|s| s.program.as_ref()) == Some(code))
            })
        });
    }

    pub(super) fn resolve(
        &mut self,
        device: &wgpu::Device,
        materials: &mut [GpuMaterial],
        requests: &[(PbrMaterialId, Variant)],
    ) {
        for &(id, variant) in requests {
            let Some(surface) = materials.get_mut(id.0).and_then(|m| m.surface.as_mut()) else {
                continue;
            };
            let slot = &mut surface.resolved[variant.index()];
            if slot.is_some() {
                continue;
            }
            let key = variant.key(surface.key);
            *slot = Some(Box::new(Resolved {
                color: self.pipeline(device, key, surface.program.clone()),
                depth: surface
                    .prepass
                    .then(|| self.pipeline(device, key.prepass(), None)),
                silhouette: surface
                    .silhouette
                    .map(|xray| self.pipeline(device, key.silhouette(xray), None)),
            }));
        }
    }

    fn pipeline(
        &mut self,
        device: &wgpu::Device,
        key: PipelineKey,
        program: Option<Arc<str>>,
    ) -> wgpu::RenderPipeline {
        self.entries
            .entry((key, program.clone()))
            .or_insert_with(|| {
                let cull_mode = match if key.points { Cull::Disabled } else { key.cull } {
                    Cull::Front => Some(wgpu::Face::Front),
                    Cull::Back => Some(wgpu::Face::Back),
                    Cull::Disabled => None,
                };
                let depth_compare = match key.depth {
                    DepthTest::Normal => wgpu::CompareFunction::LessEqual,
                    DepthTest::Disabled => wgpu::CompareFunction::Always,
                    DepthTest::Inverted => wgpu::CompareFunction::GreaterEqual,
                };
                let custom = program
                    .as_deref()
                    .and_then(|s| program::source(s).ok())
                    .map(|source| {
                        device.create_shader_module(wgpu::ShaderModuleDescriptor {
                            label: Some("Custom WGSL surface"),
                            source: wgpu::ShaderSource::Wgsl(source.into()),
                        })
                    });
                let shader = custom.as_ref().unwrap_or(&self.shader);
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("Standard 3D material"),
                    layout: Some(&self.layout),
                    vertex: wgpu::VertexState {
                        module: shader,
                        entry_point: Some(if key.effect {
                            "vs_surface_effect"
                        } else {
                            "vs_surface"
                        }),
                        compilation_options: Default::default(),
                        buffers: if key.points {
                            &POINT_BUFFERS
                        } else {
                            &MODEL_BUFFERS
                        },
                    },
                    primitive: wgpu::PrimitiveState {
                        cull_mode,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: FORWARD_DEPTH,
                        depth_write_enabled: Some(key.write),
                        depth_compare: Some(depth_compare),
                        stencil: key.stencil.state(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: shader,
                        entry_point: Some(if key.prepass {
                            "fs_surface_depth"
                        } else if key.effect {
                            "fs_surface_effect"
                        } else {
                            "fs_surface"
                        }),
                        compilation_options: wgpu::PipelineCompilationOptions {
                            constants: &[(
                                "fast_shadow_filter",
                                f64::from(cfg!(target_os = "macos")),
                            )],
                            ..Default::default()
                        },
                        targets: &[Some(wgpu::ColorTargetState {
                            format: HDR_FORMAT,
                            blend: key.blend.map(blend_state),
                            write_mask: if key.prepass {
                                wgpu::ColorWrites::empty()
                            } else {
                                wgpu::ColorWrites::ALL
                            },
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .clone()
    }
}
