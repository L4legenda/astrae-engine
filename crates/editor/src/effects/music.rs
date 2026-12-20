//! Independent uniforms let the playing track and a disappearing library row
//! animate in the same render pass.
use super::{Uniform, fullscreen};
use egui::{Painter, Rect};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

struct MusicPipeline {
    pipeline: wgpu::RenderPipeline,
    params: Uniform,
    srgb: bool,
    dissolve: wgpu::RenderPipeline,
    row: Uniform,
}

pub fn install_music(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    let pipeline = fullscreen(
        device,
        format,
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/music.wgsl")
        ),
        wgpu::BlendState::REPLACE,
    );
    let dissolve = fullscreen(
        device,
        format,
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/track_dissolve.wgsl")
        ),
        wgpu::BlendState::ALPHA_BLENDING,
    );
    renderer.callback_resources.insert(MusicPipeline {
        row: Uniform::new(device, &dissolve, 32),
        dissolve,
        params: Uniform::new(device, &pipeline, 48),
        pipeline,
        srgb: format.is_srgb(),
    });
}

struct TrackDissolve {
    rect: Rect,
    progress: f32,
    seed: u32,
}

pub fn paint_track_dissolve(painter: &Painter, rect: Rect, progress: f32, seed: u32) {
    painter
        .with_clip_rect(rect)
        .add(Callback::new_paint_callback(
            rect,
            TrackDissolve {
                rect,
                progress,
                seed,
            },
        ));
}

impl CallbackTrait for TrackDissolve {
    fn prepare(
        &self,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let fx = resources
            .get::<MusicPipeline>()
            .expect("installed music waves");
        fx.row.write(
            queue,
            &[
                self.rect.width(),
                self.rect.height(),
                self.progress,
                (self.seed % 997) as f32,
                screen.pixels_per_point,
                f32::from(fx.srgb),
                0.,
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
        let fx = resources
            .get::<MusicPipeline>()
            .expect("installed music waves");
        pass.set_pipeline(&fx.dissolve);
        pass.set_bind_group(0, &fx.row.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub struct MusicWaves {
    pub rect: Rect,
    pub header: f32,
    pub seed: u32,
    pub time: f32,
    pub energy: [f32; 3],
    pub reveal: Option<f32>,
}

impl MusicWaves {
    pub fn paint(self, painter: &Painter) {
        painter
            .with_clip_rect(self.rect)
            .add(Callback::new_paint_callback(self.rect, self));
    }
}

impl CallbackTrait for MusicWaves {
    fn prepare(
        &self,
        _: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let waves = resources
            .get::<MusicPipeline>()
            .expect("installed music waves");
        let hash = self.seed.wrapping_mul(0x9e37_79b9);
        let phase = (hash as f32 / u32::MAX as f32) * std::f32::consts::TAU;
        let [bass, mid, treble] = self.energy;
        waves.params.write(
            queue,
            &[
                self.rect.width(),
                self.rect.height(),
                self.time,
                phase,
                bass,
                mid,
                treble,
                self.reveal.unwrap_or(2.),
                screen.pixels_per_point,
                f32::from(waves.srgb),
                self.header,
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
        let waves = resources
            .get::<MusicPipeline>()
            .expect("installed music waves");
        pass.set_pipeline(&waves.pipeline);
        pass.set_bind_group(0, &waves.params.group, &[]);
        pass.draw(0..3, 0..1);
    }
}
