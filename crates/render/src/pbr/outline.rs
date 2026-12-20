//! One depth silhouette shared by all selected parts. The mask and the
//! distance search are confined to their projected bounds, including the halo.
use super::*;

const STYLE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Unorm;

#[derive(Clone, Copy, PartialEq)]
struct MaskPart {
    mesh: ModelMeshId,
    version: u64,
    transform: Mat4,
    strength: f32,
}

struct Targets {
    size: [u32; 2],
    rect: [u32; 4],
    view: Option<(u64, Mat4, [f32; 2])>,
    parts: Vec<MaskPart>,
    depth: wgpu::TextureView,
    style: wgpu::TextureView,
    group: wgpu::BindGroup,
}

pub(super) struct OutlinePass {
    mask: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    crop: wgpu::BindGroup,
    targets: Option<Targets>,
}

impl OutlinePass {
    pub(super) fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        frame_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Outline crop"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Outline silhouette layout"),
            bind_group_layouts: &[Some(frame_layout), Some(&layout)],
            immediate_size: 0,
        });
        let mask = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Outline silhouette"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_outline"),
                compilation_options: Default::default(),
                buffers: &MODEL_BUFFERS,
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_outline_mask"),
                compilation_options: Default::default(),
                targets: &[Some(STYLE_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let edges = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Outline edge shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("outline.wgsl").into()),
        });
        let composite = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Outline edge and halo"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &edges,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &edges,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self::with_pipelines(device, mask, composite)
    }

    pub(super) fn separate_view(&self, device: &wgpu::Device) -> Self {
        Self::with_pipelines(device, self.mask.clone(), self.composite.clone())
    }

    fn with_pipelines(
        device: &wgpu::Device,
        mask: wgpu::RenderPipeline,
        composite: wgpu::RenderPipeline,
    ) -> Self {
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Outline bounds and resolution"),
            size: size_of::<[f32; 8]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let crop = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Outline crop"),
            layout: &mask.get_bind_group_layout(1),
            entries: &[wgpu::BindGroupEntry {
                binding: 7,
                resource: params.as_entire_binding(),
            }],
        });
        Self {
            mask,
            composite,
            params,
            crop,
            targets: None,
        }
    }

    pub(super) fn reset_targets(&mut self) {
        self.targets = None;
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, size: [u32; 2], scene: &wgpu::TextureView) {
        let mut capacity = size;
        if let Some(old) = &self.targets {
            if size[0] <= old.size[0] && size[1] <= old.size[1] {
                return;
            }
            capacity = [size[0].max(old.size[0]), size[1].max(old.size[1])];
        }
        // Grow in tiles so zooming never reallocates on every frame.
        let limit = device.limits().max_texture_dimension_2d;
        let [width, height] = capacity.map(|n| n.next_multiple_of(128).min(limit));
        let depth = crate::buffers::depth_view(device, width, height);
        let style = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Outline height and strength"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: STYLE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let sampler = device.create_sampler(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Outline filter inputs"),
            layout: &self.composite.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&style),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(scene),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        self.targets = Some(Targets {
            size: [width, height],
            rect: [0; 4],
            view: None,
            parts: Vec::new(),
            depth,
            style,
            group,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        assets: &Assets,
        frame: &PbrFrame<'_>,
        visible: &[bool],
        frame_group: &wgpu::BindGroup,
        instances: &wgpu::Buffer,
        meshes: &HashMap<ModelMeshId, GpuMesh>,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        size: [u32; 2],
        screen_height: u32,
    ) {
        let mut selected = frame
            .objects
            .iter()
            .enumerate()
            .filter(|(i, object)| {
                object.outline && visible[*i] && object.glow[3] * object.opacity > 0.001
            })
            .peekable();
        if selected.peek().is_none() {
            return;
        }
        // A stationary rigid selection needs no new draw or upload. Test it
        // against live scene depth every frame so actors can still cross it.
        let rigid = selected.clone().all(|(_, object)| {
            object.outline_only
                && object.joints.is_none()
                && object.indent.is_none()
                && !object.billboards
                && object.paper_motion.is_none()
        });
        let view = rigid.then_some((assets.pbr_id(), frame.view_projection, frame.viewport));
        let parts = selected.clone().map(|(_, object)| MaskPart {
            mesh: object.mesh,
            version: assets.model_mesh_version(object.mesh),
            transform: object.transform,
            strength: object.glow[3] * object.opacity,
        });
        if rigid
            && let Some(target) = &self.targets
            && target.view == view
            && target.parts.iter().copied().eq(parts.clone())
        {
            self.draw_edges(encoder, color, target);
            return;
        }
        // Two subpixels per axis at 720p. Keep the filter footprint independent
        // of camera zoom and cap the cost on very high resolution screens.
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let scale = (1440.0 / screen_height as f32)
            .clamp(1.0, 2.0)
            .min(limit as f32 / size[0].max(size[1]) as f32);
        let Some([x, y, w, h]) = projected_rect(
            assets,
            frame.view_projection,
            selected.clone().map(|(_, object)| object),
            size,
            (6.0 / scale).ceil(),
        ) else {
            return;
        };
        let [mw, mh] = [w, h].map(|n| ((n as f32 * scale).ceil() as u32).min(limit));
        self.ensure_targets(&gpu.device, [mw, mh], depth);
        let target = self.targets.as_mut().unwrap();
        target.view = view;
        target.rect = [x, y, w, h];
        target.parts.clear();
        if rigid {
            target.parts.extend(parts);
        }
        let params = [
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            mw as f32 / w as f32,
            mh as f32 / h as f32,
            1.0 / target.size[0] as f32,
            1.0 / target.size[1] as f32,
        ];
        gpu.queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Outline mask"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.style,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_viewport(0.0, 0.0, mw as f32, mh as f32, 0.0, 1.0);
        pass.set_pipeline(&self.mask);
        pass.set_bind_group(0, frame_group, &[]);
        pass.set_bind_group(1, &self.crop, &[]);
        pass.set_vertex_buffer(1, instances.slice(..));
        for (index, object) in selected {
            let Some(mesh) = meshes.get(&object.mesh) else {
                continue;
            };
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, index as u32..index as u32 + 1);
        }
        drop(pass);
        self.draw_edges(encoder, color, self.targets.as_ref().unwrap());
    }

    fn draw_edges(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        target: &Targets,
    ) {
        let [x, y, w, h] = target.rect;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Outline composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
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
        pass.set_pipeline(&self.composite);
        pass.set_bind_group(0, &target.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Capture;
    use astrae_assets::model::{ModelMesh, ModelVertex, PbrMaterial};

    fn quad(assets: &mut Assets) -> PbrObject<'static> {
        let mesh = assets.add_model_mesh(ModelMesh {
            vertices: [[-0.25, -0.25], [0.25, -0.25], [0.25, 0.25], [-0.25, 0.25]]
                .map(|[x, y]| ModelVertex {
                    position: [x, y, 0.5],
                    normal: [0.0, 0.0, 1.0],
                    color: [y * 2.0 + 0.5, 0.0, 0.0, 1.0],
                    ..Default::default()
                })
                .to_vec(),
            indices: vec![0, 1, 2, 0, 2, 3],
            radius: 1.0,
            morph_targets: vec![],
            default_weights: vec![],
        });
        let material = assets.add_pbr_material(PbrMaterial {
            base_color: [0.0, 0.0, 0.0, 1.0],
            unlit: true,
            double_sided: true,
            ..Default::default()
        });
        PbrObject::new(mesh, material, Mat4::IDENTITY)
    }

    #[test]
    fn projected_bounds_include_the_halo_and_clip_at_the_screen_edge() {
        let mut assets = Assets::default();
        let object = quad(&mut assets);
        let rect = |x| {
            let object = PbrObject {
                transform: Mat4::from_translation(Vec3::X * x),
                ..object
            };
            projected_rect(
                &assets,
                Mat4::IDENTITY,
                std::iter::once(&object),
                [128, 64],
                3.0,
            )
        };
        assert_eq!(rect(0.0), Some([45, 21, 38, 22]));
        assert_eq!(rect(1.0), Some([109, 21, 19, 22]));
        assert_eq!(rect(2.0), None);
    }

    #[test]
    #[ignore = "requires a headless GPU adapter"]
    fn detail_follows_visible_instances_and_keeps_foreground_and_background_intact() {
        let instance = crate::platform_instance();
        let gpu = pollster::block_on(Gpu::new(&instance, None, false)).unwrap();
        let mut assets = Assets::default();
        let part = quad(&mut assets);
        let place = |x, z| PbrObject {
            transform: Mat4::from_translation(Vec3::new(x, 0.0, z))
                * Mat4::from_scale(Vec3::new(0.5, 0.5, 1.0)),
            ..part
        };
        let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, 256, 256);
        let base = Capture::new(&gpu, 256, 256);
        let native = Capture::new(&gpu, 512, 512);
        let mut draw = |x, cover| {
            let objects = [place(cover, -0.2), place(x, 0.0)];
            let frame = PbrFrame {
                view_projection: Mat4::IDENTITY,
                camera_position: Vec3::NEG_Z,
                ambient: [1.0; 3],
                clear: wgpu::Color::TRANSPARENT,
                lights: &[],
                objects: &objects,
                viewport: [256.0; 2],
                clip_plane: [0.0, 0.0, 0.0, 1.0],
                time: 0.0,
                post: Default::default(),
                environment: [0.0; 2],
            };
            let mut encoder = gpu.encoder();
            renderer
                .render_into(&gpu, &assets, &mut encoder, &base.view, &frame)
                .unwrap();
            // A white destination makes any erroneous overdraw visible, even
            // when the occluder and the subject share a mesh and material.
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &native.view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            assert!(
                renderer
                    .render_detail_into(&gpu, &assets, &mut encoder, &base.view, &frame, 1..2)
                    .is_none()
            );
            let rect = renderer.render_detail_into(
                &gpu,
                &assets,
                &mut encoder,
                &native.view,
                &frame,
                1..2,
            );
            native.copy(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            let data = native.rgba(&gpu).unwrap();
            (rect, move |x: usize| data[4 * (256 * 512 + x)])
        };
        let (rect, pixel) = draw(0.0, 0.125);
        assert_eq!(rect, Some([208, 208, 96, 96]));
        assert_eq!(pixel(218), 255);
        assert!(pixel(236) < 30);
        assert_eq!(pixel(274), 255);
        let (_, pixel) = draw(-0.25, -0.25);
        assert_eq!(pixel(192), 255);
        let (_, pixel) = draw(1.0, -0.5);
        assert!(pixel(511) < 30);
        assert!(draw(2.0, -0.5).0.is_none());
    }

    #[test]
    #[ignore = "requires a headless GPU adapter"]
    fn silhouette_has_no_internal_seams_or_edges_on_foreground_objects() {
        let instance = crate::platform_instance();
        let gpu = pollster::block_on(Gpu::new(&instance, None, false)).unwrap();
        let mut assets = Assets::default();
        let quad = quad(&mut assets);
        let part = |x| {
            PbrObject {
                transform: Mat4::from_translation(Vec3::X * x),
                ..quad
            }
            .as_outline()
            .with_glow([0.0, 0.0, 0.0, 1.0])
        };
        let cover = |x| PbrObject {
            transform: Mat4::from_translation(Vec3::new(x, 0.0, -0.25)),
            ..quad
        };
        let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, 128, 128);
        let mut draw = |objects: &[PbrObject], size| {
            let capture = Capture::new(&gpu, size, size);
            let mut encoder = gpu.encoder();
            renderer
                .render_into(
                    &gpu,
                    &assets,
                    &mut encoder,
                    &capture.view,
                    &PbrFrame {
                        view_projection: Mat4::IDENTITY,
                        camera_position: Vec3::NEG_Z,
                        ambient: [1.0; 3],
                        clear: wgpu::Color::BLACK,
                        lights: &[],
                        objects,
                        viewport: [size as f32; 2],
                        clip_plane: [0.0, 0.0, 0.0, 1.0],
                        time: 0.0,
                        post: Default::default(),
                        environment: [0.0; 2],
                    },
                )
                .unwrap();
            capture.copy(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            let rgba = capture.rgba(&gpu).unwrap();
            move |x: u32, y: u32| {
                let index = ((y * size + x) * 4) as usize;
                [rgba[index], rgba[index + 1], rgba[index + 2]]
            }
        };

        let image = draw(&[part(-0.125), part(0.125)], 128);
        // The two parts span x = 40..88 and overlap at x = 56..72.
        assert!((40..88).all(|x| image(x, 64) == [0; 3]));
        assert!(image(39, 64)[1] > 160 && image(88, 64)[1] > 160);
        assert_eq!(image(36, 64), [0; 3]);
        let top = image(64, 47);
        let bottom = image(64, 80);
        assert!(top[1] > top[0] && bottom[0] > bottom[2]);

        let blocked = draw(&[part(-0.125), part(0.125), cover(-0.25)], 128);
        assert_eq!(blocked(39, 64), [0; 3]);
        assert!(blocked(88, 64)[1] > 160);
        let dimmed = draw(&[part(-0.125).with_opacity(0.1), part(0.125)], 128);
        assert!(dimmed(39, 64)[1] > 0 && dimmed(39, 64)[1] < image(39, 64)[1]);
        assert_eq!(image(88, 64), dimmed(88, 64));
        let hidden = draw(&[part(0.0), cover(0.0)], 128);
        assert_eq!(hidden(47, 64), [0; 3], "entirely occluded part");
        // The outer subpixel of a steeply sloped surface is behind its own
        // center sample. It must not be mistaken for a hidden part.
        let mut sloped = quad;
        sloped.transform.x_axis.z = -0.75;
        let overlay = PbrObject {
            transform: sloped.transform,
            ..part(0.0)
        };
        let tilted = draw(&[sloped, overlay], 128);
        assert!((48..80).all(|y| tilted(47, y)[1] > 160));
        let smaller = draw(&[part(0.0)], 64);
        assert!(smaller(23, 32)[1] > 160);
        let idle = draw(&[quad], 64);
        assert_eq!(idle(23, 32), [0; 3]);

        // No visible outline on missing material. Grain coverage should grow
        // monotonically at fixed positions rather than flicker between frames.
        let mut assembling = quad.with_glow([0.1, 1.0, 0.6, 1.0]).with_outline();
        let coverage = |image: &dyn Fn(u32, u32) -> [u8; 3]| {
            (46..82).filter(|&y| image(47, y)[1] > 60).count()
        };
        assembling.assembly_progress = Some(0.0);
        assert_eq!(coverage(&draw(&[assembling], 128)), 0);
        assembling.assembly_progress = Some(0.57);
        let partial = coverage(&draw(&[assembling], 128));
        assembling.assembly_progress = Some(1.0);
        let full = coverage(&draw(&[assembling], 128));
        assert!(partial > 0 && partial < full, "{partial} of {full}");
    }
}
