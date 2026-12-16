use anyhow::{Result, ensure};

use super::gpu::Gpu;
use super::prepare::Prepared;
use super::{DEPTH_FORMAT, INSTANCE_BYTES};

pub(super) fn write_instances(gpu: &Gpu, buffer: &mut wgpu::Buffer, prepared: &Prepared) {
    let bytes = bytemuck::cast_slice(&prepared.instances);
    let required = bytes.len() as u64;
    if required > buffer.size() {
        let capacity = required
            .next_power_of_two()
            .min(gpu.device.limits().max_buffer_size);
        *buffer = instance_buffer(&gpu.device, capacity);
    }
    if required != 0 {
        gpu.queue.write_buffer(buffer, 0, bytes);
    }
}

pub(super) fn validate_instance_count(gpu: &Gpu, count: usize) -> Result<()> {
    let count = u64::try_from(count)?;
    ensure!(
        count <= gpu.device.limits().max_buffer_size / INSTANCE_BYTES
            && count <= u64::from(u32::MAX),
        "scene exceeds the GPU's instance buffer capacity"
    );
    Ok(())
}

pub(super) fn uniform_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    })
}

pub(super) fn instance_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Reusable instance buffer"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub(super) fn depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Forward depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    depth.create_view(&Default::default())
}
