//! Encode colour passes from an already prepared per-view queue.
use super::*;
use instances::draw_points;
use queue::Phase;

impl PbrRenderer {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn forward_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &PbrFrame<'_>,
        queue: &DrawQueue,
        frame_group: &wgpu::BindGroup,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        lit: bool,
        opaque_copy: Option<&wgpu::TextureView>,
    ) {
        let first = if opaque_copy.is_some() {
            Phase::Opaque
        } else {
            Phase::All
        };
        for phase in std::iter::once(first).chain(opaque_copy.map(|_| Phase::Transparent)) {
            let resume = phase == Phase::Transparent;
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
                        store: if phase == Phase::Opaque {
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
            self.draw_objects(&mut pass, frame, &self.geometry, queue, phase);
        }
    }

    pub(super) fn draw_objects(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &PbrFrame<'_>,
        buffers: &InstanceBuffers,
        queue: &DrawQueue,
        phase: Phase,
    ) {
        let reflected = queue.reflected;
        let pipelines = if reflected {
            &self.reflection_pipelines
        } else {
            &self.pipelines
        };
        let mut bound_mesh = None;
        let mut bound_material = None;
        let mut bound_pipeline = None;
        // Keep discard out of the ordinary opaque pass. On tile-based GPUs this
        // lets the hardware remove occluded fragments before the lighting loop.
        let opaque = if frame.clip_plane == [0.0, 0.0, 0.0, 1.0] {
            &pipelines.opaque
        } else {
            &pipelines.mask
        };
        // Pre-fill the forward depth buffer only for ordinary opaque geometry.
        // Leave clipped views, reflected winding and custom depth/stencil rules
        // untouched. LessEqual in the colour pass preserves coplanar draw order.
        let prime = self.opaque_depth.as_ref().filter(|_| {
            !reflected
                && frame.clip_plane == [0.0, 0.0, 0.0, 1.0]
                && frame.active_contacts(true).is_some()
                && phase != Phase::Transparent
                && !queue.custom_opaque
        });
        #[derive(Clone, Copy)]
        enum DrawPhase {
            Surface,
            Depth,
            Silhouette,
        }
        let depth = prime.map(|pipelines| (&queue.opaque, pipelines, true, DrawPhase::Surface));
        for (draws, pipelines, merge, draw_phase) in depth.into_iter().chain([
            (&queue.opaque, opaque, true, DrawPhase::Surface),
            (&queue.masks, &pipelines.mask, true, DrawPhase::Surface),
            (&queue.prepass, &pipelines.mask, true, DrawPhase::Depth),
            (&queue.blends, &pipelines.blend, false, DrawPhase::Surface),
            (&queue.adds, &pipelines.additive, false, DrawPhase::Surface),
            (
                &queue.effects,
                &pipelines.blend,
                false,
                DrawPhase::Silhouette,
            ),
        ]) {
            let mut draws = draws.draws(frame.objects, phase).peekable();
            while let Some(((mesh_id, material_id), instances)) =
                next_instance_run(&mut draws, merge)
            {
                let Some(mesh) = self.meshes.get(mesh_id.0) else {
                    continue;
                };
                let material = &self.materials[material_id.0];
                let pipeline = if let Some(surface) = &material.surface {
                    let opacity = frame.objects[instances.start as usize].opacity;
                    let resolved = surface
                        .resolved(surface::Variant::new(opacity, reflected))
                        .expect("visible surface variants were resolved");
                    match draw_phase {
                        DrawPhase::Depth => resolved.depth.as_ref().expect("queued depth prepass"),
                        DrawPhase::Silhouette => {
                            resolved.silhouette.as_ref().expect("queued silhouette")
                        }
                        DrawPhase::Surface => &resolved.color,
                    }
                } else {
                    &pipelines[usize::from(material.double_sided)]
                };
                if bound_pipeline != Some(pipeline) {
                    pass.set_pipeline(pipeline);
                    bound_pipeline = Some(pipeline);
                }
                if bound_mesh != Some(mesh_id) {
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    bound_mesh = Some(mesh_id);
                }
                if bound_material != Some(material_id) {
                    if let Some(surface) = &material.surface {
                        pass.set_stencil_reference(surface.reference);
                    }
                    pass.set_bind_group(1, &material.bind_group, &[]);
                    bound_material = Some(material_id);
                }
                if material.surface.as_ref().is_some_and(|s| s.key.points) {
                    draw_points(pass, mesh, buffers, instances);
                } else {
                    pass.draw_indexed(0..mesh.index_count, 0, instances);
                }
            }
        }
    }
}
