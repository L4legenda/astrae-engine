//! Creation of GPU pipelines, bindings and render targets.
use super::*;

impl PbrRenderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, width: u32, height: u32) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("PBR forward shader"),
            source: wgpu::ShaderSource::Wgsl(program::SOURCE.into()),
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
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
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
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let skybox_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("PBR skybox pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout)],
            immediate_size: 0,
        });
        let skybox_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("PBR skybox"),
            layout: Some(&skybox_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_skybox"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_skybox"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: FORWARD_DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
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
                texture_entry(6),
                wgpu::BindGroupLayoutEntry {
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    ..texture_entry(8)
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("PBR pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        const DEPTH_ONLY: &str = "fs_opaque_depth";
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
                    buffers: &MODEL_BUFFERS,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: FORWARD_DEPTH,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &[(
                            "fast_shadow_filter",
                            if cfg!(target_os = "macos") { 1.0 } else { 0.0 },
                        )],
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend,
                        write_mask: if entry == DEPTH_ONLY {
                            wgpu::ColorWrites::empty()
                        } else {
                            wgpu::ColorWrites::ALL
                        },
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
        let pair =
            |label: &str, entry: &str, blend: Option<wgpu::BlendState>, depth_write: bool| {
                [
                    pipeline(label, entry, blend, depth_write, Some(wgpu::Face::Back)),
                    pipeline(label, entry, blend, depth_write, None),
                ]
            };
        // Tile-based GPUs can already reject occluded opaque fragments on chip.
        let discrete = gpu.adapter.get_info().device_type == wgpu::DeviceType::DiscreteGpu;
        let opaque_depth = discrete.then(|| pair("PBR opaque depth", DEPTH_ONLY, None, true));
        let pipelines = Pipelines {
            opaque: pair("PBR opaque pipeline", "fs_opaque", None, true),
            mask: pair("PBR mask pipeline", "fs_main", None, true),
            blend: pair(
                "PBR blend pipeline",
                "fs_main",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                false,
            ),
            additive: pair("PBR additive pipeline", "fs_main", Some(additive), false),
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
        let outline = outline::OutlinePass::new(device, &shader, &frame_layout);
        let contact_frame_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("PBR depth prepass frame layout"),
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
                        binding: 2,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            });
        let contact_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("PBR depth prepass pipeline layout"),
                bind_group_layouts: &[Some(&contact_frame_layout), Some(&material_layout)],
                immediate_size: 0,
            });
        let contact_prepass = [Some(wgpu::Face::Back), None].map(|cull_mode| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("PBR contact shadow depth prepass"),
                layout: Some(&contact_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &MODEL_BUFFERS,
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_contact_depth"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        let shadow_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("PBR shadow pipeline layout"),
                bind_group_layouts: &[Some(&shadow_frame_layout), None, Some(&shadow_layout)],
                immediate_size: 0,
            });
        let mut shadow_desc = wgpu::RenderPipelineDescriptor {
            label: Some("PBR point shadow pipeline"),
            layout: Some(&shadow_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &MODEL_BUFFERS,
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
        };
        let shadow_pipeline = device.create_render_pipeline(&shadow_desc);
        shadow_desc.label = Some("PBR surface reveal shadow pipeline");
        shadow_desc.fragment = Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_reveal_shadow"),
            compilation_options: Default::default(),
            targets: &[],
        });
        let reveal_shadow_pipeline = device.create_render_pipeline(&shadow_desc);
        let authored_shadow_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Authored material shadow layout"),
                bind_group_layouts: &[
                    Some(&contact_frame_layout),
                    Some(&material_layout),
                    Some(&shadow_layout),
                ],
                immediate_size: 0,
            });
        shadow_desc.label = Some("Authored surface shadow map");
        shadow_desc.layout = Some(&authored_shadow_layout);
        shadow_desc.vertex.entry_point = Some("vs_surface_shadow");
        shadow_desc.fragment.as_mut().unwrap().entry_point = Some("fs_surface_cast");
        let map_size = [("shadow_map_size", f64::from(SHADOW_MAP_SIZE))];
        shadow_desc.vertex.compilation_options.constants = &map_size;
        let surface_shadow = [&MODEL_BUFFERS, &POINT_BUFFERS].map(|buffers| {
            shadow_desc.vertex.buffers = buffers;
            device.create_render_pipeline(&shadow_desc)
        });
        shadow_desc.vertex.compilation_options.constants = &[];
        shadow_desc.label = Some("Authored surface contact depth");
        shadow_desc.layout = Some(&contact_pipeline_layout);
        shadow_desc.vertex.entry_point = Some("vs_surface_contact");
        let surface_contact = [
            (Some(wgpu::Face::Back), &MODEL_BUFFERS),
            (None, &MODEL_BUFFERS),
            (Some(wgpu::Face::Front), &MODEL_BUFFERS),
            (None, &POINT_BUFFERS),
        ]
        .map(|(face, buffers)| {
            shadow_desc.primitive.cull_mode = face;
            shadow_desc.vertex.buffers = buffers;
            device.create_render_pipeline(&shadow_desc)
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
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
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
            size: size_of::<[LightSlot; MAX_LIGHTS]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let geometry = InstanceBuffers::new(device);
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
                resource: geometry.joints.as_entire_binding(),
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
        let material_sampler = wgpu::SamplerDescriptor {
            label: Some("PBR material sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        };
        let sampler = device.create_sampler(&material_sampler);
        let mip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("PBR filtered material sampler"),
            anisotropy_clamp: 4,
            ..material_sampler
        });
        let reflection_fallback =
            resources::create_solid_texture(gpu, "PBR reflection fallback", [0, 0, 0, 255], true);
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
        let fallback_white_srgb = GpuTexture {
            view: resources::create_solid_texture(
                gpu,
                "PBR white sRGB",
                [255, 255, 255, 255],
                true,
            ),
            version: 0,
        };
        let fallback_white_linear = GpuTexture {
            view: resources::create_solid_texture(
                gpu,
                "PBR white linear",
                [255, 255, 255, 255],
                false,
            ),
            version: 0,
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
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let contact_prepass_group = Self::contact_group(
            device,
            &contact_frame_layout,
            &camera_buffer,
            &geometry.joints,
        );
        Self {
            surface_pipelines: surface::PipelineCache::new(layout, shader),
            fallback_array: surface::array_view(reflection_fallback.texture()),
            pipelines,
            opaque_depth,
            motion: None,
            reflection_pipelines,
            outline,
            contact_prepass,
            surface_shadow,
            surface_contact,
            contact_depth: None,
            opaque_color: None,
            contact_fallback: crate::buffers::depth_view(device, 1, 1),
            contact_prepass_group,
            cached_shadows: None,
            shadow_faces: std::array::from_fn(|_| ShadowLayer::default()),
            cache_static_depth: discrete,
            fixed_shadows: Vec::new(),
            shadow_draws: Vec::new(),
            animated_shadows: Vec::new(),
            synced_assets: None,
            static_instances: None,
            forward_group: None,
            last_lights: Vec::new(),
            shadow_pipeline,
            reveal_shadow_pipeline,
            shadow_layers,
            shadow_view,
            shadow_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("PBR hardware depth comparison"),
                compare: Some(wgpu::CompareFunction::LessEqual),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            shadow_texture,
            shadow_frame_group,
            shadow_cameras,
            shadow_groups,
            material_layout,
            frame_layout,
            sampler,
            mip_sampler,
            camera_buffer,
            lights_buffer,
            geometry,
            main_queue: DrawQueue::default(),
            reflection_queue: DrawQueue::default(),
            reflection_fallback,
            reflection_sampler,
            reflection: None,
            reflection_camera_buffer,
            separate_reflection: None,
            directional_shadow_buffer,
            authored_environment: None,
            skybox_pipeline,
            environment_view,
            environment_sampler,
            post: PostProcessor::new(gpu, format),
            detail: None,
            depth: ForwardDepth::new(device, width, height),
            size: [width, height],
            meshes: Vec::new(),
            materials: Vec::new(),
            textures: Vec::new(),
            mipmaps: Default::default(),
            fallback_white_srgb,
            fallback_white_linear,
        }
    }
}
