use std::sync::mpsc::sync_channel;

use anyhow::{Context, Result, ensure};

use crate::Gpu;

const QUERY_PAIR_BYTES: u64 = 16;

pub struct Timestamps {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
}

impl Timestamps {
    pub fn new(gpu: &Gpu, samples: usize) -> Option<Self> {
        if !gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return None;
        }
        let queries = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("Forward pass timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        });
        let resolve = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Timestamp resolve"),
            size: QUERY_PAIR_BYTES,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = readback(gpu, "Timestamp samples", samples as u64 * QUERY_PAIR_BYTES);
        Some(Self {
            queries,
            resolve,
            readback,
        })
    }

    pub fn writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }
    }

    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder, sample: usize) {
        encoder.resolve_query_set(&self.queries, 0..2, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(
            &self.resolve,
            0,
            &self.readback,
            sample as u64 * QUERY_PAIR_BYTES,
            QUERY_PAIR_BYTES,
        );
    }

    pub fn milliseconds(self, gpu: &Gpu) -> Result<Vec<f64>> {
        let period = f64::from(gpu.queue.get_timestamp_period());
        read_mapped(gpu, &self.readback, |bytes| {
            bytes
                .chunks_exact(QUERY_PAIR_BYTES as usize)
                .map(|pair| {
                    let start = u64::from_le_bytes(pair[..8].try_into().unwrap());
                    let end = u64::from_le_bytes(pair[8..].try_into().unwrap());
                    end.wrapping_sub(start) as f64 * period / 1_000_000.0
                })
                .collect()
        })
    }
}

pub struct Capture {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    readback: wgpu::Buffer,
    size: wgpu::Extent3d,
    pitch: u32,
}

impl Capture {
    pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Self {
        Self::try_new(gpu, width, height).expect("capture dimensions must fit the graphics device")
    }

    pub fn try_new(gpu: &Gpu, width: u32, height: u32) -> Result<Self> {
        let limits = gpu.device.limits();
        let max_dimension = limits.max_texture_dimension_2d;
        ensure!(
            (1..=max_dimension).contains(&width) && (1..=max_dimension).contains(&height),
            "capture {width}x{height} exceeds the device's texture size range (1..={max_dimension})"
        );
        let alignment = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let pitch = (4 * u64::from(width)).div_ceil(alignment) * alignment;
        let byte_count = pitch
            .checked_mul(u64::from(height))
            .context("capture size overflow")?;
        ensure!(
            byte_count <= limits.max_buffer_size,
            "capture {width}x{height} requires {byte_count} readback bytes but the device limit is {}",
            limits.max_buffer_size
        );
        let pitch = u32::try_from(pitch).context("capture row pitch exceeds u32")?;
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Benchmark color target"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let readback = readback(gpu, "Color readback", byte_count);
        Ok(Self {
            texture,
            view,
            readback,
            size,
            pitch,
        })
    }

    pub fn copy(&self, encoder: &mut wgpu::CommandEncoder) {
        self.copy_from(encoder, &self.texture, 0);
    }

    pub(crate) fn copy_from(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        mip_level: u32,
    ) {
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                mip_level,
                ..texture.as_image_copy()
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.pitch),
                    rows_per_image: Some(self.size.height),
                },
            },
            self.size,
        );
    }

    pub fn rgba(&self, gpu: &Gpu) -> Result<Vec<u8>> {
        read_mapped(gpu, &self.readback, |bytes| {
            let row_length = self.size.width as usize * 4;
            let mut rgba = Vec::with_capacity(row_length * self.size.height as usize);
            for row in bytes.chunks_exact(self.pitch as usize) {
                rgba.extend_from_slice(&row[..row_length]);
            }
            rgba
        })
    }
}

fn readback(gpu: &Gpu, label: &str, size: u64) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    })
}

fn read_mapped<T>(gpu: &Gpu, buffer: &wgpu::Buffer, read: impl FnOnce(&[u8]) -> T) -> Result<T> {
    let (send, receive) = sync_channel(1);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = send.send(result);
    });
    gpu.wait(None)?;
    receive.try_recv().context("missing buffer map result")??;
    let data = slice.get_mapped_range()?;
    let result = read(&data);
    drop(data);
    buffer.unmap();
    Ok(result)
}
