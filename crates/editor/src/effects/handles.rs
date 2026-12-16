use egui::{Painter, Rect};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{Uniform, fullscreen};

struct HandlePipeline {
    pipeline: wgpu::RenderPipeline,
    uniform: Uniform,
    srgb: bool,
}

pub fn install_handles(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    let pipeline = fullscreen(
        device,
        format,
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/handles.wgsl")
        ),
        wgpu::BlendState::ALPHA_BLENDING,
    );
    let uniform = Uniform::new(device, &pipeline, (60 * 16) as u64);
    renderer.callback_resources.insert(HandlePipeline {
        pipeline,
        uniform,
        srgb: format.is_srgb(),
    });
}

struct Handles {
    data: [[f32; 4]; 60],
}

pub fn paint_handles(
    painter: &Painter,
    origin: egui::Pos2,
    ends: [egui::Pos2; 3],
    colors: [egui::Color32; 3],
    scale: bool,
) {
    let full = ends
        .into_iter()
        .fold(Rect::from_two_pos(origin, origin), |rect, tip| {
            rect.union(Rect::from_two_pos(tip, tip))
        })
        .expand(16.);
    let rect = full.intersect(painter.clip_rect());
    if !rect.is_positive() {
        return;
    }
    let mut data = [[0.; 4]; 60];
    let point = |p: egui::Pos2| {
        let local = p - rect.min;
        [local.x, local.y, 1., 0.]
    };
    data[0] = [rect.width(), rect.height(), 1., f32::from(scale)];
    data[1] = point(origin);
    for (axis, (end, color)) in ends.into_iter().zip(colors).enumerate() {
        if (end - origin).length_sq() < 1. {
            continue;
        }
        data[2 + axis] = point(end);
        data[5 + axis] = color.to_array().map(|value| f32::from(value) / 255.);
        if scale {
            let basis = (end - origin).normalized();
            let side = egui::vec2(-basis.y, basis.x);
            let corners = [
                end - basis * 4. - side * 4.,
                end + basis * 4. - side * 4.,
                end + basis * 4. + side * 4.,
                end - basis * 4. + side * 4.,
            ];
            let ridge = egui::vec2(-2., -3.);
            let [a, b, c, d] = corners;
            for (face, corners) in [
                [a + ridge, b + ridge, b, a],
                [a, b, c, d],
                [b + ridge, c + ridge, c, b],
            ]
            .into_iter()
            .enumerate()
            {
                let start = 8 + (axis * 3 + face) * 4;
                data[start..start + 4].copy_from_slice(&corners.map(point));
            }
        }
    }
    painter.add(Callback::new_paint_callback(rect, Handles { data }));
}

impl CallbackTrait for Handles {
    fn prepare(
        &self,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let handles = resources
            .get::<HandlePipeline>()
            .expect("installed transform handles");
        let mut data = self.data;
        if handles.srgb {
            for color in &mut data[5..8] {
                for channel in &mut color[..3] {
                    *channel = if *channel <= 0.04045 {
                        *channel / 12.92
                    } else {
                        ((*channel + 0.055) / 1.055).powf(2.4)
                    };
                }
            }
        }
        handles.uniform.write(queue, data.as_flattened());
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let handles = resources
            .get::<HandlePipeline>()
            .expect("installed transform handles");
        pass.set_pipeline(&handles.pipeline);
        pass.set_bind_group(0, &handles.uniform.group, &[]);
        pass.draw(0..3, 0..1);
    }
}
