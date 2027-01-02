//! An isolated egui context keeps the game's fonts, input and texture IDs intact.
use astrae_render::Gpu;
use egui::{Context, FullOutput};
use egui_wgpu::{Renderer, ScreenDescriptor};
use winit::{event::WindowEvent, window::Window};

pub(super) struct Layer {
    input: egui_winit::State,
    renderer: Option<Renderer>,
    adapter: String,
}

impl Layer {
    pub fn new(window: &Window) -> Self {
        let ctx = Context::default();
        super::panel::style(&ctx);
        let input = egui_winit::State::new(
            ctx,
            egui::ViewportId::ROOT,
            window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        Self {
            input,
            renderer: None,
            adapter: String::new(),
        }
    }

    pub fn editing(&self) -> bool {
        self.input.egui_ctx().text_edit_focused()
    }

    pub fn event(&mut self, window: &Window, event: &WindowEvent) {
        if self.input.on_window_event(window, event).repaint {
            window.request_redraw();
        }
    }

    pub fn release(&mut self, window: &Window) {
        super::cancel_input(&mut self.input);
        window.set_cursor(winit::window::CursorIcon::Default);
    }

    pub fn paint(
        &mut self,
        window: &Window,
        gpu: &Gpu,
        target: &wgpu::TextureView,
        interactive: bool,
        mut show: impl FnMut(&Context, &str),
    ) {
        let renderer = self.renderer.get_or_insert_with(|| {
            let info = gpu.adapter.get_info();
            self.adapter = format!("{} · {:?}", info.name, info.backend);
            Renderer::new(&gpu.device, target.texture().format(), Default::default())
        });
        let raw = self.input.take_egui_input(window);
        let ctx = self.input.egui_ctx().clone();
        let mut output = ctx.run_ui(raw, |ui| show(ui.ctx(), &self.adapter));
        if interactive {
            self.input
                .handle_platform_output(window, std::mem::take(&mut output.platform_output));
        }
        render(&ctx, renderer, gpu, target, output);
    }
}

pub(super) fn render(
    ctx: &Context,
    renderer: &mut Renderer,
    gpu: &Gpu,
    target: &wgpu::TextureView,
    mut output: FullOutput,
) {
    let screen = ScreenDescriptor {
        size_in_pixels: [target.texture().width(), target.texture().height()],
        pixels_per_point: output.pixels_per_point,
    };
    let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
    for (id, patches) in output.textures_delta.set.drain() {
        for patch in patches {
            renderer.update_texture(&gpu.device, &gpu.queue, id, &patch);
        }
    }
    let mut encoder = gpu.encoder();
    let commands = renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Astrae debug UI"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, &jobs, &screen);
    }
    gpu.queue
        .submit(commands.into_iter().chain([encoder.finish()]));
    for id in output.textures_delta.free.drain() {
        renderer.free_texture(&id);
    }
}
