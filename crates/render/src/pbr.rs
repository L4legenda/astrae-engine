//! Textured, lit forward renderer for imported GLB/FBX models.
//!
//! Unlike the simple flat-colour [`Renderer`](crate::Renderer) used by the
//! editor and benchmarks, this renderer consumes the model assets from
//! `astrae_assets::model` and supports PBR materials, textures, multiple
//! directional, point, spot and rectangular lights, alpha blending and GPU skinning.

use std::{collections::HashMap, io::Read};

use anyhow::{Result, ensure};
use astrae_assets::Assets;
use astrae_assets::model::{AlphaMode, ModelMeshId, PbrMaterialId, TextureId};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::DEPTH_FORMAT;
use super::gpu::Gpu;
use super::post::{HDR_FORMAT, PostProcessor};
use super::prepare::Frustum;

const MAX_LIGHTS: usize = 16;
const MAX_SHADOW_LIGHTS: usize = 4;
const SHADOW_FACES: usize = 6;
const SHADOW_LAYERS: usize = MAX_SHADOW_LIGHTS * SHADOW_FACES + 1;
/// Extra depth-array layer used by the single shadowed directional light.
const DIRECTIONAL_SHADOW_LAYER: usize = MAX_SHADOW_LIGHTS * SHADOW_FACES;
const SHADOW_MAP_SIZE: u32 = 512;
const JOINT_CAPACITY: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Directional,
    Point,
    Spot { inner_cos: f32, outer_cos: f32 },
    Rect { half_width: Vec3, half_height: Vec3 },
}

#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub kind: LightKind,
    pub position: Vec3,
    /// The direction the light travels for directional, spot and rectangular lights.
    pub direction: Vec3,
    pub color: Vec3,
    pub intensity: f32,
    /// Local light cutoff distance.
    pub range: f32,
    /// Point and spot lights with this flag get a cube shadow map.
    pub shadows: bool,
}

impl Light {
    pub fn directional(direction: Vec3, color: Vec3, intensity: f32) -> Self {
        Self {
            kind: LightKind::Directional,
            position: Vec3::ZERO,
            direction: direction.normalize_or_zero(),
            color,
            intensity,
            range: 0.0,
            shadows: false,
        }
    }

    pub fn point(position: Vec3, color: Vec3, intensity: f32, range: f32) -> Self {
        Self {
            kind: LightKind::Point,
            position,
            direction: Vec3::ZERO,
            color,
            intensity,
            range,
            shadows: false,
        }
    }

    pub fn spot(
        position: Vec3,
        direction: Vec3,
        color: Vec3,
        intensity: f32,
        range: f32,
        angles: [f32; 2],
    ) -> Self {
        let [inner_cos, outer_cos] = angles.map(|angle| angle.to_radians().cos());
        Self {
            kind: LightKind::Spot {
                inner_cos,
                outer_cos,
            },
            direction: direction.normalize_or_zero(),
            ..Self::point(position, color, intensity, range)
        }
    }

    pub fn rect(
        position: Vec3,
        direction: Vec3,
        color: Vec3,
        intensity: f32,
        range: f32,
        axes: [Vec3; 2],
    ) -> Self {
        let [half_width, half_height] = axes;
        Self {
            kind: LightKind::Rect {
                half_width,
                half_height,
            },
            direction: direction.normalize_or_zero(),
            ..Self::point(position, color, intensity, range)
        }
    }

    pub fn with_shadows(mut self) -> Self {
        self.shadows = true;
        self
    }
}

/// Approximate skin indentation: world-space contact point/normal, influence
/// radius and depth. Applied after skinning in the vertex shader.
#[derive(Clone, Copy, Debug)]
pub struct Indent {
    pub point: Vec3,
    pub normal: Vec3,
    pub radius: f32,
    pub depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tonemap {
    Aces,
    AgX,
    Linear,
}

/// Post-processing settings for the PBR renderer. The defaults reproduce the
/// previous in-shader ACES output (no bloom, no SSAO, neutral grading).
#[derive(Clone, Copy, Debug)]
pub struct PostProcess {
    pub tonemap: Tonemap,
    /// Linear exposure multiplier applied before tonemapping.
    pub exposure: f32,
    pub saturation: f32,
    pub contrast: f32,
    /// Display-space gamma applied after tonemapping (1 = neutral).
    pub gamma: f32,
    /// RGB tint multiplier applied after tonemapping/grading.
    pub tint: [f32; 3],
    pub bloom_intensity: f32,
    /// Luminance threshold in HDR space; values above it bloom.
    pub bloom_threshold: f32,
    pub bloom_softness: f32,
    /// Screen-space ambient occlusion strength (0 disables the pass).
    pub ao_strength: f32,
    pub ao_radius: f32,
    pub ao_bias: f32,
    /// FXAA edge smoothing in the composite pass.
    pub fxaa: bool,
}

impl Default for PostProcess {
    fn default() -> Self {
        Self {
            tonemap: Tonemap::Aces,
            exposure: 1.0,
            saturation: 1.0,
            contrast: 1.0,
            gamma: 1.0,
            tint: [1.0, 1.0, 1.0],
            bloom_intensity: 0.0,
            bloom_threshold: 1.0,
            bloom_softness: 0.5,
            ao_strength: 0.0,
            ao_radius: 0.25,
            ao_bias: 0.02,
            fxaa: false,
        }
    }
}

#[derive(Clone, Copy)]
pub struct PbrObject<'a> {
    pub mesh: ModelMeshId,
    pub material: PbrMaterialId,
    /// Model matrix including the node's world transform.
    pub transform: Mat4,
    /// Joint palette for skinned meshes, in skin order.
    pub joints: Option<&'a [Mat4]>,
    /// Optional rim highlight: linear rgb colour and amount (0 = off).
    pub glow: [f32; 4],
    /// Draw the three-layer interaction outline around this object.
    pub outline: bool,
    /// Render as a planar mirror sampling the reflection pass.
    pub mirror: bool,
    /// Optional skin indentation applied after skinning.
    pub indent: Option<Indent>,
    /// Alpha multiplier applied to the material's base alpha (1 = opaque).
    pub opacity: f32,
}

impl<'a> PbrObject<'a> {
    pub fn new(mesh: ModelMeshId, material: PbrMaterialId, transform: Mat4) -> Self {
        Self {
            mesh,
            material,
            transform,
            joints: None,
            glow: [0.0; 4],
            outline: false,
            mirror: false,
            indent: None,
            opacity: 1.0,
        }
    }

    pub fn skinned(mut self, joints: &'a [Mat4]) -> Self {
        self.joints = Some(joints);
        self
    }

    /// Apply a rim highlight (linear rgb + amount) to this object only.
    pub fn with_glow(mut self, glow: [f32; 4]) -> Self {
        self.glow = glow;
        self
    }

    /// Draw this object as planar mirror glass (screen-space reflection).
    pub fn with_outline(mut self) -> Self {
        self.outline = true;
        self
    }

    pub fn mirror(mut self) -> Self {
        self.mirror = true;
        self
    }

    /// Dent the surface around a world-space contact point.
    pub fn with_indent(mut self, indent: Indent) -> Self {
        self.indent = Some(indent);
        self
    }

    /// Multiply the material's alpha (used for fading paper/clipboard props).
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
}

pub struct PbrFrame<'a> {
    pub view_projection: Mat4,
    pub camera_position: Vec3,
    pub ambient: [f32; 3],
    pub clear: wgpu::Color,
    pub lights: &'a [Light],
    pub objects: &'a [PbrObject<'a>],
    /// Main target size in pixels; used for screen-space mirror sampling.
    pub viewport: [f32; 2],
    /// World-space clip plane (normal xyz, d): fragments with dot(n, p) + d < 0
    /// are discarded. Use [0, 0, 0, 1] to disable clipping.
    pub clip_plane: [f32; 4],
    /// Seconds since the scene started; drives material flutter.
    pub time: f32,
    /// HDR tonemap, grading, bloom and SSAO settings.
    pub post: PostProcess,
    /// Optional environment cubemap contribution: `[intensity, rotation_rad]`.
    /// The cubemap itself is installed with
    /// [`PbrRenderer::set_environment_cubemap`].
    pub environment: [f32; 2],
    pub environment_background: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CameraUniform {
    view_projection: [[f32; 4]; 4],
    camera_position: [f32; 4],
    ambient: [f32; 4],
    viewport: [f32; 4],
    clip_plane: [f32; 4],
    environment: [f32; 4],
    inverse_view_projection: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightSlot {
    position_range: [f32; 4],
    direction_kind: [f32; 4],
    color_intensity: [f32; 4],
    shadow: [f32; 4],
    half_width: [f32; 4],
    half_height: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LightsUniform {
    lights: [LightSlot; MAX_LIGHTS],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialUniform {
    base_color: [f32; 4],
    emissive: [f32; 4],
    metallic_roughness: [f32; 4],
    flags: [f32; 4],
}

fn indent_slots(indent: Option<Indent>) -> ([f32; 4], [f32; 4]) {
    match indent {
        Some(indent) => (
            [
                indent.point.x,
                indent.point.y,
                indent.point.z,
                indent.radius,
            ],
            [
                indent.normal.x,
                indent.normal.y,
                indent.normal.z,
                indent.depth,
            ],
        ),
        None => ([0.0; 4], [0.0; 4]),
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct InstanceData {
    model: [[f32; 4]; 4],
    joint_base: u32,
    flags: u32,
    glow: [f32; 4],
    indent: [f32; 4],
    indent_normal: [f32; 4],
    opacity: f32,
}

const MODEL_VERTEX_ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Uint16x4, 4 => Float32x4,
    5 => Float32x4
];
const INSTANCE_ATTRS: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
    6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Uint32, 11 => Uint32,
    12 => Float32x4, 13 => Float32x4, 14 => Float32x4, 15 => Float32
];

struct GpuTexture {
    view: wgpu::TextureView,
}

struct GpuMaterial {
    bind_group: wgpu::BindGroup,
    alpha_mode: AlphaMode,
    double_sided: bool,
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    radius: f32,
}

struct Pipelines {
    /// Index 0 culls back faces, index 1 renders both sides.
    opaque: [wgpu::RenderPipeline; 2],
    mask: [wgpu::RenderPipeline; 2],
    blend: [wgpu::RenderPipeline; 2],
    additive: [wgpu::RenderPipeline; 2],
}

struct ReflectionTarget {
    size: [u32; 2],
    _color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
}

pub struct PbrRenderer {
    pipelines: Pipelines,
    reflection_pipelines: Pipelines,
    outline_pipelines: [wgpu::RenderPipeline; 3],
    shadow_pipeline: wgpu::RenderPipeline,
    shadow_layers: Vec<wgpu::TextureView>,
    shadow_view: wgpu::TextureView,
    _shadow_texture: wgpu::Texture,
    shadow_frame_group: wgpu::BindGroup,
    shadow_cameras: Vec<wgpu::Buffer>,
    shadow_groups: Vec<wgpu::BindGroup>,
    material_layout: wgpu::BindGroupLayout,
    frame_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    camera_buffer: wgpu::Buffer,
    lights_buffer: wgpu::Buffer,
    joints_buffer: wgpu::Buffer,
    reflection_fallback: wgpu::TextureView,
    reflection_sampler: wgpu::Sampler,
    reflection: Option<ReflectionTarget>,
    reflection_camera_buffer: wgpu::Buffer,
    reflection_joints_buffer: wgpu::Buffer,
    reflection_instances: wgpu::Buffer,
    directional_shadow_buffer: wgpu::Buffer,
    environment_texture: wgpu::Texture,
    environment_view: wgpu::TextureView,
    environment_sampler: wgpu::Sampler,
    sky_pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    post: PostProcessor,
    depth: wgpu::TextureView,
    size: [u32; 2],
    meshes: HashMap<ModelMeshId, GpuMesh>,
    mesh_versions: HashMap<ModelMeshId, u64>,
    materials: HashMap<PbrMaterialId, GpuMaterial>,
    textures: HashMap<TextureId, GpuTexture>,
    fallback_white_srgb: GpuTexture,
    fallback_white_linear: GpuTexture,
}

impl PbrRenderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, width: u32, height: u32) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("PBR forward shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("pbr.wgsl").into()),
        });
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("PBR frame layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        // Shadow pass layouts: group 0 only needs the joint palette, group 2 is
        // the per-face light view-projection.
        let shadow_frame_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("PBR shadow frame layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("PBR shadow face layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("PBR material layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
                texture_entry(3),
                texture_entry(4),
                texture_entry(5),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("PBR pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let pipeline = |label: &str,
                        entry: &str,
                        blend: Option<wgpu::BlendState>,
                        depth_write: bool,
                        cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[
                        wgpu::VertexBufferLayout {
                            array_stride: size_of::<astrae_assets::model::ModelVertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &MODEL_VERTEX_ATTRS,
                        },
                        wgpu::VertexBufferLayout {
                            array_stride: size_of::<InstanceData>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &INSTANCE_ATTRS,
                        },
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pair = |label: &str, blend: Option<wgpu::BlendState>, depth_write: bool| {
            [
                pipeline(label, "fs_main", blend, depth_write, Some(wgpu::Face::Back)),
                pipeline(label, "fs_main", blend, depth_write, None),
            ]
        };
        let pipelines = Pipelines {
            opaque: pair("PBR opaque pipeline", None, true),
            mask: pair("PBR mask pipeline", None, true),
            blend: pair(
                "PBR blend pipeline",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                false,
            ),
            additive: pair("PBR additive pipeline", Some(additive), false),
        };
        // A planar reflection has a negative-determinant view-projection, so
        // front faces wind backwards. Like the original camera's inverted
        // culling, cull front faces in the reflection pass; the outer sides of
        // walls then disappear and the mirrored view can see into the room.
        let reflection_pair = |label: &str, blend: Option<wgpu::BlendState>, depth_write: bool| {
            [
                pipeline(
                    &format!("{label} reflection"),
                    "fs_main",
                    blend,
                    depth_write,
                    Some(wgpu::Face::Front),
                ),
                pipeline(
                    &format!("{label} reflection"),
                    "fs_main",
                    blend,
                    depth_write,
                    None,
                ),
            ]
        };
        let reflection_pipelines = Pipelines {
            opaque: reflection_pair("PBR opaque", None, true),
            mask: reflection_pair("PBR mask", None, true),
            blend: reflection_pair("PBR blend", Some(wgpu::BlendState::ALPHA_BLENDING), false),
            additive: reflection_pair("PBR additive", Some(additive), false),
        };
        let outline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("PBR outline pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout)],
            immediate_size: 0,
        });
        let outline_pipeline = |label: &str, width: f64, alpha: f64, intensity: f64| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&outline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_outline"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &[
                            ("OUTLINE_WIDTH", width),
                            ("OUTLINE_ALPHA", alpha),
                            ("OUTLINE_INTENSITY", intensity),
                        ],
                        ..Default::default()
                    },
                    buffers: &[
                        wgpu::VertexBufferLayout {
                            array_stride: size_of::<astrae_assets::model::ModelVertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &MODEL_VERTEX_ATTRS,
                        },
                        wgpu::VertexBufferLayout {
                            array_stride: size_of::<InstanceData>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &INSTANCE_ATTRS,
                        },
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: Some(wgpu::Face::Front),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_outline"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let outline_pipelines = [
            outline_pipeline("PBR outline wide", 6.0, 0.10, 1.1),
            outline_pipeline("PBR outline mid", 4.5, 0.26, 1.4),
            outline_pipeline("PBR outline inner", 3.0, 0.95, 1.8),
        ];
        let shadow_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("PBR shadow pipeline layout"),
                bind_group_layouts: &[Some(&shadow_frame_layout), None, Some(&shadow_layout)],
                immediate_size: 0,
            });
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("PBR point shadow pipeline"),
            layout: Some(&shadow_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &[
                    wgpu::VertexBufferLayout {
                        array_stride: size_of::<astrae_assets::model::ModelVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &MODEL_VERTEX_ATTRS,
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: size_of::<InstanceData>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &INSTANCE_ATTRS,
                    },
                ],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR point shadow maps"),
            size: wgpu::Extent3d {
                width: SHADOW_MAP_SIZE,
                height: SHADOW_MAP_SIZE,
                depth_or_array_layers: SHADOW_LAYERS as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let shadow_layers: Vec<_> = (0..SHADOW_LAYERS)
            .map(|layer| {
                shadow_texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR camera uniform"),
            size: size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lights_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR lights uniform"),
            size: size_of::<LightsUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let joints_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR joint matrices"),
            size: (JOINT_CAPACITY * size_of::<Mat4>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let directional_shadow_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR directional shadow matrix"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("PBR shadow joint bind group"),
            layout: &shadow_frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 2,
                resource: joints_buffer.as_entire_binding(),
            }],
        });
        let mut shadow_cameras = Vec::with_capacity(SHADOW_LAYERS);
        let mut shadow_groups = Vec::with_capacity(SHADOW_LAYERS);
        for _ in 0..SHADOW_LAYERS {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PBR shadow face matrix"),
                size: 64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("PBR shadow face bind group"),
                layout: &shadow_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            shadow_cameras.push(buffer);
            shadow_groups.push(group);
        }
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("PBR material sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let reflection_fallback =
            create_solid_texture(gpu, "PBR reflection fallback", [0, 0, 0, 255], true);
        let reflection_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("PBR reflection sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let reflection_camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR reflection camera uniform"),
            size: size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let reflection_joints_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR reflection joint matrices"),
            size: (JOINT_CAPACITY * size_of::<Mat4>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let reflection_instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR reflection instances"),
            size: (size_of::<InstanceData>() * 256) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR instances"),
            size: (size_of::<InstanceData>() * 256) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let fallback_white_srgb = GpuTexture {
            view: create_solid_texture(gpu, "PBR white sRGB", [255, 255, 255, 255], true),
        };
        let fallback_white_linear = GpuTexture {
            view: create_solid_texture(gpu, "PBR white linear", [255, 255, 255, 255], false),
        };
        let environment_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR environment fallback"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &environment_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0u8; 6 * 8],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 6,
            },
        );
        let environment_view = environment_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let environment_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("PBR environment sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("PBR sky layout"),
            bind_group_layouts: &[Some(&frame_layout)],
            immediate_size: 0,
        });
        let sky_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("PBR sky"),
            layout: Some(&sky_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_sky"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_sky"),
                targets: &[Some(HDR_FORMAT.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipelines,
            reflection_pipelines,
            outline_pipelines,
            shadow_pipeline,
            shadow_layers,
            shadow_view,
            _shadow_texture: shadow_texture,
            shadow_frame_group,
            shadow_cameras,
            shadow_groups,
            material_layout,
            frame_layout,
            sampler,
            camera_buffer,
            lights_buffer,
            joints_buffer,
            reflection_fallback,
            reflection_sampler,
            reflection: None,
            reflection_camera_buffer,
            reflection_joints_buffer,
            reflection_instances,
            directional_shadow_buffer,
            environment_texture,
            environment_view,
            environment_sampler,
            sky_pipeline,
            instances,
            post: PostProcessor::new(gpu, format),
            depth: super::buffers::depth_view(device, width, height),
            size: [width, height],
            meshes: HashMap::new(),
            mesh_versions: HashMap::new(),
            materials: HashMap::new(),
            textures: HashMap::new(),
            fallback_white_srgb,
            fallback_white_linear,
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        if self.size == [width, height] {
            return;
        }
        self.size = [width, height];
        self.depth = super::buffers::depth_view(&gpu.device, width, height);
    }

    /// Install an RBG(A) environment cubemap for image-based lighting.
    /// `faces` contains six faces (in cubemap face order +X, -X, +Y, -Y, +Z,
    /// -Z) of `size * size * 4` linear floats each.
    pub fn set_environment_cubemap(&mut self, gpu: &Gpu, size: u32, faces: &[f32]) -> Result<()> {
        ensure!(size > 0, "environment cubemap size must be positive");
        ensure!(
            size <= gpu.device.limits().max_texture_dimension_2d,
            "environment cubemap exceeds GPU texture limits"
        );
        ensure!(
            faces.len() == 6 * size as usize * size as usize * 4,
            "environment cubemap data has {} floats, expected {}",
            faces.len(),
            6 * size as usize * size as usize * 4
        );
        let mut bytes = Vec::with_capacity(faces.len() * 2);
        for value in faces {
            bytes.extend_from_slice(&half::f16::from_f32(*value).to_bits().to_le_bytes());
        }
        self.upload_environment_cubemap(gpu, size, &bytes);
        Ok(())
    }

    fn upload_environment_cubemap(&mut self, gpu: &Gpu, size: u32, bytes: &[u8]) {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR environment cubemap"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 8),
                rows_per_image: Some(size),
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6,
            },
        );
        self.environment_view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        self.environment_texture = texture;
    }

    /// Load the first level of an RGBA16F KTX2 cubemap, optionally Zstandard-compressed.
    pub fn load_environment_ktx2(&mut self, gpu: &Gpu, bytes: &[u8]) -> Result<()> {
        const KTX2_MAGIC: &[u8; 12] = b"\xabKTX 20\xbb\r\n\x1a\n";
        const VK_FORMAT_R16G16B16A16_SFLOAT: u32 = 97;
        ensure!(bytes.len() >= 104, "KTX2 file is too short");
        ensure!(&bytes[..12] == KTX2_MAGIC, "not a KTX2 file");
        let read_u32 = |offset: usize| -> u32 {
            u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
        };
        let read_u64 = |offset: usize| -> u64 {
            u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
        };
        let vk_format = read_u32(12);
        ensure!(
            vk_format == VK_FORMAT_R16G16B16A16_SFLOAT,
            "unsupported KTX2 format {vk_format} (expected RGBA16F)"
        );
        let width = read_u32(20);
        let height = read_u32(24);
        let face_count = read_u32(36);
        let level_count = read_u32(40);
        let supercompression = read_u32(44);
        ensure!(
            width > 0 && width == height && width <= gpu.device.limits().max_texture_dimension_2d,
            "environment cubemap must be square and within GPU texture limits"
        );
        ensure!(face_count == 6, "environment cubemap must have six faces");
        ensure!(level_count >= 1, "environment cubemap has no mip levels");
        let offset = usize::try_from(read_u64(80))?;
        let length = usize::try_from(read_u64(88))?;
        let expected = width as usize * height as usize * 8 * 6;
        ensure!(
            expected <= 256 * 1024 * 1024,
            "environment cubemap exceeds the decode limit"
        );
        let end = offset
            .checked_add(length)
            .ok_or_else(|| anyhow::anyhow!("invalid KTX2 level"))?;
        let level = bytes
            .get(offset..end)
            .ok_or_else(|| anyhow::anyhow!("environment cubemap data is truncated"))?;
        match supercompression {
            0 => {
                ensure!(level.len() == expected, "invalid KTX2 level size");
                self.upload_environment_cubemap(gpu, width, level);
            }
            2 => {
                ensure!(
                    read_u64(96) == expected as u64,
                    "invalid compressed KTX2 level size"
                );
                let mut data = Vec::with_capacity(expected);
                ruzstd::decoding::StreamingDecoder::new(level)?
                    .take(expected as u64 + 1)
                    .read_to_end(&mut data)?;
                ensure!(
                    data.len() == expected,
                    "invalid decompressed KTX2 level size"
                );
                self.upload_environment_cubemap(gpu, width, &data);
            }
            _ => anyhow::bail!("unsupported KTX2 supercompression {supercompression}"),
        }
        Ok(())
    }

    pub fn load_environment_panorama(&mut self, gpu: &Gpu, path: &std::path::Path) -> Result<()> {
        let image = image::ImageReader::open(path)?.decode()?.into_rgb32f();
        let size = (image.height() / 2).clamp(1, 256);
        let mut faces = Vec::with_capacity((6 * size * size * 4) as usize);
        for face in 0..6 {
            for y in 0..size {
                for x in 0..size {
                    let u = (x as f32 + 0.5) / size as f32 * 2. - 1.;
                    let v = (y as f32 + 0.5) / size as f32 * 2. - 1.;
                    let direction = match face {
                        0 => Vec3::new(1., -v, -u),
                        1 => Vec3::new(-1., -v, u),
                        2 => Vec3::new(u, 1., v),
                        3 => Vec3::new(u, -1., -v),
                        4 => Vec3::new(u, -v, 1.),
                        _ => Vec3::new(-u, -v, -1.),
                    }
                    .normalize();
                    let longitude = direction.z.atan2(direction.x) / std::f32::consts::TAU;
                    let latitude = direction.y.asin() / std::f32::consts::PI;
                    let column = ((longitude + 0.5).rem_euclid(1.) * image.width() as f32) as u32;
                    let row = ((0.5 - latitude) * image.height() as f32) as u32;
                    let [r, g, b] = image
                        .get_pixel(column.min(image.width() - 1), row.min(image.height() - 1))
                        .0;
                    faces.extend([r, g, b, 1.]);
                }
            }
        }
        self.set_environment_cubemap(gpu, size, &faces)
    }

    /// Upload any meshes, materials and textures that appeared in `assets`
    /// since the previous call.
    pub fn sync_assets(&mut self, gpu: &Gpu, assets: &Assets) {
        for index in assets.texture_ids() {
            let id = TextureId(index);
            if self.textures.contains_key(&id) {
                continue;
            }
            let texture = assets.texture(id);
            let view = upload_texture(gpu, &texture.label, texture);
            self.textures.insert(id, GpuTexture { view });
        }
        for index in assets.pbr_material_ids() {
            let id = PbrMaterialId(index);
            if self.materials.contains_key(&id) {
                continue;
            }
            let material = assets.pbr_material(id);
            let (metallic, roughness, unlit) = (
                match material.metallic {
                    value if value.is_finite() => value.clamp(0.0, 1.0),
                    _ => 0.0,
                },
                if material.roughness.is_finite() {
                    material.roughness.clamp(0.04, 1.0)
                } else {
                    0.8
                },
                if material.unlit { 1.0 } else { 0.0 },
            );
            let uniform = MaterialUniform {
                base_color: material.base_color,
                emissive: [
                    material.emissive[0],
                    material.emissive[1],
                    material.emissive[2],
                    f32::from(matches!(
                        material.alpha_mode,
                        AlphaMode::Opaque | AlphaMode::Mask
                    )),
                ],
                metallic_roughness: [
                    metallic,
                    roughness,
                    unlit,
                    f32::from(material.normal_texture.is_some()),
                ],
                flags: match material.alpha_mode {
                    AlphaMode::Mask => [1.0, 0.5, material.flutter[0], material.flutter[1]],
                    _ => [0.0, 0.0, material.flutter[0], material.flutter[1]],
                },
            };
            let buffer = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("PBR material uniform"),
                    contents: bytemuck::bytes_of(&uniform),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let base = material
                .base_color_texture
                .and_then(|texture| self.textures.get(&texture))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_srgb.view);
            let metallic_roughness = material
                .metallic_roughness_texture
                .and_then(|texture| self.textures.get(&texture))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_linear.view);
            let emissive = material
                .emissive_texture
                .and_then(|texture| self.textures.get(&texture))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_srgb.view);
            let normal = material
                .normal_texture
                .and_then(|id| self.textures.get(&id))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_linear.view);
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("PBR material bind group"),
                layout: &self.material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(base),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(metallic_roughness),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(emissive),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(normal),
                    },
                ],
            });
            self.materials.insert(
                id,
                GpuMaterial {
                    bind_group,
                    alpha_mode: material.alpha_mode,
                    double_sided: material.double_sided,
                },
            );
        }
        for index in assets.model_mesh_ids() {
            let id = ModelMeshId(index);
            let version = assets.model_mesh_version(id);
            if self.meshes.contains_key(&id) && self.mesh_versions.get(&id) == Some(&version) {
                continue;
            }
            let mesh = assets.model_mesh(id);
            let vertices = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("PBR mesh vertices"),
                    contents: bytemuck::cast_slice(&mesh.vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
            let indices = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("PBR mesh indices"),
                    contents: bytemuck::cast_slice(&mesh.indices),
                    usage: wgpu::BufferUsages::INDEX,
                });
            self.meshes.insert(
                id,
                GpuMesh {
                    vertices,
                    indices,
                    index_count: mesh.indices.len() as u32,
                    radius: mesh.radius,
                },
            );
            self.mesh_versions.insert(id, version);
        }
    }

    /// Encode the lit scene into `encoder`. The caller owns the encoder so the
    /// same frame can be followed by UI and post-processing passes.
    /// Render the scene from an already-reflected (and clip-space un-mirrored)
    /// view into an offscreen target. Call before [`Self::render_into`]; mirror
    /// objects then sample this target in screen space.
    pub fn render_reflection(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        frame: &PbrFrame<'_>,
        size: [u32; 2],
    ) -> Result<()> {
        self.sync_assets(gpu, assets);
        let size = [size[0].max(1), size[1].max(1)];
        let recreate = self
            .reflection
            .as_ref()
            .is_none_or(|target| target.size != size);
        if recreate {
            let extent = wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            };
            let color = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("PBR reflection target"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let color_view = color.create_view(&Default::default());
            let depth = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("PBR reflection depth"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let depth_view = depth.create_view(&Default::default());
            self.reflection = Some(ReflectionTarget {
                size,
                _color: color,
                color_view,
                depth_view,
            });
        }

        let frustum = Frustum::new(frame.view_projection);
        let objects: Vec<&PbrObject<'_>> = frame
            .objects
            .iter()
            .filter(|object| !object.mirror)
            .collect();
        let mut instances = Vec::with_capacity(objects.len());
        let mut joint_data: Vec<Mat4> = Vec::new();
        let mut visible = Vec::with_capacity(objects.len());
        for object in &objects {
            let scale = object
                .transform
                .x_axis
                .truncate()
                .length()
                .max(object.transform.y_axis.truncate().length())
                .max(object.transform.z_axis.truncate().length());
            let radius = self
                .meshes
                .get(&object.mesh)
                .map(|mesh| mesh.radius)
                .unwrap_or(0.0)
                * scale;
            visible.push(
                object.joints.is_some()
                    || frustum.contains_sphere(object.transform.w_axis.truncate(), radius),
            );
            let (joint_base, mut flags) = match object.joints {
                Some(joints) if !joints.is_empty() => {
                    let base = joint_data.len();
                    joint_data.extend_from_slice(joints);
                    (base as u32, 1u32)
                }
                _ => (0u32, 0u32),
            };
            if object.mirror {
                flags |= 2;
            }
            let (indent, indent_normal) = indent_slots(object.indent);
            instances.push(InstanceData {
                model: object.transform.to_cols_array_2d(),
                joint_base,
                flags,
                glow: object.glow,
                indent,
                indent_normal,
                opacity: object.opacity,
            });
        }
        ensure!(
            joint_data.len() <= JOINT_CAPACITY,
            "reflected skinned joints exceed the GPU palette capacity"
        );
        if !joint_data.is_empty() {
            let matrices: Vec<[[f32; 4]; 4]> =
                joint_data.iter().map(Mat4::to_cols_array_2d).collect();
            gpu.queue.write_buffer(
                &self.reflection_joints_buffer,
                0,
                bytemuck::cast_slice(&matrices),
            );
        }
        let bytes = bytemuck::cast_slice(&instances);
        let needed = bytes.len() as u64;
        if needed > self.reflection_instances.size() {
            let capacity = needed.next_power_of_two();
            self.reflection_instances = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PBR reflection instances"),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if needed > 0 {
            gpu.queue.write_buffer(&self.reflection_instances, 0, bytes);
        }
        let camera = CameraUniform {
            view_projection: frame.view_projection.to_cols_array_2d(),
            camera_position: frame.camera_position.extend(1.0).to_array(),
            ambient: [frame.ambient[0], frame.ambient[1], frame.ambient[2], 0.0],
            // viewport.z = 1 marks the reflection pass (do not flip normals for
            // the inverted winding; these surfaces are virtual front faces).
            viewport: [size[0] as f32, size[1] as f32, 1.0, frame.time],
            clip_plane: frame.clip_plane,
            environment: [frame.environment[0], frame.environment[1], 0.0, 0.0],
            inverse_view_projection: Mat4::IDENTITY.to_cols_array_2d(),
        };
        gpu.queue.write_buffer(
            &self.reflection_camera_buffer,
            0,
            bytemuck::bytes_of(&camera),
        );
        let reflection_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("PBR reflection frame bind group"),
            layout: &self.frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.reflection_camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.reflection_joints_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&self.reflection_fallback),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.reflection_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: self.directional_shadow_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&self.environment_view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::Sampler(&self.environment_sampler),
                },
            ],
        });
        let target = self.reflection.as_ref().expect("reflection target");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("PBR reflection pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.color_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: frame.clear.r,
                        g: frame.clear.g,
                        b: frame.clear.b,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_vertex_buffer(1, self.reflection_instances.slice(..));
        pass.set_bind_group(0, &reflection_group, &[]);
        let mut bound_pipeline: Option<(u8, bool)> = None;
        for stage in 0..4u8 {
            for (index, object) in objects.iter().enumerate() {
                if !visible[index] {
                    continue;
                }
                let Some(material) = self.materials.get(&object.material) else {
                    continue;
                };
                let expected = match stage {
                    0 => matches!(material.alpha_mode, AlphaMode::Opaque),
                    1 => matches!(material.alpha_mode, AlphaMode::Mask),
                    2 => matches!(material.alpha_mode, AlphaMode::Blend),
                    _ => matches!(material.alpha_mode, AlphaMode::Add),
                };
                if !expected {
                    continue;
                }
                let Some(mesh) = self.meshes.get(&object.mesh) else {
                    continue;
                };
                let variant = if material.double_sided { 1 } else { 0 };
                if bound_pipeline != Some((stage, material.double_sided)) {
                    let pipelines = match stage {
                        0 => &self.reflection_pipelines.opaque,
                        1 => &self.reflection_pipelines.mask,
                        2 => &self.reflection_pipelines.blend,
                        _ => &self.reflection_pipelines.additive,
                    };
                    pass.set_pipeline(&pipelines[variant]);
                    bound_pipeline = Some((stage, material.double_sided));
                }
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_bind_group(1, &material.bind_group, &[]);
                pass.draw_indexed(0..mesh.index_count, 0, index as u32..index as u32 + 1);
            }
        }
        Ok(())
    }

    pub fn render_into(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &PbrFrame<'_>,
    ) -> Result<()> {
        self.sync_assets(gpu, assets);
        let render_size = [
            frame.viewport[0].round().max(1.0) as u32,
            frame.viewport[1].round().max(1.0) as u32,
        ];
        if self.size != render_size {
            self.resize(gpu, render_size[0], render_size[1]);
        }
        self.post.ensure(gpu, render_size);
        let frustum = Frustum::new(frame.view_projection);
        let mut instances = Vec::with_capacity(frame.objects.len());
        let mut joint_data: Vec<Mat4> = Vec::new();
        let mut visible = Vec::with_capacity(frame.objects.len());
        for object in frame.objects {
            let scale = object
                .transform
                .x_axis
                .truncate()
                .length()
                .max(object.transform.y_axis.truncate().length())
                .max(object.transform.z_axis.truncate().length());
            let radius = self
                .meshes
                .get(&object.mesh)
                .map(|mesh| mesh.radius)
                .unwrap_or(0.0)
                * scale;
            // Skinned meshes can move far outside their bind-pose bounds; their
            // bounding spheres are only valid for static geometry.
            visible.push(
                object.joints.is_some()
                    || frustum.contains_sphere(object.transform.w_axis.truncate(), radius),
            );
            let (joint_base, mut flags) = match object.joints {
                Some(joints) if !joints.is_empty() => {
                    let base = joint_data.len();
                    joint_data.extend_from_slice(joints);
                    (base as u32, 1u32)
                }
                _ => (0u32, 0u32),
            };
            if object.mirror {
                flags |= 2;
            }
            let (indent, indent_normal) = indent_slots(object.indent);
            instances.push(InstanceData {
                model: object.transform.to_cols_array_2d(),
                joint_base,
                flags,
                glow: object.glow,
                indent,
                indent_normal,
                opacity: object.opacity,
            });
        }
        ensure!(
            joint_data.len() <= JOINT_CAPACITY,
            "skinned joints exceed the GPU palette capacity"
        );
        if !joint_data.is_empty() {
            let matrices: Vec<[[f32; 4]; 4]> =
                joint_data.iter().map(Mat4::to_cols_array_2d).collect();
            gpu.queue
                .write_buffer(&self.joints_buffer, 0, bytemuck::cast_slice(&matrices));
        }
        let camera = CameraUniform {
            view_projection: frame.view_projection.to_cols_array_2d(),
            camera_position: frame.camera_position.extend(1.0).to_array(),
            ambient: [frame.ambient[0], frame.ambient[1], frame.ambient[2], 0.0],
            viewport: [frame.viewport[0], frame.viewport[1], 0.0, frame.time],
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            environment: [frame.environment[0], frame.environment[1], 0.0, 0.0],
            inverse_view_projection: if frame.environment_background {
                frame.view_projection.inverse().to_cols_array_2d()
            } else {
                Mat4::IDENTITY.to_cols_array_2d()
            },
        };
        gpu.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&camera));
        let reflection_view = self
            .reflection
            .as_ref()
            .map(|target| &target.color_view)
            .unwrap_or(&self.reflection_fallback);
        let frame_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("PBR frame bind group"),
            layout: &self.frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.joints_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(reflection_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.reflection_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: self.directional_shadow_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&self.environment_view),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::Sampler(&self.environment_sampler),
                },
            ],
        });
        let mut shadow_lights: Vec<(usize, Light)> = Vec::new();
        for (index, light) in frame.lights.iter().take(MAX_LIGHTS).enumerate() {
            if matches!(light.kind, LightKind::Point | LightKind::Spot { .. })
                && light.shadows
                && light.range > 0.0
                && shadow_lights.len() < MAX_SHADOW_LIGHTS
            {
                shadow_lights.push((index, *light));
            }
        }
        let directional_shadow_light =
            frame
                .lights
                .iter()
                .take(MAX_LIGHTS)
                .enumerate()
                .find_map(|(index, light)| {
                    (light.kind == LightKind::Directional && light.shadows)
                        .then_some((index, *light))
                });
        let mut shadow_bases = [-1.0f32; MAX_LIGHTS];
        for (shadow_index, (light_index, _)) in shadow_lights.iter().enumerate() {
            shadow_bases[*light_index] = (shadow_index * SHADOW_FACES) as f32;
        }
        if let Some((light_index, _)) = directional_shadow_light {
            shadow_bases[light_index] = -2.0;
        }
        let mut lights = [LightSlot {
            position_range: [0.0; 4],
            direction_kind: [0.0, 0.0, 0.0, -1.0],
            color_intensity: [0.0; 4],
            shadow: [-1.0, 0.0, 0.0, 0.0],
            half_width: [0.; 4],
            half_height: [0.; 4],
        }; MAX_LIGHTS];
        for (index, (slot, light)) in lights
            .iter_mut()
            .zip(frame.lights.iter().take(MAX_LIGHTS))
            .enumerate()
        {
            let mut shadow = [shadow_bases[index], 0., 0., 0.];
            let mut axes = [[0.; 4]; 2];
            let kind = match light.kind {
                LightKind::Directional => 0.,
                LightKind::Point => 1.,
                LightKind::Spot {
                    inner_cos,
                    outer_cos,
                } => {
                    shadow[1] = inner_cos;
                    shadow[2] = outer_cos;
                    2.
                }
                LightKind::Rect {
                    half_width,
                    half_height,
                } => {
                    axes = [
                        half_width.extend(0.).to_array(),
                        half_height.extend(0.).to_array(),
                    ];
                    3.
                }
            };
            *slot = LightSlot {
                position_range: light.position.extend(light.range).to_array(),
                direction_kind: light.direction.extend(kind).to_array(),
                color_intensity: [light.color.x, light.color.y, light.color.z, light.intensity],
                shadow,
                half_width: axes[0],
                half_height: axes[1],
            };
        }
        gpu.queue.write_buffer(
            &self.lights_buffer,
            0,
            bytemuck::bytes_of(&LightsUniform { lights }),
        );
        let bytes = bytemuck::cast_slice(&instances);
        let needed = bytes.len() as u64;
        if needed > self.instances.size() {
            let capacity = needed.next_power_of_two();
            self.instances = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PBR instances"),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if needed > 0 {
            gpu.queue.write_buffer(&self.instances, 0, bytes);
        }
        // Point-light cube shadow maps. Opaque/mask geometry is rendered into
        // six depth layers per shadow light before the forward pass.
        for (shadow_index, (_, light)) in shadow_lights.iter().enumerate() {
            let base = shadow_index * SHADOW_FACES;
            for face in 0..SHADOW_FACES {
                let matrix = point_face_matrix(light.position, light.range, face);
                gpu.queue.write_buffer(
                    &self.shadow_cameras[base + face],
                    0,
                    bytemuck::bytes_of(&matrix.to_cols_array_2d()),
                );
            }
            for face in 0..SHADOW_FACES {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("PBR point shadow pass"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.shadow_layers[base + face],
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    ..Default::default()
                });
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_bind_group(0, &self.shadow_frame_group, &[]);
                pass.set_bind_group(2, &self.shadow_groups[base + face], &[]);
                pass.set_vertex_buffer(1, self.instances.slice(..));
                for (index, object) in frame.objects.iter().enumerate() {
                    if !visible[index] {
                        continue;
                    }
                    let Some(material) = self.materials.get(&object.material) else {
                        continue;
                    };
                    if object.mirror
                        || matches!(material.alpha_mode, AlphaMode::Blend | AlphaMode::Add)
                    {
                        continue;
                    }
                    let Some(mesh) = self.meshes.get(&object.mesh) else {
                        continue;
                    };
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.index_count, 0, index as u32..index as u32 + 1);
                }
            }
        }
        // Directional shadow map: one orthographic depth layer fitted to the
        // scene bounds. Skip after point shadow passes so both can coexist.
        if let Some((_, light)) = directional_shadow_light {
            let matrix = directional_shadow_matrix(&light, frame.objects, &self.meshes);
            gpu.queue.write_buffer(
                &self.shadow_cameras[DIRECTIONAL_SHADOW_LAYER],
                0,
                bytemuck::bytes_of(&matrix.to_cols_array_2d()),
            );
            gpu.queue.write_buffer(
                &self.directional_shadow_buffer,
                0,
                bytemuck::bytes_of(&matrix.to_cols_array_2d()),
            );
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("PBR directional shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_layers[DIRECTIONAL_SHADOW_LAYER],
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.shadow_pipeline);
            pass.set_bind_group(0, &self.shadow_frame_group, &[]);
            pass.set_bind_group(2, &self.shadow_groups[DIRECTIONAL_SHADOW_LAYER], &[]);
            pass.set_vertex_buffer(1, self.instances.slice(..));
            for (index, object) in frame.objects.iter().enumerate() {
                let Some(material) = self.materials.get(&object.material) else {
                    continue;
                };
                if object.mirror || matches!(material.alpha_mode, AlphaMode::Blend | AlphaMode::Add)
                {
                    continue;
                }
                let Some(mesh) = self.meshes.get(&object.mesh) else {
                    continue;
                };
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.index_count, 0, index as u32..index as u32 + 1);
            }
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("PBR forward pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.post.scene_view(),
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(frame.clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_vertex_buffer(1, self.instances.slice(..));
        pass.set_bind_group(0, &frame_group, &[]);
        if frame.environment_background {
            pass.set_pipeline(&self.sky_pipeline);
            pass.draw(0..3, 0..1);
        }
        let mut bound_pipeline: Option<(u8, bool)> = None;
        for stage in 0..4u8 {
            for (index, object) in frame.objects.iter().enumerate() {
                if !visible[index] {
                    continue;
                }
                let Some(material) = self.materials.get(&object.material) else {
                    continue;
                };
                let expected = match stage {
                    0 => matches!(material.alpha_mode, AlphaMode::Opaque),
                    1 => matches!(material.alpha_mode, AlphaMode::Mask),
                    2 => matches!(material.alpha_mode, AlphaMode::Blend),
                    _ => matches!(material.alpha_mode, AlphaMode::Add),
                };
                if !expected {
                    continue;
                }
                let Some(mesh) = self.meshes.get(&object.mesh) else {
                    continue;
                };
                let variant = if material.double_sided { 1 } else { 0 };
                if bound_pipeline != Some((stage, material.double_sided)) {
                    let pipelines = match stage {
                        0 => &self.pipelines.opaque,
                        1 => &self.pipelines.mask,
                        2 => &self.pipelines.blend,
                        _ => &self.pipelines.additive,
                    };
                    pass.set_pipeline(&pipelines[variant]);
                    bound_pipeline = Some((stage, material.double_sided));
                }
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_bind_group(1, &material.bind_group, &[]);
                pass.draw_indexed(0..mesh.index_count, 0, index as u32..index as u32 + 1);
            }
        }
        drop(pass);
        // Three-layer inverted-hull outline for highlighted objects.
        let highlighted: Vec<usize> = frame
            .objects
            .iter()
            .enumerate()
            .filter(|(index, object)| visible[*index] && object.glow[3] > 0.001 && object.outline)
            .map(|(index, _)| index)
            .collect();
        if !highlighted.is_empty() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("PBR outline pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: self.post.scene_view(),
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                ..Default::default()
            });
            pass.set_bind_group(0, &frame_group, &[]);
            pass.set_vertex_buffer(1, self.instances.slice(..));
            for pipeline in &self.outline_pipelines {
                pass.set_pipeline(pipeline);
                for &index in &highlighted {
                    let object = &frame.objects[index];
                    let Some(mesh) = self.meshes.get(&object.mesh) else {
                        continue;
                    };
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.index_count, 0, index as u32..index as u32 + 1);
                }
            }
        }
        self.post
            .composite(gpu, encoder, &self.depth, target, frame);
        Ok(())
    }
}

fn directional_shadow_matrix(
    light: &Light,
    objects: &[PbrObject<'_>],
    meshes: &HashMap<ModelMeshId, GpuMesh>,
) -> Mat4 {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for object in objects {
        let center = object.transform.w_axis.truncate();
        let scale = object
            .transform
            .x_axis
            .truncate()
            .length()
            .max(object.transform.y_axis.truncate().length())
            .max(object.transform.z_axis.truncate().length());
        let radius = meshes
            .get(&object.mesh)
            .map(|mesh| mesh.radius)
            .unwrap_or(0.0)
            * scale;
        let extent = Vec3::splat(radius.max(0.6));
        min = min.min(center - extent);
        max = max.max(center + extent);
    }
    if !min.is_finite() || !max.is_finite() {
        min = Vec3::splat(-8.0);
        max = Vec3::splat(8.0);
    }
    let center = (min + max) * 0.5;
    let radius = ((max - min).length() * 0.5).max(4.0) + 1.0;
    let mut direction = light.direction.normalize_or_zero();
    if direction.length_squared() < 0.5 {
        direction = Vec3::NEG_Y;
    }
    let up = if direction.y.abs() > 0.95 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let distance = radius * 2.0 + 4.0;
    let eye = center - direction * distance;
    let view = Mat4::look_at_rh(eye, center, up);
    let half = radius * 1.1;
    let projection = Mat4::orthographic_rh(
        -half,
        half,
        -half,
        half,
        0.1,
        distance * 2.0 + radius * 2.0 + 4.0,
    );
    projection * view
}

fn point_face_matrix(position: Vec3, range: f32, face: usize) -> Mat4 {
    let (direction, up) = match face {
        0 => (Vec3::X, Vec3::new(0.0, -1.0, 0.0)),
        1 => (Vec3::NEG_X, Vec3::new(0.0, -1.0, 0.0)),
        2 => (Vec3::Y, Vec3::Z),
        3 => (Vec3::NEG_Y, Vec3::NEG_Z),
        4 => (Vec3::Z, Vec3::new(0.0, -1.0, 0.0)),
        _ => (Vec3::NEG_Z, Vec3::new(0.0, -1.0, 0.0)),
    };
    let view = Mat4::look_to_rh(position, direction, up);
    let projection = Mat4::perspective_rh(std::f32::consts::FRAC_PI_2, 1.0, 0.05, range.max(0.1));
    projection * view
}

fn create_solid_texture(gpu: &Gpu, label: &str, pixel: [u8; 4], srgb: bool) -> wgpu::TextureView {
    let format = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &pixel,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    texture.create_view(&Default::default())
}

fn upload_texture(
    gpu: &Gpu,
    label: &str,
    texture: &astrae_assets::model::Texture,
) -> wgpu::TextureView {
    let format = if texture.srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let size = wgpu::Extent3d {
        width: texture.width.max(1),
        height: texture.height.max(1),
        depth_or_array_layers: 1,
    };
    let handle = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        handle.as_image_copy(),
        &texture.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(texture.width * 4),
            rows_per_image: Some(texture.height),
        },
        size,
    );
    handle.create_view(&Default::default())
}
