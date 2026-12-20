use std::sync::mpsc::{self, Receiver, TryRecvError};

use astrae_render::Gpu;
use egui::{Color32, ColorImage, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Crop {
    origin: [u32; 2],
    size: [u32; 2],
}

impl Crop {
    fn new(rect: Rect, scale: f32, [width, height]: [u32; 2]) -> Option<Self> {
        let left = (rect.left() * scale).floor() as u32;
        let top = (rect.top() * scale).floor() as u32;
        let right = ((rect.right() * scale).ceil() as u32).min(width);
        let bottom = ((rect.bottom() * scale).ceil() as u32).min(height);
        (right > left && bottom > top).then(|| Self {
            origin: [left, top],
            size: [right - left, bottom - top],
        })
    }

    fn pitch(self) -> u32 {
        (self.size[0] * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    }
}

pub(super) struct CaptureTarget {
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
}

impl CaptureTarget {
    pub(super) fn new(gpu: &Gpu, size: [u32; 2], format: wgpu::TextureFormat) -> Self {
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Editor card capture composite"),
                source: wgpu::ShaderSource::Wgsl(
                    include_str!("../shaders/card_capture.wgsl").into(),
                ),
            });
        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Editor card capture composite"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        let (texture, view, bind_group) = Self::new_texture(gpu, &pipeline, size, format);
        Self {
            texture,
            view,
            pipeline,
            bind_group,
        }
    }

    fn new_texture(
        gpu: &Gpu,
        pipeline: &wgpu::RenderPipeline,
        [width, height]: [u32; 2],
        format: wgpu::TextureFormat,
    ) -> (wgpu::Texture, wgpu::TextureView, wgpu::BindGroup) {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Editor card capture source"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Editor card capture source"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        (texture, view, group)
    }

    pub(super) fn resize(&mut self, gpu: &Gpu, size: [u32; 2]) {
        if size == [self.texture.width(), self.texture.height()] {
            return;
        }
        (self.texture, self.view, self.bind_group) =
            Self::new_texture(gpu, &self.pipeline, size, self.texture.format());
    }

    pub(super) fn composite(&self, encoder: &mut wgpu::CommandEncoder, swap: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Present editor card capture frame"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: swap,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub(super) struct CaptureReadback {
    id: u64,
    buffer: wgpu::Buffer,
    crop: Crop,
    format: wgpu::TextureFormat,
}

impl CaptureReadback {
    pub(super) fn encode(
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        id: u64,
        rect: Rect,
        scale: f32,
    ) -> Option<Self> {
        let crop = Crop::new(rect, scale, [source.width(), source.height()])?;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Editor card pixels"),
            size: u64::from(crop.pitch()) * u64::from(crop.size[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: source,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: crop.origin[0],
                    y: crop.origin[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(crop.pitch()),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: crop.size[0],
                height: crop.size[1],
                depth_or_array_layers: 1,
            },
        );
        Some(Self {
            id,
            buffer,
            crop,
            format: source.format(),
        })
    }
    pub(super) fn map(self) -> PendingCapture {
        let (send, receive) = mpsc::channel();
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = send.send(result);
            });
        PendingCapture {
            readback: self,
            receive,
        }
    }

    fn image(&self) -> Option<ColorImage> {
        let data = self.buffer.slice(..).get_mapped_range().ok()?;
        let image = decode(
            self.format,
            &data,
            self.crop.size,
            self.crop.pitch() as usize,
        );
        drop(data);
        self.buffer.unmap();
        image
    }
}

pub(super) struct PendingCapture {
    readback: CaptureReadback,
    receive: Receiver<Result<(), wgpu::BufferAsyncError>>,
}

impl PendingCapture {
    pub(super) fn complete(&self) -> Option<(u64, Option<ColorImage>)> {
        match self.receive.try_recv() {
            Err(TryRecvError::Empty) => None,
            Ok(Ok(())) => Some((self.readback.id, self.readback.image())),
            _ => Some((self.readback.id, None)),
        }
    }
}

pub(super) fn decode(
    format: wgpu::TextureFormat,
    data: &[u8],
    [width, height]: [u32; 2],
    pitch: usize,
) -> Option<ColorImage> {
    let [r, g, b] = match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => [0, 1, 2],
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => [2, 1, 0],
        _ => return None,
    };
    let pixels = data
        .chunks_exact(pitch)
        .flat_map(|row| {
            row[..width as usize * 4]
                .chunks_exact(4)
                .map(|p| Color32::from_rgba_premultiplied(p[r], p[g], p[b], p[3]))
        })
        .collect();
    Some(ColorImage::new([width as usize, height as usize], pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_keeps_the_original_crop_dimensions_after_resize() {
        let rect = Rect::from_min_max(egui::pos2(1.25, 3.0), egui::pos2(5.75, 12.0));
        let original = Crop::new(rect, 2., [20, 24]).unwrap();
        let smaller = Crop::new(rect, 2., [10, 10]).unwrap();
        assert_eq!(original.origin, [2, 6]);
        assert_eq!(original.size, [10, 18]);
        assert_eq!(smaller.size, [8, 4]);
        let pitch = original.pitch() as usize;
        let mut bytes = vec![0; pitch * original.size[1] as usize];
        bytes[..4].copy_from_slice(&[30, 20, 10, 255]);
        let image = decode(
            wgpu::TextureFormat::Bgra8UnormSrgb,
            &bytes,
            original.size,
            pitch,
        )
        .unwrap();
        assert_eq!(image.resolution(), [10, 18]);
        assert_eq!(image.pixels()[0], Color32::from_rgb(10, 20, 30));
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn pending_card_survives_resize_of_capture_target() {
        let gpu =
            pollster::block_on(Gpu::new(&astrae_render::platform_instance(), None, false)).unwrap();
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let mut target = CaptureTarget::new(&gpu, [24, 24], format);
        let swap = CaptureTarget::new(&gpu, [24, 24], format);
        let mut encoder = gpu.encoder();
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 1.,
                        g: 0.,
                        b: 0.,
                        a: 1.,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let rect = Rect::from_min_max(egui::pos2(5., 6.), egui::pos2(10., 12.));
        target.composite(&mut encoder, &swap.view);
        let readback =
            CaptureReadback::encode(&gpu, &mut encoder, &target.texture, 42, rect, 2.).unwrap();
        let submission = gpu.queue.submit([encoder.finish()]);
        let pending = readback.map();
        target.resize(&gpu, [8, 8]);
        gpu.wait(Some(submission)).unwrap();
        let (id, image) = pending.complete().unwrap();
        let image = image.unwrap();
        assert_eq!(id, 42);
        assert_eq!(image.resolution(), [10, 12]);
        assert!(image.pixels().iter().all(|&pixel| pixel == Color32::RED));
    }
}
