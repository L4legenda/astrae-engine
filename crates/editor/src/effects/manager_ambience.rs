use egui::{Rect, Ui};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{StarPanel, Uniform, fullscreen, paint_stars};

pub const MANAGER_LIST_RADIUS: f32 = 8.;

struct AmbiencePipeline {
    pipeline: wgpu::RenderPipeline,
    uniform: Uniform,
}

pub fn install_manager_ambience(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    let pipeline = fullscreen(
        device,
        format,
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/manager_ambience.wgsl")
        ),
        wgpu::BlendState::ALPHA_BLENDING,
    );
    let uniform = Uniform::new(device, &pipeline, 32);
    renderer
        .callback_resources
        .insert(AmbiencePipeline { pipeline, uniform });
}

struct Ambience {
    rect: Rect,
    time: f32,
    cursor: [f32; 4],
}

pub fn paint_manager_ambience(ui: &Ui, rect: Rect, modal_open: bool) {
    let (time, dt, pointer) = ui.input(|input| {
        let pointer = input
            .pointer
            .hover_pos()
            .filter(|&point| input.focused && !modal_open && rect.contains(point));
        (input.time as f32, input.stable_dt.min(0.05), pointer)
    });
    let target = pointer.map_or([0.5, 0.4, 0.], |point| {
        let uv = (point - rect.min) / rect.size();
        [uv.x, uv.y, 1.]
    });
    let target = [target[0], target[1], target[2], f32::from(modal_open)];
    let follow = 1. - (-dt * 5.).exp();
    let id = ui.scope_id().with("project_list_ambience");
    let cursor = ui.ctx().data_mut(|data| {
        let current = data.get_temp::<[f32; 4]>(id).unwrap_or([0.5, 0.4, 0., 0.]);
        let next = std::array::from_fn(|i| egui::lerp(current[i]..=target[i], follow));
        data.insert_temp(id, next);
        next
    });
    paint_stars(ui.painter(), rect, time, StarPanel::ManagerList);
    ui.painter().add(Callback::new_paint_callback(
        rect,
        Ambience { rect, time, cursor },
    ));
    super::request_ambient_frame(ui.ctx());
}

impl CallbackTrait for Ambience {
    fn prepare(
        &self,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let effect = resources
            .get::<AmbiencePipeline>()
            .expect("installed project manager ambience");
        let scale = screen.pixels_per_point;
        let metrics = [
            self.rect.width() * scale,
            self.rect.height() * scale,
            self.time,
            MANAGER_LIST_RADIUS * scale,
        ];
        effect
            .uniform
            .write(queue, [self.cursor, metrics].as_flattened());
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let effect = resources
            .get::<AmbiencePipeline>()
            .expect("installed project manager ambience");
        pass.set_pipeline(&effect.pipeline);
        pass.set_bind_group(0, &effect.uniform.group, &[]);
        pass.draw(0..3, 0..1);
    }
}
