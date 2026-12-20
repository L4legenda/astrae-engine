//! Planar reflections and visible mirror bounds.
use super::*;

impl PbrRenderer {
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
        self.reflection_pass(gpu, assets, encoder, frame, size, false)
    }

    pub(super) fn reflection_pass(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        frame: &PbrFrame<'_>,
        size: [u32; 2],
        shared: bool,
    ) -> Result<()> {
        let size = [size[0].max(1), size[1].max(1)];
        let Some([x, y, width, height]) = mirror_rect(assets, frame, size) else {
            return Ok(());
        };
        self.prepare_surface_pipelines(&gpu.device, frame, true);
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
                format: FORWARD_DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let depth_view = depth.create_view(&Default::default());
            self.forward_group = None;
            self.reflection = Some(ReflectionTarget {
                size,
                _color: color,
                color_view,
                depth_view,
            });
        }

        let frustum = Frustum::new(frame.view_projection);
        // A mirrored camera usually sees the same scene. Reuse the
        // already uploaded main instances and palettes, but cull independently.
        let buffers = if shared {
            &self.geometry
        } else {
            let other = self
                .separate_reflection
                .get_or_insert_with(|| InstanceBuffers::new(&gpu.device));
            other.upload(gpu, assets, frame.objects, None)?;
            self.separate_reflection.as_ref().unwrap()
        };
        let visible: Vec<_> = buffers
            .bounds
            .iter()
            .zip(frame.objects)
            .map(|(bounds, object)| {
                !object.mirror && bounds.is_none_or(|b| frustum.intersects_bounds(b.min, b.max))
            })
            .collect();
        let camera = CameraUniform {
            view_projection: frame.view_projection.to_cols_array_2d(),
            camera_position: frame.camera_position.extend(1.0).to_array(),
            ambient: [frame.ambient[0], frame.ambient[1], frame.ambient[2], 0.0],
            // viewport.z = 1 marks the reflection pass (do not flip normals for
            // the inverted winding; these surfaces are virtual front faces).
            viewport: [size[0] as f32, size[1] as f32, 1.0, frame.time],
            clip_plane: frame.clip_plane,
            environment: [
                frame.environment[0],
                frame.environment[1],
                f32::from(self.authored_environment.is_some()),
                0.0,
            ],
            inverse_view_projection: if frame.post.skybox {
                frame.view_projection.inverse()
            } else {
                Mat4::IDENTITY
            }
            .to_cols_array_2d(),
            contact_shadows: [0.0; 4],
            screen_uv: [1.0, 1.0, 0.0, 0.0],
            focus: [0; 4],
            fog: frame.post.fog.uniform(),
            fog_start: [frame.post.fog.start, 0., 0., 0.],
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
                    resource: buffers.joints.as_entire_binding(),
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
                    resource: wgpu::BindingResource::TextureView(&self.reflection_fallback),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&self.contact_fallback),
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
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_scissor_rect(x, y, width, height);
        pass.set_vertex_buffer(1, buffers.instances.slice(..));
        pass.set_bind_group(0, &reflection_group, &[]);
        if frame.post.skybox {
            pass.set_pipeline(&self.skybox_pipeline);
            pass.draw(0..3, 0..1);
        }
        self.draw_objects(
            &mut pass,
            frame,
            buffers,
            &visible,
            &self.reflection_pipelines,
            instances::Phase::All,
        );
        Ok(())
    }
}

/// The two projections agree on the glass. Bound all mirror pixels, including
/// the linear sampling footprint, and skip a view with no on-screen glass.
fn mirror_rect(assets: &Assets, frame: &PbrFrame<'_>, size: [u32; 2]) -> Option<[u32; 4]> {
    // A caller may already have removed the mirror from the reflection list.
    let mut glass = frame.objects.iter().filter(|o| o.mirror).peekable();
    if glass.peek().is_none() {
        return Some([0, 0, size[0], size[1]]);
    }
    projected_rect(assets, frame.view_projection, glass, size, 2.0)
}
