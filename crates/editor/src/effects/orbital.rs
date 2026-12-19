use egui::Rect;
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{Uniform, fullscreen};

struct OrbitalPipeline {
    pipeline: wgpu::RenderPipeline,
    uniform: Uniform,
}

pub fn install_orbital(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    let pipeline = fullscreen(
        device,
        format,
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/orbital.wgsl")
        ),
        wgpu::BlendState::ALPHA_BLENDING,
    );
    let uniform = Uniform::new(device, &pipeline, 16);
    renderer
        .callback_resources
        .insert(OrbitalPipeline { pipeline, uniform });
}

struct Orbital {
    rect: Rect,
    time: f32,
}

pub fn paint_orbital(ui: &egui::Ui, rect: Rect) {
    if !rect.is_positive() || !ui.is_rect_visible(rect) {
        return;
    }
    let time = ui.input(|input| input.time as f32);
    ui.painter_at(rect)
        .add(Callback::new_paint_callback(rect, Orbital { rect, time }));
    super::request_ambient_frame(ui.ctx());
}

impl CallbackTrait for Orbital {
    fn prepare(
        &self,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let orbital = resources
            .get::<OrbitalPipeline>()
            .expect("installed orbital artwork");
        let scale = screen.pixels_per_point;
        orbital.uniform.write(
            queue,
            &[
                self.time,
                self.rect.width() * scale,
                self.rect.height() * scale,
                0.,
            ],
        );
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let orbital = resources
            .get::<OrbitalPipeline>()
            .expect("installed orbital artwork");
        pass.set_pipeline(&orbital.pipeline);
        pass.set_bind_group(0, &orbital.uniform.group, &[]);
        pass.draw(0..3, 0..1);
    }
}
