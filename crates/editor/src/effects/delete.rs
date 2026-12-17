//! Deletion effects ported from Bevy Editor's asset_black_hole.wesl and
//! asset_delete_blocked.wesl.
use std::collections::HashMap;

use egui::{Align2, FontId, Pos2, Rect, Ui};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{Uniform, fullscreen};
use crate::{editor::deletion::DELETE_MARGIN, theme::TEXT};

struct BlockedPipeline {
    pipeline: wgpu::RenderPipeline,
    uniform: Uniform,
}

struct BlackHolePipeline {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    srgb: bool,
    entries: HashMap<u64, BlackHoleEntry>,
}

struct BlackHoleEntry {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    _texture: wgpu::Texture,
    last_frame: u64,
}

pub fn install_delete(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    let blocked = fullscreen(
        device,
        format,
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/asset_delete_blocked.wgsl")
        ),
        wgpu::BlendState::ALPHA_BLENDING,
    );
    let blocked_uniform = Uniform::new(device, &blocked, 32);
    renderer.callback_resources.insert(BlockedPipeline {
        pipeline: blocked,
        uniform: blocked_uniform,
    });

    let black_hole = fullscreen(
        device,
        format,
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/asset_black_hole.wgsl")
        ),
        wgpu::BlendState::ALPHA_BLENDING,
    );
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Editor card snapshot sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    renderer.callback_resources.insert(BlackHolePipeline {
        pipeline: black_hole,
        sampler,
        srgb: format.is_srgb(),
        entries: HashMap::new(),
    });
}

struct Blocked {
    rect: Rect,
    age: f32,
    opacity: f32,
}

/// Paint the protective seal over a card whose file is open in the editor.
pub fn paint_delete_blocked(ui: &Ui, rect: Rect, age: f32, opacity: f32) {
    if !rect.is_positive()
        || !ui.is_rect_visible(rect)
        || age >= crate::editor::deletion::BLOCKED_DURATION
        || opacity <= 0.0001
    {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.add(Callback::new_paint_callback(
        rect,
        Blocked {
            rect,
            age,
            opacity,
        },
    ));
    let color = TEXT.gamma_multiply(opacity);
    painter.text(
        Pos2::new(rect.center().x, rect.center().y + 17.),
        Align2::CENTER_CENTER,
        "Удаление недоступно",
        FontId::proportional(13.),
        color,
    );
    for (index, line) in ["Сначала закройте", "вкладку файла"].into_iter().enumerate() {
        painter.text(
            Pos2::new(
                rect.center().x,
                rect.center().y + 35. + index as f32 * 14.,
            ),
            Align2::CENTER_CENTER,
            line,
            FontId::proportional(11.5),
            color,
        );
    }
    ui.ctx().request_repaint();
}

impl CallbackTrait for Blocked {
    fn prepare(
        &self,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let effect = resources
            .get::<BlockedPipeline>()
            .expect("installed delete blocked effect");
        let scale = screen.pixels_per_point;
        let values = [
            self.age,
            scale,
            self.opacity,
            0.,
            self.rect.width() * scale,
            self.rect.height() * scale,
            0.,
            0.,
        ];
        effect.uniform.write(queue, &values);
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let effect = resources
            .get::<BlockedPipeline>()
            .expect("installed delete blocked effect");
        pass.set_pipeline(&effect.pipeline);
        pass.set_bind_group(0, &effect.uniform.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

struct BlackHole {
    id: u64,
    frame: u64,
    card: Rect,
    snapshot: std::sync::Arc<egui::ColorImage>,
    progress: f32,
    seed: f32,
}

/// Paint the captured card being pulled into a black hole. `card` is in egui
/// points; the shader sees physical pixels and the margin around the card.
pub fn paint_black_hole(
    ui: &Ui,
    card: Rect,
    snapshot: std::sync::Arc<egui::ColorImage>,
    progress: f32,
    seed: f32,
    id: u64,
) {
    if !card.is_positive() || !ui.is_rect_visible(card) {
        return;
    }
    let rect = card.expand(DELETE_MARGIN);
    ui.painter().add(Callback::new_paint_callback(
        rect,
        BlackHole {
            id,
            frame: ui.ctx().cumulative_frame_nr(),
            card,
            snapshot,
            progress,
            seed,
        },
    ));
    ui.ctx().request_repaint();
}

impl CallbackTrait for BlackHole {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let effect = resources
            .get_mut::<BlackHolePipeline>()
            .expect("installed black hole effect");
        effect.entries.retain(|_, entry| {
            self.frame.saturating_sub(entry.last_frame) <= 90
        });
        if !effect.entries.contains_key(&self.id) {
            let layout = effect.pipeline.get_bind_group_layout(0);
            let image = &self.snapshot;
            let width = image.size[0].max(1) as u32;
            let height = image.size[1].max(1) as u32;
            let format = if effect.srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Editor captured card"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                image.as_raw(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            let view = texture.create_view(&Default::default());
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Editor black hole state"),
                size: 32,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Editor black hole bindings"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&effect.sampler),
                    },
                ],
            });
            effect.entries.insert(
                self.id,
                BlackHoleEntry {
                    buffer,
                    bind_group,
                    _texture: texture,
                    last_frame: self.frame,
                },
            );
        }
        let entry = effect
            .entries
            .get_mut(&self.id)
            .expect("black hole entry was inserted");
        entry.last_frame = self.frame;
        let scale = screen.pixels_per_point;
        let values = [
            self.progress,
            self.card.width() * scale,
            self.card.height() * scale,
            self.seed,
            (self.card.width() + DELETE_MARGIN * 2.) * scale,
            (self.card.height() + DELETE_MARGIN * 2.) * scale,
            0.,
            0.,
        ];
        queue.write_buffer(&entry.buffer, 0, bytemuck::cast_slice(&values));
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let effect = resources
            .get::<BlackHolePipeline>()
            .expect("installed black hole effect");
        let entry = effect
            .entries
            .get(&self.id)
            .expect("black hole entry was prepared");
        pass.set_pipeline(&effect.pipeline);
        pass.set_bind_group(0, &entry.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a GPU"]
    fn delete_effect_pipelines_compile() {
        use std::sync::Arc;

        use egui::{Color32, ColorImage, Rect, vec2};

        let instance = astrae_render::platform_instance();
        let gpu = pollster::block_on(astrae_render::Gpu::new(&instance, None, false)).unwrap();
        let mut renderer = egui_wgpu::Renderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba8Unorm,
            Default::default(),
        );
        install_delete(&mut renderer, &gpu.device, wgpu::TextureFormat::Rgba8Unorm);
        let screen = ScreenDescriptor {
            size_in_pixels: [128, 128],
            pixels_per_point: 1.,
        };
        let mut encoder = gpu.encoder();
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(80., 100.));
        let black_hole = BlackHole {
            id: 1,
            frame: 1,
            card: rect,
            snapshot: Arc::new(ColorImage::filled([8, 8], Color32::WHITE)),
            progress: 0.5,
            seed: 1.,
        };
        black_hole.prepare(
            &gpu.device,
            &gpu.queue,
            &screen,
            &mut encoder,
            &mut renderer.callback_resources,
        );
        let blocked = Blocked {
            rect,
            age: 0.5,
            opacity: 0.5,
        };
        blocked.prepare(
            &gpu.device,
            &gpu.queue,
            &screen,
            &mut encoder,
            &mut renderer.callback_resources,
        );
    }
}
