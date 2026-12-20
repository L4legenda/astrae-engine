mod button;
mod delete;
mod handles;
mod manager_ambience;
mod music;
pub(crate) mod narrative;
mod orbital;
pub(crate) mod photo;
mod stars;
pub(crate) mod ui_material;

pub use button::{
    ManagerActionFx, button_fx, install_buttons, paint_button_fx, paint_dialogue_button_fx,
    paint_outline_button_fx, paint_regular_button_fx,
};
pub use delete::{install_delete, paint_black_hole, paint_delete_blocked};
pub use handles::{install_handles, paint_handles};
pub use manager_ambience::{MANAGER_LIST_RADIUS, install_manager_ambience, paint_manager_ambience};
pub use music::{MusicWaves, install_music, paint_track_dissolve};
pub use orbital::{install_orbital, paint_orbital};
pub use stars::{StarPanel, install_stars, paint_stars};

use astrae_render::EditorShading;
use glam::{Mat4, Vec3};

/// Upload every patch for a texture in order. Release retired textures after submission.
pub(crate) fn upload_textures(
    renderer: &mut egui_wgpu::Renderer,
    gpu: &astrae_render::Gpu,
    mut changes: egui::TexturesDelta,
) -> impl Iterator<Item = egui::TextureId> + use<> {
    for (id, patches) in changes.set.drain() {
        for patch in patches {
            renderer.update_texture(&gpu.device, &gpu.queue, id, &patch);
        }
    }
    std::mem::take(&mut changes.free).into_iter()
}

struct Uniform {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl Uniform {
    fn new(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline, size: u64) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        Self { buffer, group }
    }

    fn write(&self, queue: &wgpu::Queue, values: &[f32]) {
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(values));
    }
}

fn fullscreen(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    source: &'static str,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Editor scene effects"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Editor scene effects"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

pub struct Backdrop {
    pipeline: wgpu::RenderPipeline,
    data: Uniform,
}

impl Backdrop {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let behind = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = fullscreen(
            device,
            format,
            concat!(
                include_str!("shaders/fullscreen.wgsl"),
                include_str!("shaders/viewport.wgsl")
            ),
            wgpu::BlendState {
                color: behind,
                alpha: behind,
            },
        );
        let data = Uniform::new(device, &pipeline, 96);
        Self { pipeline, data }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clip_from_world: Mat4,
        eye: Vec3,
        grid: bool,
        shading: EditorShading,
    ) {
        let mut params = [0.; 24];
        params[..16].copy_from_slice(&clip_from_world.inverse().to_cols_array());
        params[16..20].copy_from_slice(&eye.extend(f32::from(grid)).to_array());
        params[20..].copy_from_slice(&match shading {
            EditorShading::Wire | EditorShading::Solid => [0.045, 0.048, 0.055, 1.],
            EditorShading::Material => [0.135, 0.14, 0.15, 1.],
            EditorShading::Lit => [0.; 4],
        });
        self.data.write(queue, &params);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Editor viewport backdrop and world grid"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.data.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Keep decorative effects moving when the window otherwise has no work.
pub fn request_ambient_frame(ctx: &egui::Context) {
    // egui subtracts its predicted frame interval from delayed requests.
    let predicted = ctx.input(|input| input.predicted_dt);
    ctx.request_repaint_after(std::time::Duration::from_secs_f32(1. / 30. + predicted));
}
