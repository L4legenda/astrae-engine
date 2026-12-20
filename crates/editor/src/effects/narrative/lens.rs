//! Refract the finished egui pixels, including the portrait, type and nearby stars.
//! Only a card-sized region stays on the GPU. No staging buffer or frame delay.
use astrae_render::Gpu;
use egui::{Context, Id, Rect, Ui};
use egui_wgpu::Renderer;

#[derive(Clone, Copy)]
pub(crate) struct PortraitLens {
    pass: u64,
    card: Rect,
    clip: Rect,
    phase: f32,
    scale: f32,
}

impl PortraitLens {
    fn id() -> Id {
        Id::unique("portrait-lens")
    }

    pub fn request(ui: &Ui, card: Rect, phase: f32) {
        // Leave the first orbit undisturbed until the shader's pulse starts.
        if !(0.20..1.0).contains(&phase) {
            return;
        }
        let lens = Self {
            pass: ui.ctx().cumulative_pass_nr(),
            card,
            clip: ui.clip_rect(),
            phase,
            scale: ui.pixels_per_point(),
        };
        ui.data_mut(|m| m.insert_temp(Self::id(), Some(lens)));
    }

    pub fn take(ctx: &Context) -> Option<Self> {
        // Ignore discarded layout passes and frames skipped by the presenter.
        let lens = ctx.data_mut(|m| m.remove_temp::<Option<Self>>(Self::id()))??;
        (lens.pass + 1 == ctx.cumulative_pass_nr()).then_some(lens)
    }

    pub fn apply(
        self,
        gpu: &Gpu,
        renderer: &mut Renderer,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        let frame = target.texture();
        let scale = self.scale;
        let region = self.card.expand(48.).intersect(self.clip);
        let x = (region.left() * scale).ceil() as u32;
        let y = (region.top() * scale).ceil() as u32;
        let right = ((region.right() * scale) as u32).min(frame.width());
        let bottom = ((region.bottom() * scale) as u32).min(frame.height());
        if right <= x || bottom <= y {
            return;
        }
        let size = wgpu::Extent3d {
            width: right - x,
            height: bottom - y,
            depth_or_array_layers: 1,
        };
        let pipeline = renderer
            .callback_resources
            .get_mut::<LensPipeline>()
            .expect("dialogue materials installed");
        pipeline.prepare_source(&gpu.device, frame.format(), size);
        let (source, group) = pipeline.region.as_ref().unwrap();
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x, y, z: 0 },
                ..frame.as_image_copy()
            },
            source.as_image_copy(),
            size,
        );
        let center = self.card.center() * scale - egui::vec2(x as f32, y as f32);
        let params = [
            center.x,
            center.y,
            self.card.width() * scale,
            self.card.height() * scale,
            self.phase,
            scale,
            size.width as f32,
            size.height as f32,
        ];
        gpu.queue
            .write_buffer(&pipeline.uniform, 0, bytemuck::cast_slice(&params));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Portrait gravitational lens"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_viewport(
            x as f32,
            y as f32,
            size.width as f32,
            size.height as f32,
            0.,
            1.,
        );
        pass.set_pipeline(&pipeline.render);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
}

struct LensPipeline {
    render: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    region: Option<(wgpu::Texture, wgpu::BindGroup)>,
}

pub(crate) fn install(renderer: &mut Renderer, device: &wgpu::Device, format: wgpu::TextureFormat) {
    let render = crate::effects::fullscreen(
        device,
        format,
        concat!(
            include_str!("../../shaders/fullscreen.wgsl"),
            include_str!("../../shaders/portrait_lens.wgsl")
        ),
        wgpu::BlendState::REPLACE,
    );
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Portrait lens coordinates"),
        size: 32,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    renderer.callback_resources.insert(LensPipeline {
        render,
        uniform,
        sampler,
        region: None,
    });
}

impl LensPipeline {
    fn prepare_source(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: wgpu::Extent3d,
    ) {
        if self
            .region
            .as_ref()
            .is_none_or(|(texture, _)| texture.size() != size)
        {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Portrait lens source"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Portrait lens bindings"),
                layout: &self.render.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.region = Some((texture, group));
        }
    }
}
