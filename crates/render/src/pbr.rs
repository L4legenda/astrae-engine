//! Textured, lit forward renderer for imported GLB/FBX models.
//!
//! Unlike the simple flat-colour [`Renderer`](crate::Renderer) used by the
//! editor and benchmarks, this renderer consumes the model assets from
//! `astrae_assets::model` and supports PBR materials, textures, multiple
//! directional, point, spot and rectangular lights, alpha blending and GPU skinning.

use std::{collections::HashMap, sync::Arc};

use anyhow::{Result, ensure};
use astrae_assets::Assets;
use astrae_assets::model::{AlphaMode, MeshBounds, ModelMeshId, PbrMaterialId, TextureId};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

mod depth;
use depth::{FORWARD_DEPTH, ForwardDepth};
pub(crate) mod detail;
mod frame;
mod instances;
mod mipmap;
mod motion;
mod outline;
mod program;
pub use program::validate_material_shader;
mod reflection;
mod resources;
mod setup;
mod shadows;
mod surface;

pub use frame::*;
use instances::InstanceBuffers;
pub use motion::MotionId;
use shadows::{directional_shadow_matrix, point_face_matrix};

use super::gpu::Gpu;
use super::post::{HDR_FORMAT, PostProcessor};
use super::prepare::Frustum;
use super::{DEPTH_FORMAT, EnvironmentCube, EnvironmentMaps};

// 128 x 96 bytes fits the portable 16 KiB uniform binding limit.
// Keep this in sync with pbr.wgsl.
const MAX_LIGHTS: usize = 128;
const MAX_SHADOW_LIGHTS: usize = 4;
const SHADOW_FACES: usize = 6;
const SHADOW_LAYERS: usize = MAX_SHADOW_LIGHTS * SHADOW_FACES + 1;
/// Extra depth-array layer used by the single shadowed directional light.
const DIRECTIONAL_SHADOW_LAYER: usize = MAX_SHADOW_LIGHTS * SHADOW_FACES;
const SHADOW_MAP_SIZE: u32 = 512;
const JOINT_CAPACITY: usize = 8192;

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
    contact_shadows: [f32; 4],
    // Scale and offset from the local viewport to full-frame UVs.
    screen_uv: [f32; 4],
    focus: [u32; 4],
    fog: [f32; 4],
    fog_start: f32,
    mip_bias: f32,
    point_spot_only: u32,
    padding: u32,
}

impl CameraUniform {
    fn forward(
        frame: &PbrFrame<'_>,
        lit: bool,
        authored_environment: bool,
        contact_shadows: Option<ContactShadows>,
    ) -> Self {
        Self {
            view_projection: frame.view_projection.to_cols_array_2d(),
            // Point-light texel width in pixels is this focal scale times
            // light-space depth divided by camera clip w.
            camera_position: frame
                .camera_position
                .extend(
                    frame.view_projection.row(1).truncate().length() * frame.viewport[1]
                        / SHADOW_MAP_SIZE as f32,
                )
                .to_array(),
            ambient: [
                frame.ambient[0],
                frame.ambient[1],
                frame.ambient[2],
                f32::from(!lit),
            ],
            viewport: [frame.viewport[0], frame.viewport[1], 0.0, frame.time],
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            environment: [
                frame.environment[0],
                frame.environment[1],
                f32::from(authored_environment),
                0.0,
            ],
            inverse_view_projection: if contact_shadows.is_some() || frame.post.skybox {
                frame.view_projection.inverse()
            } else {
                Mat4::IDENTITY
            }
            .to_cols_array_2d(),
            contact_shadows: contact_shadows.map_or([0.0; 4], ContactShadows::uniform),
            screen_uv: [1.0, 1.0, 0.0, 0.0],
            fog: frame.post.fog.uniform(),
            fog_start: frame.post.fog.start,
            mip_bias: 0.0,
            point_spot_only: u32::from(frame.point_spot_only()),
            padding: 0,
            focus: frame
                .reveal()
                .map_or([0; 4], |wave| [wave.subject[0], wave.subject[1], 0, 0]),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct LightSlot {
    position_range: [f32; 4],
    direction_kind: [f32; 4],
    color_intensity: [f32; 4],
    shadow: [f32; 4],
    half_width: [f32; 4],
    half_height: [f32; 4],
}

const _: () = assert!(size_of::<[LightSlot; MAX_LIGHTS]>() <= 16 * 1024);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MaterialUniform {
    base_color: [f32; 4],
    emissive: [f32; 4],
    metallic_roughness: [f32; 4],
    flags: [f32; 4],
    grout_color: [f32; 4],
    tile_grid: [f32; 4],
    diffuse_fill: [f32; 4],
    surface_options: [f32; 4],
    surface: surface::Uniform,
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
    // Opacity, paper time and strength, particle assembly progress.
    effects: [f32; 4],
}

const MODEL_VERTEX_ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Uint16x4, 4 => Float32x4,
    5 => Float32x4
];
const INSTANCE_ATTRS: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
    6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Uint32, 11 => Uint32,
    12 => Float32x4, 13 => Float32x4, 14 => Float32x4, 15 => Float32x4
];

const MODEL_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] = [
    Some(wgpu::VertexBufferLayout {
        array_stride: size_of::<surface::Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &MODEL_VERTEX_ATTRS,
    }),
    Some(wgpu::VertexBufferLayout {
        array_stride: size_of::<InstanceData>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &INSTANCE_ATTRS,
    }),
];

// In point mode every source vertex instantiates a quad. A zero stride
// reuses the one object transform for all six corners without duplicating data.
const POINT_BUFFERS: [Option<wgpu::VertexBufferLayout<'static>>; 2] = [
    Some(wgpu::VertexBufferLayout {
        array_stride: size_of::<surface::Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &MODEL_VERTEX_ATTRS,
    }),
    Some(wgpu::VertexBufferLayout {
        array_stride: 0,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &INSTANCE_ATTRS,
    }),
];

struct GpuTexture {
    view: wgpu::TextureView,
    version: u64,
}

struct GpuMaterial {
    buffer: wgpu::Buffer,
    surface: Option<surface::Authored>,
    bind_group: wgpu::BindGroup,
    alpha_mode: AlphaMode,
    double_sided: bool,
}

impl GpuMaterial {
    fn alpha_mode_at(&self, opacity: f32) -> AlphaMode {
        match self.alpha_mode {
            AlphaMode::Opaque | AlphaMode::Mask if opacity < 1.0 => AlphaMode::Blend,
            alpha_mode => alpha_mode,
        }
    }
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

/// Conservative pixel bounds for a group of objects plus the filter footprint.
/// Fall back to the full target for unknown bounds or a near-eye crossing.
fn projected_rect<'a>(
    assets: &Assets,
    view_projection: Mat4,
    objects: impl Iterator<Item = &'a PbrObject<'a>>,
    [width, height]: [u32; 2],
    padding: f32,
) -> Option<[u32; 4]> {
    use glam::Vec2;
    let size = Vec2::new(width as f32, height as f32);
    let full = Some([0, 0, width, height]);
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    let mut project = |bounds: MeshBounds, mvp: Mat4| {
        for mask in 0..8 {
            let corner = Vec3::new(
                if mask & 1 == 0 {
                    bounds.min.x
                } else {
                    bounds.max.x
                },
                if mask & 2 == 0 {
                    bounds.min.y
                } else {
                    bounds.max.y
                },
                if mask & 4 == 0 {
                    bounds.min.z
                } else {
                    bounds.max.z
                },
            );
            let clip = mvp * corner.extend(1.0);
            if !clip.is_finite() || clip.w <= 0.0 {
                return false;
            }
            let ndc = clip.truncate().truncate() / clip.w;
            let pixel = (Vec2::splat(0.5) + ndc * Vec2::new(0.5, -0.5)) * size;
            min = min.min(pixel);
            max = max.max(pixel);
        }
        true
    };
    for object in objects {
        if object.billboards || object.paper_motion.is_some() || object.indent.is_some() {
            return full;
        }
        let mvp = view_projection * object.transform;
        if let Some(palette) = object.joints.filter(|p| !p.is_empty()) {
            // Project cached joint boxes before taking their union. Rotating
            // a single axis-aligned union inflates the crop on oblique views.
            let Some(boxes) = assets.model_mesh_joint_bounds(object.mesh) else {
                return full;
            };
            for &(index, bounds) in boxes {
                let Some(joint) = palette.get(index) else {
                    return full;
                };
                if !project(bounds, mvp * *joint) {
                    return full;
                }
            }
        } else {
            let Some(bounds) = assets.model_mesh_bounds(object.mesh, None) else {
                return full;
            };
            if !project(bounds, mvp) {
                return full;
            }
        }
    }
    let pad = Vec2::splat(padding);
    let start = (min.floor() - pad).max(Vec2::ZERO).as_uvec2();
    let end = (max.ceil() + pad).min(size).as_uvec2();
    (start.x < end.x && start.y < end.y)
        .then(|| [start.x, start.y, end.x - start.x, end.y - start.y])
}

struct ReflectionTarget {
    size: [u32; 2],
    _color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
}

#[derive(PartialEq)]
struct ShadowKey {
    revision: u64,
    point: Vec<(usize, Light)>,
    directional: Option<(usize, Light)>,
}

fn shadow_maps_dirty(previous: Option<&ShadowKey>, next: Option<&ShadowKey>) -> bool {
    next.is_none() || previous != next
}

/// A depth-only pass depends on the light matrix and on the geometry that
/// reaches this particular face, even if the camera cannot see the caster.
#[derive(Clone, Copy, PartialEq)]
struct ShadowCaster {
    material: Option<(PbrMaterialId, u64)>,
    mesh: ModelMeshId,
    version: u64,
    transform: Mat4,
    instance: u32,
}

#[derive(Default)]
struct ShadowLayer {
    matrix: Option<Mat4>,
    // The immutable prefix can be saved separately from moving casters.
    casters: Vec<ShadowCaster>,
    fixed: usize,
    static_depth: Option<wgpu::TextureView>,
}

#[derive(Debug, PartialEq)]
enum ShadowUpdate {
    Unchanged,
    Redraw,
    Animate,
}

impl ShadowLayer {
    fn update(
        &mut self,
        matrix: Mat4,
        fixed: usize,
        draws: &mut Vec<ShadowCaster>,
    ) -> ShadowUpdate {
        let stable = self.matrix == Some(matrix)
            && self.fixed == fixed
            && self.casters[..fixed] == draws[..fixed];
        // Both faces must be static to skip the pass. When an animated
        // caster leaves, restore the background even on the last frame.
        if stable && self.casters.len() == fixed && draws.len() == fixed {
            return ShadowUpdate::Unchanged;
        }
        self.matrix = Some(matrix);
        self.fixed = fixed;
        std::mem::swap(&mut self.casters, draws);
        if stable {
            ShadowUpdate::Animate
        } else {
            self.static_depth = None;
            ShadowUpdate::Redraw
        }
    }
}
pub(crate) struct StaticGeometry<'a> {
    pub(crate) revision: u64,
    pub(crate) palettes: &'a [Option<Arc<[Mat4]>>],
}

fn object_bounds(
    assets: &Assets,
    object: &PbrObject<'_>,
    joints: Option<&[Mat4]>,
) -> Option<MeshBounds> {
    // Outlines have their own padded screen bounds. Vertex deformations can
    // move paper and billboard vertices outside the source mesh bounds.
    if object.billboards || object.outline_only || object.outline || object.paper_motion.is_some() {
        return None;
    }
    let surface = assets.surface_data(object.material).map(|d| &d.params);
    if surface.is_some_and(|m| {
        m.billboard != astrae_assets::materials::Billboard::Disabled
            || m.fixed_size
            || m.point_size.is_some()
            || m.fov_override.is_some()
    }) {
        return None;
    }
    let mut bounds = assets
        .model_mesh_bounds(object.mesh, joints)?
        .transformed(object.transform);
    if let Some(surface) = surface {
        let padding = Vec3::splat(surface.grow.abs());
        bounds.min -= padding;
        bounds.max += padding;
    }
    if let Some(indent) = object.indent {
        let padding = Vec3::splat(indent.depth.abs());
        bounds.min -= padding;
        bounds.max += padding;
    }
    Some(bounds)
}

struct AuthoredEnvironment {
    source: Arc<EnvironmentMaps>,
    diffuse: wgpu::TextureView,
    specular: wgpu::TextureView,
    skybox: wgpu::TextureView,
}

pub struct PbrRenderer {
    surface_layout: wgpu::PipelineLayout,
    surface_pipelines: HashMap<(surface::PipelineKey, Option<Arc<str>>), wgpu::RenderPipeline>,
    fallback_array: wgpu::TextureView,
    pipelines: Pipelines,
    opaque_depth: Option<[wgpu::RenderPipeline; 2]>,
    reflection_pipelines: Pipelines,
    outline: outline::OutlinePass,
    contact_prepass: [wgpu::RenderPipeline; 2],
    surface_contact: [wgpu::RenderPipeline; 4],
    surface_shadow: [wgpu::RenderPipeline; 2],
    contact_depth: Option<wgpu::TextureView>,
    opaque_color: Option<wgpu::TextureView>,
    contact_fallback: wgpu::TextureView,
    contact_prepass_group: wgpu::BindGroup,
    cached_shadows: Option<ShadowKey>,
    shadow_faces: [ShadowLayer; SHADOW_LAYERS],
    cache_static_depth: bool,
    fixed_shadows: Vec<ShadowCaster>,
    shadow_draws: Vec<ShadowCaster>,
    animated_shadows: Vec<ShadowCaster>,
    synced_assets: Option<(u64, u64)>,
    static_instances: Option<(u64, u64)>,
    forward_group: Option<wgpu::BindGroup>,
    last_lights: Vec<LightSlot>,
    shadow_pipeline: wgpu::RenderPipeline,
    reveal_shadow_pipeline: wgpu::RenderPipeline,
    shadow_layers: Vec<wgpu::TextureView>,
    shadow_view: wgpu::TextureView,
    shadow_sampler: wgpu::Sampler,
    shadow_texture: wgpu::Texture,
    shadow_frame_group: wgpu::BindGroup,
    shadow_cameras: Vec<wgpu::Buffer>,
    shadow_groups: Vec<wgpu::BindGroup>,
    material_layout: wgpu::BindGroupLayout,
    frame_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    mip_sampler: wgpu::Sampler,
    camera_buffer: wgpu::Buffer,
    lights_buffer: wgpu::Buffer,
    geometry: InstanceBuffers,
    reflection_fallback: wgpu::TextureView,
    reflection_sampler: wgpu::Sampler,
    reflection: Option<ReflectionTarget>,
    reflection_camera_buffer: wgpu::Buffer,
    separate_reflection: Option<InstanceBuffers>,
    directional_shadow_buffer: wgpu::Buffer,
    authored_environment: Option<AuthoredEnvironment>,
    skybox_pipeline: wgpu::RenderPipeline,
    environment_view: wgpu::TextureView,
    environment_sampler: wgpu::Sampler,
    post: PostProcessor,
    detail: Option<detail::DetailPass>,
    motion: Option<motion::MotionPass>,
    motion_shader: wgpu::ShaderModule,
    depth: ForwardDepth,
    size: [u32; 2],
    meshes: HashMap<ModelMeshId, GpuMesh>,
    mesh_versions: HashMap<ModelMeshId, u64>,
    materials: HashMap<PbrMaterialId, GpuMaterial>,
    textures: HashMap<TextureId, GpuTexture>,
    mipmaps: mipmap::Mipmaps,
    fallback_white_srgb: GpuTexture,
    fallback_white_linear: GpuTexture,
}

/// Adjacent primitives of a rig often share a palette. Their borrowed joints
/// remain immutable throughout this upload, so one range serves all of them.
#[derive(Default)]
struct JointUpload<'a> {
    matrices: Vec<[[f32; 4]; 4]>,
    previous: Option<(&'a [Mat4], u32)>,
}

impl<'a> JointUpload<'a> {
    fn push(&mut self, joints: Option<&'a [Mat4]>) -> (u32, u32) {
        let Some(joints) = joints.filter(|joints| !joints.is_empty()) else {
            return (0, 0);
        };
        if let Some((last, base)) = self.previous
            && std::ptr::eq(last, joints)
        {
            return (base, 1);
        }
        let base = self.matrices.len() as u32;
        self.matrices
            .extend(joints.iter().map(Mat4::to_cols_array_2d));
        self.previous = Some((joints, base));
        (base, 1)
    }
}

impl PbrRenderer {
    /// Depth of the last forward pass, for overlays in the same viewport.
    pub fn scene_depth(&self) -> &wgpu::TextureView {
        &self.depth.sampled
    }

    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        if self.size == [width, height] {
            return;
        }
        self.size = [width, height];
        self.depth = ForwardDepth::new(&gpu.device, width, height);
        self.contact_depth = None;
        self.opaque_color = None;
        self.outline.reset_targets();
        self.detail = None;
        self.forward_group = None;
    }

    pub fn reset_temporal_history(&mut self) {
        self.post.reset_temporal_history();
        if let Some(motion) = &mut self.motion {
            motion.reset();
        }
    }

    pub fn render_into(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &PbrFrame<'_>,
    ) -> Result<()> {
        self.render_scene_into(gpu, assets, encoder, target, frame, true, None, None)
    }

    /// Reuse the current frame's light and shadow data for planar reflections.
    /// Render half-resolution HDR before opaque glass and post-processing.
    pub fn render_with_reflection(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &PbrFrame<'_>,
        reflected: &PbrFrame<'_>,
    ) -> Result<()> {
        self.render_scene_into(
            gpu,
            assets,
            encoder,
            target,
            frame,
            true,
            None,
            Some(reflected),
        )
    }

    fn create_forward_group(
        &self,
        gpu: &Gpu,
        camera: &wgpu::Buffer,
        contact_depth: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let reflection_view = self
            .reflection
            .as_ref()
            .map(|target| &target.color_view)
            .unwrap_or(&self.reflection_fallback);
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("PBR frame bind group"),
            layout: &self.frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.geometry.joints.as_entire_binding(),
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
                    resource: wgpu::BindingResource::TextureView(self.environment_bindings()[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::Sampler(&self.environment_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(self.environment_bindings()[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(self.environment_bindings()[2]),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: wgpu::BindingResource::Sampler(&self.shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::TextureView(
                        self.opaque_color
                            .as_ref()
                            .unwrap_or(&self.reflection_fallback),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(contact_depth),
                },
            ],
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn forward_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &PbrFrame<'_>,
        visible: &[bool],
        frame_group: &wgpu::BindGroup,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        lit: bool,
        opaque_copy: Option<&wgpu::TextureView>,
    ) {
        let first = if opaque_copy.is_some() {
            instances::Phase::Opaque
        } else {
            instances::Phase::All
        };
        for phase in
            std::iter::once(first).chain(opaque_copy.map(|_| instances::Phase::Transparent))
        {
            let resume = phase == instances::Phase::Transparent;
            if resume && let Some(copy) = opaque_copy {
                encoder.copy_texture_to_texture(
                    color.texture().as_image_copy(),
                    copy.texture().as_image_copy(),
                    copy.texture().size(),
                );
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("PBR forward pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: if resume {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(frame.clear)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: if resume {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(1.0)
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: if resume {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(0)
                        },
                        store: if phase == instances::Phase::Opaque {
                            wgpu::StoreOp::Store
                        } else {
                            wgpu::StoreOp::Discard
                        },
                    }),
                }),
                timestamp_writes: None,
                ..Default::default()
            });
            pass.set_viewport(0.0, 0.0, frame.viewport[0], frame.viewport[1], 0.0, 1.0);
            pass.set_vertex_buffer(1, self.geometry.instances.slice(..));
            pass.set_bind_group(0, frame_group, &[]);
            if frame.post.skybox && lit && !resume {
                pass.set_pipeline(&self.skybox_pipeline);
                pass.draw(0..3, 0..1);
            }
            self.draw_objects(
                &mut pass,
                frame,
                &self.geometry,
                visible,
                &self.pipelines,
                phase,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_scene_into(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &PbrFrame<'_>,
        lit: bool,
        geometry: Option<StaticGeometry<'_>>,
        reflected: Option<&PbrFrame<'_>>,
    ) -> Result<()> {
        self.sync_assets(gpu, assets);
        self.prepare_surface_pipelines(&gpu.device, frame, false);
        let render_size = [
            frame.viewport[0].round().max(1.0) as u32,
            frame.viewport[1].round().max(1.0) as u32,
        ];
        if self.size != render_size {
            self.resize(gpu, render_size[0], render_size[1]);
        }
        self.post.ensure(gpu, render_size);
        let mut camera_frame = *frame;
        // Use the same integral viewport as the attachments. The reusable
        // detail targets below can be larger than their active viewport.
        camera_frame.viewport = render_size.map(|n| n as f32);
        let output_size = [target.texture().width(), target.texture().height()];
        camera_frame.view_projection =
            self.post
                .view_projection(gpu, render_size, output_size, frame);
        let frame = &camera_frame;
        let instance_key = geometry
            .as_ref()
            .map(|geometry| (geometry.revision, assets.pbr_revision()));
        if instance_key.is_none() || self.static_instances != instance_key {
            self.geometry
                .upload(gpu, assets, frame, geometry.as_ref())?;
            self.static_instances = instance_key;
        }
        let frustum = Frustum::new(frame.view_projection);
        let visible: Vec<_> = self
            .geometry
            .bounds
            .iter()
            .map(|bounds| bounds.is_none_or(|b| frustum.intersects_bounds(b.min, b.max)))
            .collect();
        let contact_shadows = frame.active_contacts(lit);
        let mut proximity = false;
        let mut refract = false;
        for (obj, &visible) in frame.objects.iter().zip(&visible) {
            if visible
                && let Some(surface) = self
                    .materials
                    .get(&obj.material)
                    .and_then(|m| m.surface.as_ref())
            {
                proximity |= surface.proximity;
                refract |= surface.refraction;
            }
        }
        if refract && self.opaque_color.is_none() {
            self.opaque_color = Some(
                gpu.device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("Opaque colour for refraction"),
                        size: self.post.scene_view().texture().size(),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: HDR_FORMAT,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    })
                    .create_view(&Default::default()),
            );
            self.forward_group = None;
        }
        let need_depth = contact_shadows.is_some() || proximity;
        if need_depth && self.contact_depth.is_none() {
            self.contact_depth = Some(super::buffers::depth_view(
                &gpu.device,
                render_size[0],
                render_size[1],
            ));
            self.forward_group = None;
        }
        let mut camera = CameraUniform::forward(
            frame,
            lit,
            self.authored_environment.is_some(),
            contact_shadows,
        );
        // Restore a portion of texture bandwidth lost to mip selection at
        // the coarse raster size. Retain filtering on grazing surfaces.
        if frame.uses_temporal_aa() {
            camera.mip_bias = 0.75
                * (render_size[1] as f32 / output_size[1] as f32)
                    .log2()
                    .clamp(-1.0, 0.0);
        }
        camera.environment[3] = f32::from(refract);
        if proximity {
            camera.inverse_view_projection = frame.view_projection.inverse().to_cols_array_2d();
        }
        gpu.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&camera));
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
        // Dense prefix and a sentinel let small rooms stop after the last
        // active light. Never scan/upload a full block for a single lamp.
        let count = frame.lights.len().min(MAX_LIGHTS);
        let slots = (count + 1).min(MAX_LIGHTS);
        let mut changed = self.last_lights.len() != slots;
        self.last_lights.resize(slots, LightSlot::zeroed());
        if count < MAX_LIGHTS && self.last_lights[count].direction_kind[3] != -1.0 {
            self.last_lights[count].direction_kind[3] = -1.0;
            changed = true;
        }
        for (index, light) in frame.lights.iter().take(count).enumerate() {
            let mut shadow = [
                shadow_bases[index],
                0.,
                0.,
                f32::from(light.contact_shadows),
            ];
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
            let slot = LightSlot {
                position_range: light.position.extend(light.range).to_array(),
                direction_kind: light.direction.extend(kind).to_array(),
                color_intensity: [light.color.x, light.color.y, light.color.z, light.intensity],
                shadow,
                half_width: axes[0],
                half_height: axes[1],
            };
            if self.last_lights[index] != slot {
                changed = true;
                self.last_lights[index] = slot;
            }
        }
        if changed {
            gpu.queue.write_buffer(
                &self.lights_buffer,
                0,
                bytemuck::cast_slice(&self.last_lights),
            );
        }
        // Camera motion affects the forward pass, not the world-space shadow maps.
        let shadow_key = geometry
            .as_ref()
            .filter(|_| {
                !frame.objects.iter().any(|o| {
                    self.materials
                        .get(&o.material)
                        .and_then(|m| m.surface.as_ref())
                        .is_some_and(|s| s.camera_dependent && s.casts_shadows)
                })
            })
            .map(|geometry| ShadowKey {
                revision: geometry.revision,
                point: shadow_lights.clone(),
                directional: directional_shadow_light,
            });
        if lit && shadow_maps_dirty(self.cached_shadows.as_ref(), shadow_key.as_ref()) {
            if !shadow_lights.is_empty() || directional_shadow_light.is_some() {
                self.prepare_shadow_casters(frame.objects, geometry.is_some());
            }
            for (index, (_, light)) in shadow_lights.iter().enumerate() {
                for face in 0..SHADOW_FACES {
                    let matrix = point_face_matrix(light.position, light.range, face);
                    self.render_shadow_layer(
                        gpu,
                        encoder,
                        frame.objects,
                        index * SHADOW_FACES + face,
                        matrix,
                    );
                }
            }
            if let Some((_, light)) = directional_shadow_light {
                let matrix = directional_shadow_matrix(&light, frame.objects, &self.meshes);
                self.render_shadow_layer(
                    gpu,
                    encoder,
                    frame.objects,
                    DIRECTIONAL_SHADOW_LAYER,
                    matrix,
                );
            }
            self.cached_shadows = shadow_key;
        }
        if let Some(reflection) = reflected {
            let size = render_size.map(|pixels| (pixels / 2).max(1));
            let shared = std::ptr::eq(frame.objects, reflection.objects);
            // Reflections bind the main light buffer, even when the reflected
            // camera has its own object list. Classify that same set of lights.
            let reflected = PbrFrame {
                lights: frame.lights,
                ..*reflection
            };
            self.reflection_pass(gpu, assets, encoder, &reflected, size, shared)?;
        }
        if self.forward_group.is_none() {
            let depth = self
                .contact_depth
                .as_ref()
                .unwrap_or(&self.contact_fallback);
            self.forward_group = Some(self.create_forward_group(gpu, &self.camera_buffer, depth));
            if let Some(detail) = &mut self.detail {
                detail.group = None;
            }
        }
        let frame_group = self.forward_group.as_ref().unwrap();
        if need_depth {
            self.render_contact_prepass(
                encoder,
                frame,
                &visible,
                self.contact_depth
                    .as_ref()
                    .expect("contact depth is allocated"),
                &self.contact_prepass_group,
            );
        }
        self.forward_pass(
            encoder,
            frame,
            &visible,
            frame_group,
            self.post.scene_view(),
            &self.depth.target,
            lit,
            self.opaque_color.as_ref().filter(|_| refract),
        );
        self.outline.encode(
            gpu,
            encoder,
            assets,
            frame,
            &visible,
            frame_group,
            &self.geometry.instances,
            &self.meshes,
            self.post.scene_view(),
            &self.depth.sampled,
            render_size,
            render_size[1],
        );
        let motion = if frame.uses_temporal_aa() {
            let motion = self.motion.get_or_insert_with(|| {
                motion::MotionPass::new(
                    &gpu.device,
                    &self.motion_shader,
                    &self.frame_layout,
                    &self.material_layout,
                )
            });
            Some(motion.encode(
                gpu,
                encoder,
                assets,
                render_size,
                &self.depth.target,
                frame_group,
                &self.geometry.instances,
                frame.objects,
                &visible,
                &self.materials,
                &self.meshes,
            ))
        } else {
            if let Some(motion) = &mut self.motion {
                motion.reset();
            }
            None
        };
        self.post
            .composite(gpu, encoder, &self.depth.sampled, target, frame, motion);
        Ok(())
    }
}

fn next_instance_run<K: Copy + Eq>(
    draws: &mut std::iter::Peekable<impl Iterator<Item = (K, u32)>>,
    merge: bool,
) -> Option<(K, std::ops::Range<u32>)> {
    let (key, start) = draws.next()?;
    let mut end = start + 1;
    if merge {
        while draws.next_if_eq(&(key, end)).is_some() {
            end += 1;
        }
    }
    Some((key, start..end))
}

#[cfg(test)]
mod tests;
