mod measurement;
mod prepare;

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use astrae_assets::{Assets, MaterialId, MeshId, Vertex};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

pub use measurement::{Capture, Timestamps};
use prepare::{Batch, Prepared, StaticBatch};
pub use prepare::{Frame, FrameStats, RenderObject, RenderOptions};

pub const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.025,
    g: 0.037,
    b: 0.061,
    a: 1.0,
};
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const VERTEX_LAYOUT: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
const INSTANCE_LAYOUT: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4
];
const INSTANCE_BYTES: u64 = size_of::<[[f32; 4]; 4]>() as u64;

pub fn vulkan_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    pub async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        profile: bool,
    ) -> Result<Self> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                force_fallback_adapter: false,
            })
            .await
            .context("selecting a Vulkan adapter")?;
        let mut required_features = wgpu::Features::empty();
        if profile && adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            required_features |= wgpu::Features::TIMESTAMP_QUERY;
        }
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Astrae GPU"),
                required_features,
                ..Default::default()
            })
            .await
            .context("creating the Vulkan device")?;
        Ok(Self {
            adapter,
            device,
            queue,
        })
    }

    pub fn encoder(&self) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Astrae frame commands"),
            })
    }

    pub fn wait(&self, submission: Option<wgpu::SubmissionIndex>) -> Result<()> {
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: submission,
                timeout: Some(Duration::from_secs(30)),
            })
            .context("waiting for GPU work")?;
        Ok(())
    }
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_projection: [[f32; 4]; 4],
    light_direction: [f32; 4],
    light_color: [f32; 4],
}

struct StaticScene {
    instances: wgpu::Buffer,
    groups: Vec<StaticBatch>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EditorShading {
    Wire,
    Solid,
    Material,
    #[default]
    Lit,
}

struct WireEdges {
    indices: wgpu::Buffer,
    count: u32,
}

struct EditorPipelines {
    wire: wgpu::RenderPipeline,
    solid: wgpu::RenderPipeline,
    material: wgpu::RenderPipeline,
    edges: HashMap<MeshId, WireEdges>,
}

pub struct Renderer {
    pipeline: wgpu::RenderPipeline,
    editor: Option<EditorPipelines>,
    camera: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
    material_layout: wgpu::BindGroupLayout,
    meshes: HashMap<MeshId, GpuMesh>,
    materials: HashMap<MaterialId, wgpu::BindGroup>,
    depth: wgpu::TextureView,
    instances: wgpu::Buffer,
    static_scene: Option<StaticScene>,
    static_active: bool,
    prepared: Prepared,
    moving: Prepared,
}

impl Renderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, width: u32, height: u32) -> Self {
        Self::with_editor(gpu, format, width, height, false)
    }

    pub fn new_editor(gpu: &Gpu, format: wgpu::TextureFormat, width: u32, height: u32) -> Self {
        Self::with_editor(gpu, format, width, height, true)
    }

    fn with_editor(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        editor: bool,
    ) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Opaque forward shader"),
            source: wgpu::ShaderSource::Wgsl(
                if editor {
                    concat!(
                        include_str!("forward.wgsl"),
                        include_str!("editor_shading.wgsl")
                    )
                } else {
                    include_str!("forward.wgsl")
                }
                .into(),
            ),
        });
        let uniform_layout = |label, visibility| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            })
        };
        let camera_layout =
            uniform_layout("Frame uniforms layout", wgpu::ShaderStages::VERTEX_FRAGMENT);
        let material_layout = uniform_layout("Material layout", wgpu::ShaderStages::FRAGMENT);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Opaque pipeline layout"),
            bind_group_layouts: &[Some(&camera_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let pipeline = |fragment, wire| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Opaque forward pipeline"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[
                        wgpu::VertexBufferLayout {
                            array_stride: size_of::<Vertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &VERTEX_LAYOUT,
                        },
                        wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &INSTANCE_LAYOUT,
                        },
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: if wire {
                        wgpu::PrimitiveTopology::LineList
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    cull_mode: (!wire).then_some(wgpu::Face::Back),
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
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Frame uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = uniform_group(device, &camera_layout, &camera);
        Self {
            pipeline: pipeline("fs_main", false),
            editor: editor.then(|| EditorPipelines {
                wire: pipeline("fs_wire", true),
                solid: pipeline("fs_solid", false),
                material: pipeline("fs_material", false),
                edges: HashMap::new(),
            }),
            camera,
            camera_group,
            material_layout,
            meshes: HashMap::new(),
            materials: HashMap::new(),
            depth: depth_view(device, width, height),
            instances: instance_buffer(device, INSTANCE_BYTES),
            static_scene: None,
            static_active: false,
            prepared: Prepared::default(),
            moving: Prepared::default(),
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        self.depth = depth_view(&gpu.device, width, height);
    }

    pub fn upload(&mut self, gpu: &Gpu, assets: &Assets, objects: &[RenderObject]) {
        for key in objects.iter().map(RenderObject::key) {
            self.meshes.entry(key.mesh).or_insert_with(|| {
                let mesh = assets.mesh(key.mesh);
                let vertices = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("Mesh vertices"),
                        contents: bytemuck::cast_slice(&mesh.vertices),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                let indices = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("Mesh indices"),
                        contents: bytemuck::cast_slice(&mesh.indices),
                        usage: wgpu::BufferUsages::INDEX,
                    });
                GpuMesh {
                    vertices,
                    indices,
                    index_count: mesh.indices.len() as u32,
                }
            });
            self.materials.entry(key.material).or_insert_with(|| {
                let [r, g, b] = assets.material(key.material).base_color;
                let color = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("Material base color"),
                        contents: bytemuck::bytes_of(&[r, g, b, 1.0]),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
                uniform_group(&gpu.device, &self.material_layout, &color)
            });
        }
    }

    pub fn prepare(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        options: RenderOptions,
    ) -> Result<FrameStats> {
        validate_instance_count(gpu, frame.objects.len())?;
        let stats = self
            .prepared
            .build(frame.view_projection, &frame.objects, options);
        write_instances(gpu, &mut self.instances, &self.prepared);
        self.static_active = false;
        self.write_uniforms(gpu, frame);
        Ok(stats)
    }

    /// Upload scene objects that remain fixed across frames. Rebuild when they change.
    pub fn upload_static(&mut self, gpu: &Gpu, assets: &Assets, frame: &Frame) -> Result<()> {
        validate_instance_count(gpu, frame.objects.len())?;
        self.upload(gpu, assets, &frame.objects);
        let mut prepared = Prepared::default();
        let groups = prepared.build_static(frame);
        let instances = if prepared.instances.is_empty() {
            instance_buffer(&gpu.device, INSTANCE_BYTES)
        } else {
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Static instance transforms"),
                    contents: bytemuck::cast_slice(&prepared.instances),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        };
        self.static_scene = Some(StaticScene { instances, groups });
        self.static_active = false;
        self.prepared.batches.clear();
        Ok(())
    }

    /// Prepare uploaded static batches using the frame's camera and light.
    pub fn prepare_static(&mut self, gpu: &Gpu, frame: &Frame) -> Result<FrameStats> {
        let scene = self
            .static_scene
            .as_ref()
            .context("upload the static scene before rendering")?;
        let stats = self
            .prepared
            .select_static(frame.view_projection, &scene.groups);
        self.static_active = true;
        self.write_uniforms(gpu, frame);
        Ok(stats)
    }

    /// Keep static instances resident and stream only the moving objects.
    /// Upload the meshes and materials for both sets before drawing.
    pub fn prepare_mixed(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        moving: &[RenderObject],
    ) -> Result<FrameStats> {
        validate_instance_count(gpu, moving.len())?;
        let static_stats = self.prepare_static(gpu, frame)?;
        let moving_stats =
            self.moving
                .build(frame.view_projection, moving, RenderOptions::default());
        write_instances(gpu, &mut self.instances, &self.moving);
        Ok(FrameStats {
            submitted: static_stats.submitted + moving_stats.submitted,
            draws: static_stats.draws + moving_stats.draws,
        })
    }

    fn write_uniforms(&self, gpu: &Gpu, frame: &Frame) {
        let uniforms = Uniforms {
            view_projection: frame.view_projection.to_cols_array_2d(),
            light_direction: frame.light_direction.extend(0.0).to_array(),
            light_color: frame.light_color.extend(0.0).to_array(),
        };
        gpu.queue
            .write_buffer(&self.camera, 0, bytemuck::bytes_of(&uniforms));
    }

    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        self.encode_with_clear(encoder, color, timestamp_writes, CLEAR_COLOR);
    }

    pub fn prepare_wire_edges(&mut self, gpu: &Gpu, assets: &Assets, frame: &Frame) {
        let editor = self.editor.as_mut().expect("editor renderer");
        for object in &frame.objects {
            let mesh = object.key().mesh;
            editor.edges.entry(mesh).or_insert_with(|| {
                let mut unique = std::collections::HashSet::new();
                let mut edges = Vec::new();
                for triangle in assets.mesh(mesh).indices.chunks_exact(3) {
                    let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
                    for (a, b) in [(a, b), (b, c), (c, a)] {
                        if a != b && unique.insert((a.min(b), a.max(b))) {
                            edges.extend([a, b]);
                        }
                    }
                }
                WireEdges {
                    count: edges.len() as u32,
                    indices: gpu
                        .device
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("Editor mesh edges"),
                            contents: bytemuck::cast_slice(&edges),
                            usage: wgpu::BufferUsages::INDEX,
                        }),
                }
            });
        }
    }

    pub fn encode_editor(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        shading: EditorShading,
    ) {
        if shading == EditorShading::Lit {
            self.encode_with_clear(encoder, color, None, wgpu::Color::TRANSPARENT);
            return;
        }
        let editor = self.editor.as_ref().expect("editor renderer");
        let static_scene = self.static_scene.as_ref().expect("editor scene uploaded");
        let mut pass = self.begin_pass(encoder, color, None, wgpu::Color::TRANSPARENT);
        let pipeline = match shading {
            EditorShading::Wire => &editor.wire,
            EditorShading::Solid => &editor.solid,
            EditorShading::Material => &editor.material,
            EditorShading::Lit => unreachable!(),
        };
        pass.set_pipeline(pipeline);
        if shading == EditorShading::Wire {
            pass.set_vertex_buffer(1, static_scene.instances.slice(..));
            for batch in &self.prepared.batches {
                let edge = &editor.edges[&batch.key.mesh];
                if edge.count == 0 {
                    continue;
                }
                pass.set_vertex_buffer(0, self.meshes[&batch.key.mesh].vertices.slice(..));
                pass.set_index_buffer(edge.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_bind_group(1, &self.materials[&batch.key.material], &[]);
                pass.draw_indexed(0..edge.count, 0, batch.start..batch.end);
            }
        } else {
            self.draw_batches(&mut pass, &static_scene.instances, &self.prepared.batches);
        }
    }

    #[inline]
    fn encode_with_clear(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
        clear: wgpu::Color,
    ) {
        let mut pass = self.begin_pass(encoder, color, timestamp_writes, clear);
        let instances = if self.static_active {
            &self.static_scene.as_ref().unwrap().instances
        } else {
            &self.instances
        };
        self.draw_batches(&mut pass, instances, &self.prepared.batches);
    }

    /// Encode a frame prepared by `prepare_mixed` using one depth buffer and render pass.
    pub fn encode_mixed(&self, encoder: &mut wgpu::CommandEncoder, color: &wgpu::TextureView) {
        let mut pass = self.begin_pass(encoder, color, None, CLEAR_COLOR);
        let scene = self
            .static_scene
            .as_ref()
            .expect("prepare a mixed frame before encoding");
        self.draw_batches(&mut pass, &scene.instances, &self.prepared.batches);
        if !self.moving.batches.is_empty() {
            self.draw_batches(&mut pass, &self.instances, &self.moving.batches);
        }
    }

    #[inline]
    fn begin_pass<'encoder>(
        &self,
        encoder: &'encoder mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
        clear: wgpu::Color,
    ) -> wgpu::RenderPass<'encoder> {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Opaque forward pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes,
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.camera_group, &[]);
        pass
    }

    #[inline]
    fn draw_batches(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        instances: &wgpu::Buffer,
        batches: &[Batch],
    ) {
        pass.set_vertex_buffer(1, instances.slice(..));
        let mut bound_mesh = None;
        let mut bound_material = None;
        let mut index_count = 0;
        for batch in batches {
            if bound_mesh != Some(batch.key.mesh) {
                let mesh = &self.meshes[&batch.key.mesh];
                index_count = mesh.index_count;
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                bound_mesh = Some(batch.key.mesh);
            }
            if bound_material != Some(batch.key.material) {
                pass.set_bind_group(1, &self.materials[&batch.key.material], &[]);
                bound_material = Some(batch.key.material);
            }
            pass.draw_indexed(0..index_count, 0, batch.start..batch.end);
        }
    }
}

fn write_instances(gpu: &Gpu, buffer: &mut wgpu::Buffer, prepared: &Prepared) {
    let bytes = bytemuck::cast_slice(&prepared.instances);
    let required = bytes.len() as u64;
    if required > buffer.size() {
        let capacity = required
            .next_power_of_two()
            .min(gpu.device.limits().max_buffer_size);
        *buffer = instance_buffer(&gpu.device, capacity);
    }
    if required != 0 {
        gpu.queue.write_buffer(buffer, 0, bytes);
    }
}

fn validate_instance_count(gpu: &Gpu, count: usize) -> Result<()> {
    let count = u64::try_from(count)?;
    ensure!(
        count <= gpu.device.limits().max_buffer_size / INSTANCE_BYTES
            && count <= u64::from(u32::MAX),
        "scene exceeds the GPU's instance buffer capacity"
    );
    Ok(())
}

fn uniform_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    })
}

fn instance_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Reusable instance buffer"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Forward depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    depth.create_view(&Default::default())
}
