//! HDR post-processing chain for the PBR renderer.

use bytemuck::{Pod, Zeroable};

use super::gpu::Gpu;
use super::pbr::{AntiAliasing, Tonemap};
use super::smaa::{self, Smaa};
use super::taa::{TemporalAa, UPSCALE_FORMAT};
use glam::Mat4;

pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostUniform {
    exposure_tonemap: [f32; 4],
    grading: [f32; 4],
    tint: [f32; 4],
    effects: [f32; 4],
    camera: [f32; 4],
    size: [f32; 4],
    view_projection: [[f32; 4]; 4],
    inv_view_projection: [[f32; 4]; 4],
    detail_rect: [f32; 4],
    detail_output: [f32; 4],
    reveal_sphere: [f32; 4],
    reveal_screen: [f32; 4],
}

struct Targets {
    size: [u32; 2],
    _scene_texture: wgpu::Texture,
    scene_view: wgpu::TextureView,
    _bloom_texture: wgpu::Texture,
    bloom_view: wgpu::TextureView,
    _ao_texture: wgpu::Texture,
    ao_view: wgpu::TextureView,
}

pub(crate) struct PostProcessor {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buffer: wgpu::Buffer,
    detail_buffer: wgpu::Buffer,
    frame_uniform: PostUniform,
    stable_projection: Mat4,
    extract_pipeline: wgpu::RenderPipeline,
    ssao_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    composite_over_pipeline: wgpu::RenderPipeline,
    composite_detail_pipeline: wgpu::RenderPipeline,
    composite_smaa_pipeline: wgpu::RenderPipeline,
    upscale_input_pipeline: wgpu::RenderPipeline,
    smaa: Option<Smaa>,
    taa: Option<TemporalAa>,
    fallback_ao: wgpu::TextureView,
    _fallback_black: wgpu::Texture,
    fallback_black: wgpu::TextureView,
    targets: Option<Targets>,
}

impl PostProcessor {
    pub(crate) fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("PBR post shader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("post.wgsl"), "\n", include_str!("reveal.wgsl")).into(),
            ),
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
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("PBR post layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                texture_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("PBR post pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |label: &str,
                        entry: &str,
                        target: wgpu::TextureFormat,
                        blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let extract_pipeline = pipeline("PBR bloom extract", "fs_extract", HDR_FORMAT, None);
        let ssao_pipeline = pipeline("PBR SSAO", "fs_ssao", AO_FORMAT, None);
        let composite_pipeline = pipeline("PBR composite", "fs_composite", format, None);
        let composite_over_pipeline = pipeline(
            "PBR composite over target",
            "fs_composite",
            format,
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        );
        let composite_smaa_pipeline = pipeline(
            "PBR composite for SMAA",
            "fs_composite",
            smaa::COLOR_FORMAT,
            None,
        );
        let upscale_input_pipeline = pipeline(
            "PBR perceptual input for temporal upscaling",
            "fs_upscale_input",
            UPSCALE_FORMAT,
            None,
        );
        let composite_detail_pipeline = pipeline(
            "PBR native detail",
            "fs_detail",
            format,
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        );
        let detail_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Native detail post uniform"),
            size: size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR post uniform"),
            size: size_of::<PostUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("PBR post sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let fallback = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR post fallback AO"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: AO_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        fallback_ao_write(gpu, &fallback);
        let fallback_ao = fallback.create_view(&Default::default());
        let fallback_black = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR post fallback black"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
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
                texture: &fallback_black,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0u8; 8],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let fallback_black_view = fallback_black.create_view(&Default::default());
        Self {
            format,
            layout,
            sampler,
            uniform_buffer,
            detail_buffer,
            frame_uniform: PostUniform::zeroed(),
            stable_projection: Mat4::IDENTITY,
            composite_detail_pipeline,
            extract_pipeline,
            ssao_pipeline,
            composite_pipeline,
            composite_over_pipeline,
            composite_smaa_pipeline,
            upscale_input_pipeline,
            smaa: None,
            taa: None,
            fallback_ao,
            _fallback_black: fallback_black,
            fallback_black: fallback_black_view,
            targets: None,
        }
    }

    /// Ensure scene/bloom/AO targets exist for `size` (full-resolution pixels).
    pub(crate) fn ensure(&mut self, gpu: &Gpu, size: [u32; 2]) {
        let size = [size[0].max(1), size[1].max(1)];
        if self
            .targets
            .as_ref()
            .is_some_and(|targets| targets.size == size)
        {
            return;
        }
        let device = &gpu.device;
        let scene = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR scene HDR target"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let bloom_size = [(size[0] / 2).max(1), (size[1] / 2).max(1)];
        let bloom = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR bloom target"),
            size: wgpu::Extent3d {
                width: bloom_size[0],
                height: bloom_size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let ao = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("PBR SSAO target"),
            size: wgpu::Extent3d {
                width: (size[0] / 2).max(1),
                height: (size[1] / 2).max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: AO_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        self.targets = Some(Targets {
            size,
            scene_view: scene.create_view(&Default::default()),
            _scene_texture: scene,
            bloom_view: bloom.create_view(&Default::default()),
            _bloom_texture: bloom,
            ao_view: ao.create_view(&Default::default()),
            _ao_texture: ao,
        });
    }

    pub(crate) fn reset_temporal_history(&mut self) {
        if let Some(taa) = &mut self.taa {
            taa.reset();
        }
    }

    pub(crate) fn view_projection(
        &mut self,
        gpu: &Gpu,
        size: [u32; 2],
        output: [u32; 2],
        frame: &super::pbr::PbrFrame<'_>,
    ) -> Mat4 {
        self.stable_projection = frame.view_projection;
        if !frame.uses_temporal_aa() {
            self.reset_temporal_history();
            return frame.view_projection;
        }
        if self
            .taa
            .as_ref()
            .is_some_and(|aa| aa.upscaling() != (size != output))
        {
            self.taa = None;
        }
        self.taa
            .get_or_insert_with(|| TemporalAa::new(gpu, size, output, self.format))
            .jitter(gpu, size, output, frame)
    }

    pub(crate) fn scene_view(&self) -> &wgpu::TextureView {
        &self
            .targets
            .as_ref()
            .expect("post targets must be ensured before rendering")
            .scene_view
    }

    fn bind_group(
        &self,
        device: &wgpu::Device,
        uniform: &wgpu::Buffer,
        scene: &wgpu::TextureView,
        bloom: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        ao: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("PBR post bind group"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(scene),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(bloom),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(ao),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Run bloom extraction, SSAO and the final tonemap/composite pass into
    /// `target` (the caller's final LDR target).
    pub(crate) fn composite(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        target: &wgpu::TextureView,
        frame: &super::pbr::PbrFrame<'_>,
        motion: Option<&wgpu::TextureView>,
    ) {
        let targets = self
            .targets
            .as_ref()
            .expect("post targets must be ensured before compositing");
        let size = targets.size;
        let post = frame.post;
        // Grade once per shaded pixel. With a larger output, reconstruct
        // after grading so bloom, AO and tone mapping stay at scene resolution.
        let mut upscale = None;
        let mut source = targets.scene_view.clone();
        if let (Some(taa), Some(motion)) = (&mut self.taa, motion) {
            let intermediate = taa.intermediate();
            if taa.upscaling() {
                upscale = Some(intermediate);
            } else {
                taa.resolve(gpu, encoder, &source, depth, frame, motion, &intermediate);
                source = intermediate;
            }
        }
        let exposure_tonemap = [
            post.exposure.max(0.0),
            match post.tonemap {
                Tonemap::Aces => 0.0,
                Tonemap::AgX => 1.0,
                Tonemap::Linear => 2.0,
            },
            post.saturation.max(0.0),
            post.contrast.max(0.0),
        ];
        let grading = [
            post.gamma.max(1e-3),
            post.bloom_intensity.max(0.0),
            post.bloom_threshold,
            post.bloom_softness.max(0.0),
        ];
        let tint = [
            post.tint[0].max(0.0),
            post.tint[1].max(0.0),
            post.tint[2].max(0.0),
            f32::from(post.deband_dither),
        ];
        let effects = [
            post.ao_strength.clamp(0.0, 1.0),
            post.ao_radius.max(1e-4),
            post.ao_bias.max(0.0),
            frame.time,
        ];
        let mut uniform = PostUniform {
            exposure_tonemap,
            grading,
            tint,
            effects,
            camera: [
                frame.camera_position.x,
                frame.camera_position.y,
                frame.camera_position.z,
                if upscale.is_some() {
                    -1.0
                } else {
                    f32::from(post.anti_aliasing == AntiAliasing::Fxaa)
                },
            ],
            size: [
                size[0] as f32,
                size[1] as f32,
                1.0 / size[0] as f32,
                1.0 / size[1] as f32,
            ],
            view_projection: frame.view_projection.to_cols_array_2d(),
            inv_view_projection: frame.view_projection.inverse().to_cols_array_2d(),
            detail_rect: [0.0; 4],
            detail_output: [0.0; 4],
            reveal_sphere: [0.0; 4],
            reveal_screen: [0.0; 4],
        };
        if let Some(wave) = frame.reveal() {
            uniform.reveal_sphere = wave.origin.extend(wave.extent).to_array();
            // World reconstruction uses the jittered depth projection, but
            // screen-space particles must not follow the TAA sample pattern.
            let clip = self.stable_projection * wave.origin.extend(1.0);
            let ndc = clip.truncate() / clip.w.max(1e-5);
            uniform.reveal_screen = [
                0.5 + ndc.x * 0.5,
                0.5 - ndc.y * 0.5,
                wave.progress,
                size[0] as f32 / size[1] as f32,
            ];
        }
        self.frame_uniform = uniform;
        gpu.queue
            .write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniform));

        let source_group = self.bind_group(
            &gpu.device,
            &self.uniform_buffer,
            &source,
            &self.fallback_black,
            depth,
            &self.fallback_ao,
        );
        let bloom = post.bloom_intensity > 0.001;
        let ssao = effects[0] > 0.001;
        if bloom {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("PBR bloom extract pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.bloom_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.extract_pipeline);
            pass.set_bind_group(0, &source_group, &[]);
            pass.draw(0..3, 0..1);
        }
        if ssao {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("PBR SSAO pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.ao_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.ssao_pipeline);
            pass.set_bind_group(0, &source_group, &[]);
            pass.draw(0..3, 0..1);
        }
        let ao_view = if ssao {
            &targets.ao_view
        } else {
            &self.fallback_ao
        };
        let composite_group = self.bind_group(
            &gpu.device,
            &self.uniform_buffer,
            &source,
            &targets.bloom_view,
            depth,
            ao_view,
        );
        let smaa = if post.anti_aliasing == AntiAliasing::Smaa {
            let smaa = self.smaa.get_or_insert_with(|| Smaa::new(gpu, self.format));
            smaa.ensure(gpu, size);
            Some(smaa)
        } else {
            None
        };
        let transparent = post.transparent_background;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("PBR composite pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: smaa
                    .as_ref()
                    .map_or(upscale.as_ref().unwrap_or(target), |aa| aa.input()),
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: if transparent && smaa.is_none() {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_pipeline(if upscale.is_some() {
            &self.upscale_input_pipeline
        } else if smaa.is_some() {
            &self.composite_smaa_pipeline
        } else if transparent {
            &self.composite_over_pipeline
        } else {
            &self.composite_pipeline
        });
        pass.set_bind_group(0, &composite_group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        if let Some(smaa) = smaa {
            smaa.resolve(encoder, target, transparent);
        } else if let (Some(input), Some(taa), Some(motion)) = (upscale, &mut self.taa, motion) {
            taa.resolve(gpu, encoder, &input, depth, frame, motion, target);
        }
    }

    /// Reuse the full frame's exposure, bloom and ambient occlusion. A separate
    /// uniform keeps both passes valid in the same command buffer.
    pub(crate) fn composite_detail(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        output: &wgpu::TextureView,
        region: super::pbr::detail::Region,
    ) {
        let targets = self
            .targets
            .as_ref()
            .expect("base frame must be rendered first");
        let [x, y, w, h] = region.rect;
        let mut uniform = self.frame_uniform;
        uniform.detail_rect = region.rect.map(|n| n as f32);
        uniform.detail_output = [
            output.texture().width() as f32,
            output.texture().height() as f32,
            region.opacity,
            region.scale as f32,
        ];
        uniform.camera[3] = region.filter;
        if uniform.reveal_sphere[3] > 0.0 {
            // The native detail replay does not jitter its geometry.
            uniform.inv_view_projection = self.stable_projection.inverse().to_cols_array_2d();
        }
        gpu.queue
            .write_buffer(&self.detail_buffer, 0, bytemuck::bytes_of(&uniform));
        let group = self.bind_group(
            &gpu.device,
            &self.detail_buffer,
            scene,
            &targets.bloom_view,
            depth,
            &targets.ao_view,
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Blend native detail into scaled scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(&self.composite_detail_pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn fallback_ao_write(gpu: &Gpu, texture: &wgpu::Texture) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &[255u8, 255, 255, 255],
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
}
