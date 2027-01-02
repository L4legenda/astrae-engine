//! GPU asset synchronization, texture uploads and environment maps.
use super::*;
use std::collections::HashSet;

// Asset IDs are dense, append-only indices within a store. Synchronization
// visits them in order, replacing edited handles or appending new ones.
fn sync_slot<T>(slots: &mut Vec<T>, index: usize, value: T) {
    if index == slots.len() {
        slots.push(value);
    } else {
        slots[index] = value;
    }
}

impl PbrRenderer {
    /// Select a room's prepared HDRI, or restore the renderer's default probe.
    pub fn use_environment_maps(&mut self, gpu: &Gpu, maps: Option<&Arc<EnvironmentMaps>>) {
        if self
            .authored_environment
            .as_ref()
            .zip(maps)
            .is_some_and(|(current, next)| Arc::ptr_eq(&current.source, next))
            || (self.authored_environment.is_none() && maps.is_none())
        {
            return;
        }
        self.authored_environment = maps.map(|maps| {
            let specular = maps.specular.upload(gpu, "HDRI specular");
            AuthoredEnvironment {
                source: Arc::clone(maps),
                diffuse: maps.diffuse.upload(gpu, "HDRI diffuse"),
                skybox: maps
                    .skybox
                    .as_ref()
                    .map_or_else(|| specular.clone(), |cube| cube.upload(gpu, "HDRI skybox")),
                specular,
            }
        });
        self.forward_group = None;
        self.reset_temporal_history();
    }

    /// Install the default IBL cubemap in +X, -X, +Y, -Y, +Z, -Z order.
    pub fn set_environment_cubemap(&mut self, gpu: &Gpu, size: u32, faces: &[f32]) -> Result<()> {
        ensure!(size > 0, "environment cubemap size must be positive");
        ensure!(
            size <= gpu.device.limits().max_texture_dimension_2d,
            "environment cubemap exceeds GPU texture limits"
        );
        ensure!(
            faces.len() == 6 * size as usize * size as usize * 4,
            "environment cubemap data has {} floats, expected {}",
            faces.len(),
            6 * size as usize * size as usize * 4
        );
        let mut bytes = Vec::with_capacity(faces.len() * 2);
        for value in faces {
            bytes.extend_from_slice(&half::f16::from_f32(*value).to_bits().to_le_bytes());
        }
        self.environment_view =
            EnvironmentCube::new(size, vec![bytes])?.upload(gpu, "PBR default probe");
        self.forward_group = None;
        Ok(())
    }

    /// Load an RGBA16F KTX2 cubemap as the default IBL probe.
    pub fn load_environment_ktx2(&mut self, gpu: &Gpu, bytes: &[u8]) -> Result<()> {
        self.environment_view = EnvironmentCube::from_ktx2(bytes)?.upload(gpu, "PBR default probe");
        self.forward_group = None;
        Ok(())
    }

    pub(super) fn environment_bindings(&self) -> [&wgpu::TextureView; 3] {
        match &self.authored_environment {
            Some(maps) => [&maps.specular, &maps.diffuse, &maps.skybox],
            None => [&self.environment_view; 3],
        }
    }

    pub fn load_environment_panorama(&mut self, gpu: &Gpu, path: &std::path::Path) -> Result<()> {
        let image = image::ImageReader::open(path)?.decode()?.into_rgb32f();
        let size = (image.height() / 2).clamp(1, 256);
        let mut faces = Vec::with_capacity((6 * size * size * 4) as usize);
        for face in 0..6 {
            for y in 0..size {
                for x in 0..size {
                    let u = (x as f32 + 0.5) / size as f32 * 2. - 1.;
                    let v = (y as f32 + 0.5) / size as f32 * 2. - 1.;
                    let direction = match face {
                        0 => Vec3::new(1., -v, -u),
                        1 => Vec3::new(-1., -v, u),
                        2 => Vec3::new(u, 1., v),
                        3 => Vec3::new(u, -1., -v),
                        4 => Vec3::new(u, -v, 1.),
                        _ => Vec3::new(-u, -v, -1.),
                    }
                    .normalize();
                    let longitude = direction.z.atan2(direction.x) / std::f32::consts::TAU;
                    let latitude = direction.y.asin() / std::f32::consts::PI;
                    let column = ((longitude + 0.5).rem_euclid(1.) * image.width() as f32) as u32;
                    let row = ((0.5 - latitude) * image.height() as f32) as u32;
                    let [r, g, b] = image
                        .get_pixel(column.min(image.width() - 1), row.min(image.height() - 1))
                        .0;
                    faces.extend([r, g, b, 1.]);
                }
            }
        }
        self.set_environment_cubemap(gpu, size, &faces)
    }

    /// Upload new and modified assets.
    pub fn sync_assets(&mut self, gpu: &Gpu, assets: &Assets) {
        let key = (assets.pbr_id(), assets.pbr_revision());
        if self.synced_assets == Some(key) {
            return;
        }
        if self.synced_assets.is_some_and(|(id, _)| id != key.0) {
            self.meshes.clear();
            self.materials.clear();
            self.textures.clear();
            self.cached_shadows = None;
            self.shadow_faces.fill_with(ShadowLayer::default);
            self.reset_temporal_history();
        }
        self.static_instances = None;
        let mut mip_encoder = None;
        let mut replaced_views = HashSet::new();
        let mut textures_changed = false;
        for index in assets.texture_ids() {
            let id = TextureId(index);
            let version = assets.texture_version(id);
            let levels = assets.texture_mip_levels(id);
            if let Some(texture) = self.textures.get_mut(index)
                && texture.view.texture().mip_level_count() == levels
            {
                if texture.version == version {
                    continue;
                }
                write_texture_pixels(
                    gpu,
                    texture.view.texture(),
                    assets.texture(id),
                    assets.texture_changed_rows(id, texture.version),
                );
                texture.version = version;
            } else {
                let texture = assets.texture(id);
                let view = upload_texture(gpu, &texture.label, texture, levels);
                if index < self.textures.len() {
                    // Mip count changes replace the view. Rebind its users in the material pass.
                    replaced_views.insert(id);
                }
                sync_slot(&mut self.textures, index, GpuTexture { view, version });
            }
            textures_changed = true;
            if levels > 1 {
                self.mipmaps.generate(
                    &gpu.device,
                    mip_encoder.get_or_insert_with(|| gpu.encoder()),
                    &self.sampler,
                    self.textures[index].view.texture(),
                );
            }
        }
        if textures_changed {
            self.cached_shadows = None;
            self.shadow_faces.fill_with(ShadowLayer::default);
        }
        if let Some(encoder) = mip_encoder {
            gpu.queue.submit([encoder.finish()]);
        }
        #[cfg(target_arch = "wasm32")]
        let mut custom_programs = Vec::new();
        for index in assets.pbr_material_ids() {
            let id = PbrMaterialId(index);
            let data = assets.surface_data(id);
            let material = assets.pbr_material(id);
            let rebind = !replaced_views.is_empty()
                && [
                    material.base_color_texture,
                    material.back_face_texture,
                    material.emissive_texture,
                    material.metallic_roughness_texture,
                    material.normal_texture,
                ]
                .into_iter()
                .flatten()
                .any(|id| replaced_views.contains(&id));
            if !rebind && let Some(existing) = self.materials.get(index) {
                match (&existing.surface, data) {
                    (None, None) => continue,
                    (Some(old), Some(data))
                        if old.version == data.version
                            && old.bindings.extra_maps_current(assets) =>
                    {
                        continue;
                    }
                    _ => {}
                }
            }
            let authored = data.map(|data| Box::new(surface::Authored::new(assets, id, data)));
            // WebGPU can stall the presentation queue for hundreds of ms
            // compiling a new fragment program, even when pipeline creation
            // returns immediately. Prepare the main pass with the scene,
            // including effects that are initially invisible. Reflections
            // and other variants still share the normal on-demand cache.
            #[cfg(target_arch = "wasm32")]
            if authored.as_ref().is_some_and(|s| s.program.is_some()) {
                custom_programs.push((id, surface::Variant::new(1., false)));
            }
            let (metallic, roughness, unlit) = (
                match material.metallic {
                    value if value.is_finite() => value.clamp(0.0, 1.0),
                    _ => 0.0,
                },
                if material.roughness.is_finite() {
                    material.roughness.clamp(0.04, 1.0)
                } else {
                    0.8
                },
                if material.unlit { 1.0 } else { 0.0 },
            );
            let filtered = material
                .base_color_texture
                .is_some_and(|id| assets.texture_mip_levels(id) > 1);
            let uniform = MaterialUniform {
                surface: data.map_or_else(surface::Uniform::zeroed, surface::Uniform::new),
                base_color: material.base_color,
                emissive: [
                    material.emissive[0],
                    material.emissive[1],
                    material.emissive[2],
                    f32::from(matches!(
                        material.alpha_mode,
                        AlphaMode::Opaque | AlphaMode::Mask
                    )),
                ],
                metallic_roughness: [
                    metallic,
                    roughness,
                    unlit,
                    f32::from(material.normal_texture.is_some()),
                ],
                flags: [
                    f32::from(material.alpha_mode == AlphaMode::Mask),
                    data.map_or(0.5, |d| d.params.alpha_scissor),
                    f32::from(material.woven_pattern),
                    material.cloth_threads.max(0.0),
                ],
                grout_color: material.tile_grid.map_or([0.0; 4], |grid| {
                    let [r, g, b] = grid.grout_color;
                    [r, g, b, 1.0]
                }),
                tile_grid: material.tile_grid.map_or([0.0; 4], |grid| {
                    [
                        grid.size.max(0.0),
                        grid.joint_width.max(0.0),
                        grid.grout_roughness,
                        0.0,
                    ]
                }),
                diffuse_fill: material.diffuse_fill.map_or([0.0; 4], |fill| {
                    let [start, end] = fill.height_range.unwrap_or_default();
                    [fill.strength.clamp(0.0, 1.0), start, end, 0.0]
                }),
                surface_options: [
                    f32::from(material.print_filter),
                    f32::from(material.back_face_texture.is_some()),
                    material.reflectance.clamp(0.0, 1.0),
                    material.hover_border_width.max(0.0),
                ],
            };
            if !rebind
                && let Some(existing) = self.materials.get_mut(index)
                && let (Some(old), Some(new)) = (&existing.surface, &authored)
                && old.bindings == new.bindings
            {
                gpu.queue
                    .write_buffer(&existing.buffer, 0, bytemuck::bytes_of(&uniform));
                existing.surface = authored;
                existing.alpha_mode = material.alpha_mode;
                existing.double_sided = material.double_sided;
                self.cached_shadows = None;
                continue;
            }
            let array = authored.as_ref().and_then(|value| {
                value
                    .bindings
                    .array(gpu, assets, &mut self.mipmaps, &self.sampler)
            });
            let sampler = authored
                .as_ref()
                .map(|value| value.bindings.sampler(&gpu.device));
            let buffer = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("PBR material uniform"),
                    contents: bytemuck::bytes_of(&uniform),
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                });
            let base = material
                .base_color_texture
                .and_then(|texture| self.textures.get(texture.0))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_srgb.view);
            let metallic_roughness = material
                .metallic_roughness_texture
                .and_then(|texture| self.textures.get(texture.0))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_linear.view);
            let emissive = material
                .emissive_texture
                .and_then(|texture| self.textures.get(texture.0))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_srgb.view);
            let normal = material
                .normal_texture
                .and_then(|id| self.textures.get(id.0))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_linear.view);
            let back_face = material
                .back_face_texture
                .and_then(|id| self.textures.get(id.0))
                .map(|texture| &texture.view)
                .unwrap_or(&self.fallback_white_srgb.view);
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("PBR material bind group"),
                layout: &self.material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler.as_ref().unwrap_or(
                            if filtered {
                                &self.mip_sampler
                            } else {
                                &self.sampler
                            },
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(base),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(metallic_roughness),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(emissive),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(normal),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(back_face),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(
                            array.as_ref().unwrap_or(&self.fallback_array),
                        ),
                    },
                ],
            });
            self.cached_shadows = None;
            sync_slot(
                &mut self.materials,
                index,
                GpuMaterial {
                    buffer,
                    surface: authored,
                    bind_group,
                    alpha_mode: material.alpha_mode,
                    double_sided: material.double_sided,
                },
            );
        }
        #[cfg(target_arch = "wasm32")]
        self.surface_pipelines
            .resolve(&gpu.device, &mut self.materials, &custom_programs);
        for index in assets.model_mesh_ids() {
            let id = ModelMeshId(index);
            let version = assets.model_mesh_version(id);
            if self
                .meshes
                .get(index)
                .is_some_and(|mesh| mesh.version == version)
            {
                continue;
            }
            let mesh = assets.model_mesh(id);
            let packed = surface::vertices(assets, id);
            if let Some(existing) = self.meshes.get_mut(index)
                && existing.vertices.size() == std::mem::size_of_val(packed.as_slice()) as u64
                && existing.indices.size() == std::mem::size_of_val(mesh.indices.as_slice()) as u64
            {
                // Morph animation changes the positions but not the buffer capacity.
                gpu.queue
                    .write_buffer(&existing.vertices, 0, bytemuck::cast_slice(&packed));
                gpu.queue
                    .write_buffer(&existing.indices, 0, bytemuck::cast_slice(&mesh.indices));
                existing.radius = mesh.radius;
                existing.version = version;
                self.cached_shadows = None;
                continue;
            }
            let vertices = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("PBR mesh vertices"),
                    contents: bytemuck::cast_slice(&packed),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                });
            let indices = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("PBR mesh indices"),
                    contents: bytemuck::cast_slice(&mesh.indices),
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                });
            sync_slot(
                &mut self.meshes,
                index,
                GpuMesh {
                    version,
                    vertices,
                    indices,
                    index_count: mesh.indices.len() as u32,
                    radius: mesh.radius,
                },
            );
            self.cached_shadows = None;
        }
        self.surface_pipelines.retain_programs(&self.materials);
        self.synced_assets = Some(key);
    }
}

pub(super) fn create_solid_texture(
    gpu: &Gpu,
    label: &str,
    pixel: [u8; 4],
    srgb: bool,
) -> wgpu::TextureView {
    let format = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &pixel,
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
    texture.create_view(&Default::default())
}

fn upload_texture(
    gpu: &Gpu,
    label: &str,
    texture: &astrae_assets::model::Texture,
    levels: u32,
) -> wgpu::TextureView {
    let format = if texture.srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let size = wgpu::Extent3d {
        width: texture.width.max(1),
        height: texture.height.max(1),
        depth_or_array_layers: 1,
    };
    let handle = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | if levels > 1 {
                wgpu::TextureUsages::RENDER_ATTACHMENT
            } else {
                wgpu::TextureUsages::empty()
            }
            | if cfg!(test) {
                wgpu::TextureUsages::COPY_SRC
            } else {
                wgpu::TextureUsages::empty()
            },
        view_formats: &[],
    });
    write_texture_pixels(gpu, &handle, texture, 0..texture.height);
    handle.create_view(&Default::default())
}

fn write_texture_pixels(
    gpu: &Gpu,
    handle: &wgpu::Texture,
    texture: &astrae_assets::model::Texture,
    rows: std::ops::Range<u32>,
) {
    let stride = texture.width * 4;
    let mut target = handle.as_image_copy();
    target.origin.y = rows.start;
    let size = wgpu::Extent3d {
        height: rows.end - rows.start,
        ..handle.size()
    };
    gpu.queue.write_texture(
        target,
        &texture.rgba
            [(stride as usize * rows.start as usize)..(stride as usize * rows.end as usize)],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(stride),
            rows_per_image: Some(size.height),
        },
        size,
    );
}
