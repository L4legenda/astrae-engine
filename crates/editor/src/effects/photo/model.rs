//! Transparent 3D previews use the same mesh, skin matrices and lighting
//! as the final layer rasterizer. Geometry and textures stay on the device
//! for the life of the selected model, including across separate gestures.
use crate::model_preview::Drawable;
use astrae_assets::{
    Assets,
    model::{AlphaMode, ModelVertex},
};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};
use wgpu::util::{BufferInitDescriptor, DeviceExt};

pub(super) fn pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("../../shaders/image_model.wgsl"));
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor{
        label:Some("Image reference preview"),
        layout:None,
        vertex:wgpu::VertexState{
            module:&shader,entry_point:Some("vertex"),compilation_options:Default::default(),
            buffers:&[Some(wgpu::VertexBufferLayout{
                array_stride:size_of::<ModelVertex>() as u64,
                step_mode:wgpu::VertexStepMode::Vertex,
                attributes:&wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x2,3=>Uint16x4,4=>Float32x4,5=>Float32x4],
            })],
        },
        primitive:Default::default(),
        depth_stencil:Some(wgpu::DepthStencilState{
            format:wgpu::TextureFormat::Depth32Float,
            depth_write_enabled:Some(true),depth_compare:Some(wgpu::CompareFunction::Greater),
            stencil:Default::default(),bias:Default::default(),
        }),
        multisample:Default::default(),
        fragment:Some(wgpu::FragmentState{
            module:&shader,entry_point:Some("fragment"),compilation_options:Default::default(),
            targets:&[Some(wgpu::ColorTargetState{
                format:wgpu::TextureFormat::Rgba8Unorm,
                blend:Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask:wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask:None,cache:None,
    })
}

struct Mesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}
struct Part {
    mesh: Arc<Mesh>,
    group: wgpu::BindGroup,
    params: wgpu::Buffer,
    joints: wgpu::Buffer,
}
pub struct Scene {
    pub assets: Assets,
    parts: OnceLock<Vec<Part>>,
}
impl Scene {
    pub fn new(assets: Assets) -> Self {
        Self {
            assets,
            parts: OnceLock::new(),
        }
    }

    fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipeline: &wgpu::RenderPipeline,
        draws: &[Drawable],
    ) -> Vec<Part> {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = pipeline.get_bind_group_layout(0);
        let mut meshes = HashMap::new();
        let mut textures = HashMap::new();
        draws
            .iter()
            .map(|draw| {
                let mesh = meshes
                    .entry(draw.mesh)
                    .or_insert_with(|| {
                        let mesh = self.assets.model_mesh(draw.mesh);
                        let buffer = |contents: &[u8], usage| {
                            device.create_buffer_init(&BufferInitDescriptor {
                                label: Some("Image reference mesh"),
                                contents,
                                usage,
                            })
                        };
                        Arc::new(Mesh {
                            vertices: buffer(
                                bytemuck::cast_slice(&mesh.vertices),
                                wgpu::BufferUsages::VERTEX,
                            ),
                            indices: buffer(
                                bytemuck::cast_slice(&mesh.indices),
                                wgpu::BufferUsages::INDEX,
                            ),
                            count: mesh.indices.len() as u32,
                        })
                    })
                    .clone();
                let material = self.assets.pbr_material(draw.material);
                let view = textures
                    .entry(material.base_color_texture)
                    .or_insert_with(|| {
                        let image = material
                            .base_color_texture
                            .map(|id| self.assets.texture(id));
                        let (width, height, pixels) = image.map_or((1, 1, &[255u8; 4][..]), |i| {
                            (i.width, i.height, i.rgba.as_slice())
                        });
                        device
                            .create_texture_with_data(
                                queue,
                                &wgpu::TextureDescriptor {
                                    label: Some("Image reference material"),
                                    size: wgpu::Extent3d {
                                        width,
                                        height,
                                        depth_or_array_layers: 1,
                                    },
                                    mip_level_count: 1,
                                    sample_count: 1,
                                    dimension: wgpu::TextureDimension::D2,
                                    format: wgpu::TextureFormat::Rgba8Unorm,
                                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                                    view_formats: &[],
                                },
                                wgpu::util::TextureDataOrder::LayerMajor,
                                pixels,
                            )
                            .create_view(&Default::default())
                    });
                let buffer = |size, usage| {
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("Image reference pose"),
                        size,
                        usage: wgpu::BufferUsages::COPY_DST | usage,
                        mapped_at_creation: false,
                    })
                };
                let params = buffer(
                    size_of::<[[f32; 4]; 12]>() as u64,
                    wgpu::BufferUsages::UNIFORM,
                );
                let joints = buffer(
                    draw.joints.as_ref().map_or(1, Vec::len).max(1) as u64 * 64,
                    wgpu::BufferUsages::STORAGE,
                );
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Image reference"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: params.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: joints.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                    ],
                });
                Part {
                    mesh,
                    group,
                    params,
                    joints,
                }
            })
            .collect()
    }
}

pub struct Frame {
    pub scene: Arc<Scene>,
    pub draws: Vec<Drawable>,
}

pub(super) struct Target {
    pub opacity: f32,
    pub next: Option<Frame>,
    depth: Option<wgpu::TextureView>,
}
impl Target {
    pub fn new(opacity: f32) -> Self {
        Self {
            opacity,
            next: None,
            depth: None,
        }
    }

    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        texture: &wgpu::Texture,
        size: [u32; 2],
    ) {
        let Some(Frame { scene, draws }) = self.next.take() else {
            return;
        };
        let depth = self.depth.get_or_insert_with(|| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("Image reference depth"),
                    size: texture.size(),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        });
        let parts = scene
            .parts
            .get_or_init(|| scene.upload(device, queue, pipeline, &draws));
        let view = texture.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Image reference"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        let [w, h] = size.map(|n| n as f32);
        for (part, draw) in parts.iter().zip(draws) {
            let material = scene.assets.pbr_material(draw.material);
            let mut params = [[0.; 4]; 12];
            params[..4].copy_from_slice(&draw.transform.to_cols_array_2d());
            params[4..8].copy_from_slice(&draw.transform.inverse().transpose().to_cols_array_2d());
            params[8] = material.base_color;
            params[9][..3].copy_from_slice(&material.emissive);
            params[9][3] = f32::from(material.unlit);
            params[10] = [2. / w, 2. / h, 0.02 / w.max(h), 0.];
            params[11][0] = f32::from(
                material
                    .base_color_texture
                    .is_some_and(|id| scene.assets.texture(id).srgb),
            );
            params[11][1] = f32::from(matches!(
                material.alpha_mode,
                AlphaMode::Blend | AlphaMode::Add
            ));
            if let Some(joints) = draw.joints
                && !joints.is_empty()
            {
                let matrices: Vec<_> = joints
                    .into_iter()
                    .map(|joint| (draw.transform * joint).to_cols_array())
                    .collect();
                queue.write_buffer(&part.joints, 0, bytemuck::cast_slice(&matrices));
                params[10][3] = matrices.len() as f32;
            }
            queue.write_buffer(&part.params, 0, bytemuck::cast_slice(&params));
            pass.set_bind_group(0, &part.group, &[]);
            pass.set_vertex_buffer(0, part.mesh.vertices.slice(..));
            pass.set_index_buffer(part.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..part.mesh.count, 0, 0..1);
        }
    }
}
