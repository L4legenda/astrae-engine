//! Temporal reconstruction for the PBR camera.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use super::{Gpu, pbr::PbrFrame, post::HDR_FORMAT};

const HALTON: [[f32; 2]; 8] = [
    [0.0, 0.0],
    [0.0, -1.0 / 6.0],
    [-0.25, 1.0 / 6.0],
    [0.25, -7.0 / 18.0],
    [-0.375, -1.0 / 18.0],
    [0.125, 5.0 / 18.0],
    [-0.125, -5.0 / 18.0],
    [0.375, 1.0 / 18.0],
];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    inverse_current_view_projection: [[f32; 4]; 4],
    previous_view_projection: [[f32; 4]; 4],
    current_eye: [f32; 4],
    previous_eye: [f32; 4],
    viewport: [f32; 4],
}

struct History {
    camera: Mat4,
    eye: Vec3,
    view: u32,
    time: f32,
    frames: u32,
}

impl History {
    fn usable(&self, frame: &PbrFrame<'_>) -> bool {
        self.view == frame.post.temporal_view
            && frame.time >= self.time
            && frame.time - self.time < 0.25
            && frame.camera_position.distance_squared(self.eye) < 4.0
    }
}

struct Targets {
    size: [u32; 2],
    history: [wgpu::TextureView; 2],
    resolved: wgpu::TextureView,
}

pub(crate) struct TemporalAa {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    targets: Targets,
    last: Option<History>,
    next: usize,
}

impl TemporalAa {
    pub(crate) fn new(gpu: &Gpu, size: [u32; 2]) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Temporal AA shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("taa.wgsl").into()),
        });
        let target = Some(wgpu::ColorTargetState {
            format: HDR_FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Temporal AA resolve"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("resolve"),
                compilation_options: Default::default(),
                targets: &[target.clone(), target],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Temporal AA uniform"),
                size: size_of::<Uniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("Temporal AA history sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            targets: Self::targets(device, size),
            last: None,
            next: 0,
        }
    }

    fn targets(device: &wgpu::Device, size: [u32; 2]) -> Targets {
        let view = |label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: HDR_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        Targets {
            size,
            history: [view("Temporal AA history A"), view("Temporal AA history B")],
            resolved: view("Temporal AA resolved HDR"),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.last = None;
    }

    pub(crate) fn jitter(&mut self, gpu: &Gpu, size: [u32; 2], frame: &PbrFrame<'_>) -> Mat4 {
        if self.targets.size != size {
            self.targets = Self::targets(&gpu.device, size);
            self.reset();
        }
        if self
            .last
            .as_ref()
            .is_some_and(|history| !history.usable(frame))
        {
            self.reset();
        }
        let index = self.last.as_ref().map_or(0, |last| last.frames);
        let [x, y] = HALTON[index as usize % HALTON.len()];
        let [width, height] = size.map(|n| n as f32);
        Mat4::from_translation(Vec3::new(2.0 * x / width, 2.0 * y / height, 0.0))
            * frame.view_projection
    }

    pub(crate) fn resolve(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        frame: &PbrFrame<'_>,
        motion: &wgpu::TextureView,
    ) -> &wgpu::TextureView {
        let previous = self.last.as_ref();
        let frames = previous.map_or(0, |last| last.frames);
        let viewport = self.targets.size.map(|n| n as f32);
        let uniform = Uniform {
            inverse_current_view_projection: frame.view_projection.inverse().to_cols_array_2d(),
            previous_view_projection: previous
                .map_or(Mat4::IDENTITY, |last| last.camera)
                .to_cols_array_2d(),
            current_eye: frame
                .camera_position
                .extend(f32::from(frame.reveal().is_some()))
                .to_array(),
            previous_eye: previous
                .map_or(Vec3::ZERO, |last| last.eye)
                .extend(0.0)
                .to_array(),
            viewport: [
                viewport[0],
                viewport[1],
                f32::from(previous.is_some()),
                frames.min(64) as f32,
            ],
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Temporal AA inputs"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(color),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(
                        &self.targets.history[1 - self.next],
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(motion),
                },
            ],
        });
        fn attachment(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Temporal AA resolve"),
            color_attachments: &[
                attachment(&self.targets.resolved),
                attachment(&self.targets.history[self.next]),
            ],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.last = Some(History {
            camera: frame.view_projection,
            eye: frame.camera_position,
            view: frame.post.temporal_view,
            time: frame.time,
            frames: frames.wrapping_add(1),
        });
        self.next = 1 - self.next;
        &self.targets.resolved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PostProcess;

    #[test]
    fn history_survives_camera_motion_and_rejects_view_cuts() {
        let last = History {
            camera: Mat4::IDENTITY,
            eye: Vec3::ZERO,
            view: 1,
            time: 12.0,
            frames: 8,
        };
        let frame = PbrFrame {
            view_projection: Mat4::IDENTITY,
            camera_position: Vec3::X * 0.05,
            ambient: [0.0; 3],
            clear: wgpu::Color::BLACK,
            lights: &[],
            objects: &[],
            viewport: [1280.0, 720.0],
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            time: 12.016,
            post: PostProcess {
                temporal_view: 1,
                ..Default::default()
            },
            environment: [0.0; 2],
        };
        assert!(last.usable(&frame));
        assert!(!last.usable(&PbrFrame {
            post: PostProcess {
                temporal_view: 2,
                ..frame.post
            },
            ..frame
        }));
        assert!(!last.usable(&PbrFrame { time: 4.0, ..frame }));
        assert!(!last.usable(&PbrFrame {
            time: 13.0,
            ..frame
        }));
        assert!(!last.usable(&PbrFrame {
            camera_position: Vec3::X * 10.0,
            ..frame
        }));
    }
}
