//! SMAA 1x High, using the Bevy 0.20.1 shader and lookup data in `smaa/`.

use super::Gpu;
use wgpu::TextureFormat::*;

pub(crate) const COLOR_FORMAT: wgpu::TextureFormat = Rgba8UnormSrgb;

struct Targets {
    size: [u32; 2],
    color: wgpu::TextureView,
    edges: wgpu::TextureView,
    weights: wgpu::TextureView,
    stencil: wgpu::TextureView,
    groups: [wgpu::BindGroup; 4],
}

pub(crate) struct Smaa {
    pipelines: [wgpu::RenderPipeline; 4],
    sampler: wgpu::Sampler,
    metrics: wgpu::Buffer,
    search: wgpu::TextureView,
    area: wgpu::TextureView,
    targets: Option<Targets>,
}

impl Smaa {
    pub(crate) fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("SMAA 1x High shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("smaa/smaa.wgsl").into()),
        });
        let pipeline = |label, vertex, fragment, target_format, stencil, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: stencil,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let stencil_state = |compare, pass_op, write_mask| {
            let face = wgpu::StencilFaceState {
                compare,
                pass_op,
                ..Default::default()
            };
            Some(wgpu::DepthStencilState {
                format: Stencil8,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState {
                    front: face,
                    back: face,
                    read_mask: 1,
                    write_mask,
                },
                bias: Default::default(),
            })
        };
        let neighborhood = |blend| {
            pipeline(
                "SMAA neighborhood blending",
                "neighborhood_blending_vertex_main",
                "neighborhood_blending_fragment_main",
                format,
                None,
                blend,
            )
        };
        Self {
            pipelines: [
                pipeline(
                    "SMAA edge detection",
                    "edge_detection_vertex_main",
                    "luma_edge_detection_fragment_main",
                    Rg8Unorm,
                    stencil_state(
                        wgpu::CompareFunction::Always,
                        wgpu::StencilOperation::Replace,
                        1,
                    ),
                    None,
                ),
                pipeline(
                    "SMAA blending weights",
                    "blending_weight_calculation_vertex_main",
                    "blending_weight_calculation_fragment_main",
                    Rgba8Unorm,
                    stencil_state(
                        wgpu::CompareFunction::Equal,
                        wgpu::StencilOperation::Keep,
                        0,
                    ),
                    None,
                ),
                neighborhood(None),
                neighborhood(Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            ],
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("SMAA linear clamp sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            metrics: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("SMAA resolution uniform"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            search: upload(
                gpu,
                "SMAA search LUT",
                [64, 16],
                R8Unorm,
                1,
                include_bytes!("smaa/search.bin"),
            ),
            area: upload(
                gpu,
                "SMAA area LUT",
                [160, 560],
                Rg8Unorm,
                2,
                include_bytes!("smaa/area.bin"),
            ),
            targets: None,
        }
    }

    pub(crate) fn ensure(&mut self, gpu: &Gpu, size: [u32; 2]) {
        if self
            .targets
            .as_ref()
            .is_some_and(|targets| targets.size == size)
        {
            return;
        }
        let device = &gpu.device;
        let attachment = |label, format, view_formats, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent(size),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats,
            })
        };
        let sampled = wgpu::TextureUsages::TEXTURE_BINDING;
        let color_tex = attachment("SMAA color", COLOR_FORMAT, &[Rgba8Unorm], sampled);
        let color = color_tex.create_view(&Default::default());
        // Luma detection samples the gamma-encoded bytes; blending samples linear color.
        let gamma_color = color_tex.create_view(&wgpu::TextureViewDescriptor {
            format: Some(Rgba8Unorm),
            ..Default::default()
        });
        let edges =
            attachment("SMAA edges", Rg8Unorm, &[], sampled).create_view(&Default::default());
        let weights =
            attachment("SMAA weights", Rgba8Unorm, &[], sampled).create_view(&Default::default());
        let stencil = attachment(
            "SMAA edge mask",
            Stencil8,
            &[],
            wgpu::TextureUsages::empty(),
        )
        .create_view(&Default::default());
        let metrics = wgpu::BindGroupEntry {
            binding: 1,
            resource: self.metrics.as_entire_binding(),
        };
        let sampler = wgpu::BindGroupEntry {
            binding: 2,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        };
        fn texture(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            }
        }
        let group = |index: usize, entries| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("SMAA pass bind group"),
                layout: &self.pipelines[index].get_bind_group_layout(0),
                entries,
            })
        };
        let groups = [
            group(
                0,
                &[texture(0, &gamma_color), metrics.clone(), sampler.clone()],
            ),
            group(
                1,
                &[
                    metrics.clone(),
                    sampler.clone(),
                    texture(3, &edges),
                    texture(4, &self.search),
                    texture(5, &self.area),
                ],
            ),
            group(
                2,
                &[
                    texture(0, &color),
                    metrics.clone(),
                    sampler.clone(),
                    texture(6, &weights),
                ],
            ),
            group(
                3,
                &[texture(0, &color), metrics, sampler, texture(6, &weights)],
            ),
        ];
        let [w, h] = size.map(|coord| coord as f32);
        gpu.queue.write_buffer(
            &self.metrics,
            0,
            bytemuck::bytes_of(&[w.recip(), h.recip(), w, h]),
        );
        self.targets = Some(Targets {
            size,
            color,
            edges,
            weights,
            stencil,
            groups,
        });
    }

    pub(crate) fn input(&self) -> &wgpu::TextureView {
        &self
            .targets
            .as_ref()
            .expect("SMAA targets are allocated")
            .color
    }

    pub(crate) fn resolve(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        transparent: bool,
    ) {
        let t = self.targets.as_ref().expect("SMAA targets are allocated");
        let output = if transparent { 3 } else { 2 };
        for (index, label, view, preserve_color) in [
            (0, "SMAA edges", &t.edges, false),
            (1, "SMAA weights", &t.weights, false),
            (output, "SMAA neighborhood blending", target, transparent),
        ] {
            let stencil = (index < 2).then_some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.stencil,
                depth_ops: None,
                stencil_ops: Some(wgpu::Operations {
                    load: if index == 0 {
                        wgpu::LoadOp::Clear(0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: if index == 0 {
                        wgpu::StoreOp::Store
                    } else {
                        wgpu::StoreOp::Discard
                    },
                }),
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if preserve_color {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: stencil,
                ..Default::default()
            });
            pass.set_pipeline(&self.pipelines[index]);
            if index < 2 {
                pass.set_stencil_reference(1);
            }
            pass.set_bind_group(0, &t.groups[index], &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn extent([width, height]: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

fn upload(
    gpu: &Gpu,
    label: &str,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    channels: u32,
    bytes: &[u8],
) -> wgpu::TextureView {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent(size),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        texture.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size[0] * channels),
            rows_per_image: Some(size[1]),
        },
        extent(size),
    );
    texture.create_view(&Default::default())
}
