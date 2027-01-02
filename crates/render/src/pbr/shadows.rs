//! Shadow-map projections, layer draws and contact-shadow depth pass.
use super::*;

impl PbrRenderer {
    // Resolve materials, mesh versions and animation once for all lights.
    pub(super) fn prepare_shadow_casters(
        &mut self,
        objects: &[PbrObject<'_>],
        static_geometry_changed: bool,
    ) {
        self.fixed_shadows.clear();
        self.animated_shadows.clear();
        for (index, object) in objects.iter().enumerate() {
            if !object.casts_shadows || object.mirror || object.outline_only || object.billboards {
                continue;
            }
            let Some(material) = self.materials.get(object.material.0) else {
                continue;
            };
            let authored = material.surface.as_ref();
            if authored.is_some_and(|m| !m.casts_shadows)
                || (matches!(
                    material.alpha_mode_at(object.opacity),
                    AlphaMode::Blend | AlphaMode::Add
                ) && authored.is_none_or(|m| !m.prepass))
            {
                continue;
            }
            let Some(version) = self.meshes.get(object.mesh.0).map(|mesh| mesh.version) else {
                continue;
            };
            let animated = static_geometry_changed
                || authored.is_some_and(|s| s.camera_dependent)
                || object.joints.is_some()
                || object.paper_motion.is_some()
                || object.assembly_progress.is_some();
            let list = if animated {
                &mut self.animated_shadows
            } else {
                &mut self.fixed_shadows
            };
            list.push(ShadowCaster {
                material: authored.map(|m| (object.material, m.version)),
                mesh: object.mesh,
                version,
                transform: object.transform,
                instance: index as u32,
            });
        }
    }

    pub(super) fn render_shadow_layer(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        objects: &[PbrObject<'_>],
        layer: usize,
        matrix: Mat4,
    ) {
        let frustum = (layer != DIRECTIONAL_SHADOW_LAYER).then(|| Frustum::new(matrix));
        let visible =
            |draw: &&ShadowCaster| match (&frustum, self.geometry.bounds[draw.instance as usize]) {
                (Some(frustum), Some(bounds)) => frustum.intersects_bounds(bounds.min, bounds.max),
                _ => true,
            };
        self.shadow_draws.clear();
        self.shadow_draws
            .extend(self.fixed_shadows.iter().filter(visible).copied());
        let fixed = self.shadow_draws.len();
        self.shadow_draws
            .extend(self.animated_shadows.iter().filter(visible).copied());
        let cache = &mut self.shadow_faces[layer];
        let moved = cache.matrix != Some(matrix);
        let update = cache.update(matrix, fixed, &mut self.shadow_draws);
        if update == ShadowUpdate::Unchanged {
            return;
        }
        if moved {
            let matrix = matrix.to_cols_array_2d();
            gpu.queue
                .write_buffer(&self.shadow_cameras[layer], 0, bytemuck::bytes_of(&matrix));
            if layer == DIRECTIONAL_SHADOW_LAYER {
                gpu.queue.write_buffer(
                    &self.directional_shadow_buffer,
                    0,
                    bytemuck::bytes_of(&matrix),
                );
            }
        }

        let extent = wgpu::Extent3d {
            width: SHADOW_MAP_SIZE,
            height: SHADOW_MAP_SIZE,
            depth_or_array_layers: 1,
        };
        // A full depth copy costs 1 MiB at 512². Only cache populated
        // mixed faces after the same background survives a second frame.
        let bake = self.cache_static_depth
            && update == ShadowUpdate::Animate
            && cache.static_depth.is_none()
            && fixed >= 16
            && fixed < cache.casters.len();
        if bake {
            cache.static_depth = Some(
                gpu.device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("PBR static shadow casters"),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: DEPTH_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                    })
                    .create_view(&Default::default()),
            );
        }
        let cache = &self.shadow_faces[layer];
        let mut draws = cache.casters.as_slice();
        let mut load = wgpu::LoadOp::Clear(1.0);
        if let Some(depth) = &cache.static_depth {
            if bake {
                self.draw_shadow_casters(encoder, objects, layer, depth, load, &draws[..fixed]);
            }
            encoder.copy_texture_to_texture(
                depth.texture().as_image_copy(),
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer as u32,
                    },
                    ..self.shadow_texture.as_image_copy()
                },
                extent,
            );
            draws = &draws[fixed..];
            if draws.is_empty() {
                return;
            }
            load = wgpu::LoadOp::Load;
        }
        self.draw_shadow_casters(
            encoder,
            objects,
            layer,
            &self.shadow_layers[layer],
            load,
            draws,
        );
    }

    fn draw_shadow_casters(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        objects: &[PbrObject<'_>],
        layer: usize,
        view: &wgpu::TextureView,
        load: wgpu::LoadOp<f32>,
        casters: &[ShadowCaster],
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("PBR shadow layer"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_pipeline(&self.shadow_pipeline);
        pass.set_bind_group(0, &self.shadow_frame_group, &[]);
        pass.set_bind_group(2, &self.shadow_groups[layer], &[]);
        pass.set_vertex_buffer(1, self.geometry.instances.slice(..));
        let mut variant = (false, None);
        let mut points = false;
        let mut draws = casters
            .iter()
            .map(|draw| {
                let cut = objects[draw.instance as usize].assembly_progress.is_some();
                ((draw.mesh, cut, draw.material.map(|v| v.0)), draw.instance)
            })
            .peekable();
        while let Some(((mesh_id, cut, material), instances)) = next_instance_run(&mut draws, true)
        {
            if variant != (cut, material) {
                points = material.is_some_and(|id| {
                    self.materials[id.0]
                        .surface
                        .as_ref()
                        .is_some_and(|s| s.key.points)
                });
                if let Some(id) = material {
                    pass.set_pipeline(&self.surface_shadow[usize::from(points)]);
                    pass.set_bind_group(0, &self.contact_prepass_group, &[]);
                    pass.set_bind_group(1, &self.materials[id.0].bind_group, &[]);
                } else {
                    pass.set_pipeline(if cut {
                        &self.reveal_shadow_pipeline
                    } else {
                        &self.shadow_pipeline
                    });
                    pass.set_bind_group(0, &self.shadow_frame_group, &[]);
                }
                pass.set_bind_group(2, &self.shadow_groups[layer], &[]);
                variant = (cut, material);
            }
            let mesh = &self.meshes[mesh_id.0];
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            if points {
                instances::draw_points(&mut pass, mesh, &self.geometry, instances);
            } else {
                pass.draw_indexed(0..mesh.index_count, 0, instances);
            }
        }
    }

    pub(super) fn contact_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        camera: &wgpu::Buffer,
        joints: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("PBR depth prepass frame bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: joints.as_entire_binding(),
                },
            ],
        })
    }

    pub(super) fn render_contact_prepass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &PbrFrame<'_>,
        visible: &[bool],
        depth: &wgpu::TextureView,
        group: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("PBR contact shadow depth pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            ..Default::default()
        });
        pass.set_viewport(0.0, 0.0, frame.viewport[0], frame.viewport[1], 0.0, 1.0);
        pass.set_vertex_buffer(1, self.geometry.instances.slice(..));
        pass.set_bind_group(0, group, &[]);
        let mut draws = frame
            .objects
            .iter()
            .enumerate()
            .filter_map(|(index, object)| {
                let material = self.materials.get(object.material.0)?;
                let casts_depth = matches!(
                    material.alpha_mode_at(object.opacity),
                    AlphaMode::Opaque | AlphaMode::Mask
                );
                let writes_depth = material
                    .surface
                    .as_ref()
                    .map_or(casts_depth, |s| s.prepass || casts_depth && s.key.write);
                (visible[index] && !object.outline_only && writes_depth)
                    .then_some(((object.mesh, object.material), index as u32))
            })
            .peekable();
        let mut last_mesh = None;
        let mut last_material = None;
        let mut last_variant = None;
        while let Some(((mesh_id, material_id), instances)) = next_instance_run(&mut draws, true) {
            let Some(mesh) = self.meshes.get(mesh_id.0) else {
                continue;
            };
            let material = &self.materials[material_id.0];
            let variant = material.surface.as_ref().map_or_else(
                || usize::from(material.double_sided),
                |s| 2 + s.depth_variant,
            );
            if last_variant != Some(variant) {
                pass.set_pipeline(if variant < 2 {
                    &self.contact_prepass[variant]
                } else {
                    &self.surface_contact[variant - 2]
                });
                last_variant = Some(variant);
            }
            if last_mesh != Some(mesh_id) {
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                last_mesh = Some(mesh_id);
            }
            if last_material != Some(material_id) {
                pass.set_bind_group(1, &material.bind_group, &[]);
                last_material = Some(material_id);
            }
            if material.surface.as_ref().is_some_and(|s| s.key.points) {
                instances::draw_points(&mut pass, mesh, &self.geometry, instances);
            } else {
                pass.draw_indexed(0..mesh.index_count, 0, instances);
            }
        }
    }
}

pub(super) fn directional_shadow_matrix(
    direction: Vec3,
    objects: &[PbrObject<'_>],
    meshes: &[GpuMesh],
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
            .get(object.mesh.0)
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
    let mut direction = direction.normalize_or_zero();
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

pub(super) fn point_face_matrix(position: Vec3, range: f32, face: usize) -> Mat4 {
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
