//! Downsample opt-in colour maps on upload. Filtering an sRGB view and writing
//! an sRGB attachment averages in linear light. Only the previous level is bound.
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Mipmaps(HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>);

impl Mipmaps {
    pub(super) fn generate(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        texture: &wgpu::Texture,
    ) {
        let format = texture.format();
        let pipeline = self.0.entry(format).or_insert_with(|| {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Colour mip filter"),
                source: wgpu::ShaderSource::Wgsl(include_str!("mipmap.wgsl").into()),
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Colour mip filter"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: None,
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: None,
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        });
        let layout = pipeline.get_bind_group_layout(0);
        for layer in 0..texture.depth_or_array_layers() {
            let level = |base_mip_level| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level,
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            };
            let mut source = level(0);
            for index in 1..texture.mip_level_count() {
                let target = level(index);
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Previous colour mip"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&source),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                });
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Generate colour mip"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..3, 0..1);
                drop(pass);
                source = target;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::PbrRenderer;
    use crate::{Capture, Gpu};
    use astrae_assets::{Assets, model::Texture};

    #[test]
    #[ignore = "requires a headless GPU adapter"]
    fn resident_srgb_textures_filter_in_linear_light_and_regenerate_after_edits() {
        let instance = crate::platform_instance();
        let gpu = pollster::block_on(Gpu::new(&instance, None, false)).unwrap();
        let mut assets = Assets::default();
        let id = assets.add_texture(Texture {
            label: "checker".into(),
            width: 4,
            height: 4,
            srgb: true,
            rgba: (0..16)
                .flat_map(|i| {
                    let x = if (i + i / 4) % 2 == 0 { 255 } else { 0 };
                    [x, x, x, 255]
                })
                .collect(),
        });
        let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, 4, 4);
        renderer.sync_assets(&gpu, &assets);
        assert_eq!(renderer.textures[id.0].view.texture().mip_level_count(), 1);
        let capture = Capture::new(&gpu, 1, 1);
        let mut read = |assets: &Assets| {
            renderer.sync_assets(&gpu, assets);
            let texture = renderer.textures[id.0].view.texture();
            assert_eq!(texture.mip_level_count(), 3);
            let mut encoder = gpu.encoder();
            capture.copy_from(&mut encoder, texture, 2);
            gpu.queue.submit([encoder.finish()]);
            capture.rgba(&gpu).unwrap()
        };
        assets.enable_texture_mipmaps(id);
        let pixel = read(&assets);
        assert!(
            pixel[..3].iter().all(|&v| (186..=189).contains(&v)),
            "{pixel:?}"
        );
        assert_eq!(pixel[3], 255);
        assets.edit_texture_rows(id, 0..2).unwrap().fill(0);
        let pixel = read(&assets);
        assert!(
            pixel[..3].iter().all(|&v| (135..=139).contains(&v)),
            "{pixel:?}"
        );
        assert!((127..=128).contains(&pixel[3]));
    }
}
