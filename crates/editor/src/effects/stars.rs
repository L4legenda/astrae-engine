use egui::{Painter, Rect};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{Uniform, fullscreen};
use crate::effects::MANAGER_LIST_RADIUS;

struct StarPipeline {
    pipeline: wgpu::RenderPipeline,
    panels: [Uniform; 6],
}

pub fn install_stars(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    let pipeline = fullscreen(
        device,
        format,
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/stars.wgsl")
        ),
        wgpu::BlendState::ALPHA_BLENDING,
    );
    let panels = std::array::from_fn(|_| Uniform::new(device, &pipeline, 32));
    renderer
        .callback_resources
        .insert(StarPipeline { pipeline, panels });
}

#[derive(Clone, Copy)]
pub enum StarPanel {
    Header,
    Sidebar,
    Drawer,
    Space,
    Inspector,
    ManagerList,
}

struct Stars {
    panel: StarPanel,
    rect: Rect,
    time: f32,
}

pub fn paint_stars(painter: &Painter, rect: Rect, time: f32, panel: StarPanel) {
    painter.add(Callback::new_paint_callback(
        rect,
        Stars { rect, panel, time },
    ));
}

impl CallbackTrait for Stars {
    fn prepare(
        &self,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let scale = screen.pixels_per_point;
        let field = resources
            .get::<StarPipeline>()
            .expect("installed starfield");
        let [opacity, speed, seed, radius] = match self.panel {
            StarPanel::Space => [0.70, 1., 5., 0.],
            StarPanel::ManagerList => [0.45, 0.7, 23., MANAGER_LIST_RADIUS * scale],
            _ => [0.26, 0.7, 37., 0.],
        };
        field.panels[self.panel as usize].write(
            queue,
            &[
                self.time,
                self.rect.width() * scale,
                self.rect.height() * scale,
                radius,
                opacity,
                speed,
                seed,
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
        let field = resources
            .get::<StarPipeline>()
            .expect("installed starfield");
        pass.set_pipeline(&field.pipeline);
        pass.set_bind_group(0, &field.panels[self.panel as usize].group, &[]);
        pass.draw(0..3, 0..1);
    }
}
