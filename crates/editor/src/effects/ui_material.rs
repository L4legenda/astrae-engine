//! The timeline, image controls and dialogue canvas share the same cropped
//! fullscreen triangle and a per-pipeline pool of uniforms reused each frame.
use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{Color32, Painter, Rect};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{Uniform, fullscreen};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Canvas,
    Connection,
    Effect,
    Picker,
    BrushRail,
    Film,
    Gradient,
    Drop,
    LayerDrag,
    Flyout,
    Parameter,
    Portrait,
    Signal,
}

struct Pipeline {
    render: wgpu::RenderPipeline,
    pool: Vec<Uniform>,
    frame: u64,
    used: usize,
}

struct Materials {
    pipelines: [Pipeline; 13],
    srgb: bool,
}

pub fn install(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    super::narrative::install(renderer, device, format);
    macro_rules! shader {
        ($name:literal) => {
            concat!(
                include_str!("../shaders/fullscreen.wgsl"),
                include_str!("../shaders/ui_material.wgsl"),
                include_str!(concat!("../shaders/", $name, ".wgsl")),
            )
        };
    }
    let pipelines = [
        shader!("narrative_canvas"),
        shader!("narrative_connection"),
        shader!("narrative_effect"),
        shader!("narrative_picker"),
        shader!("image_brush_rail_fx"),
        shader!("image_animation_fx"),
        shader!("image_gradient"),
        shader!("image_color_drop_fx"),
        shader!("image_layer_drag_fx"),
        shader!("image_layer_flyout_fx"),
        shader!("image_layer_parameter"),
        shader!("narrative_portrait"),
        shader!("narrative_signal"),
    ]
    .map(|source| Pipeline {
        render: fullscreen(device, format, source, wgpu::BlendState::ALPHA_BLENDING),
        pool: Vec::new(),
        frame: 0,
        used: 0,
    });
    renderer.callback_resources.insert(Materials {
        pipelines,
        srgb: format.is_srgb(),
    });
}

pub(super) type Params = [[f32; 4]; 7];

struct Draw {
    kind: Kind,
    frame: u64,
    values: Params,
    slot: AtomicUsize,
}

impl CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let materials = resources
            .get_mut::<Materials>()
            .expect("UI materials installed");
        let pipeline = &mut materials.pipelines[self.kind as usize];
        if pipeline.frame != self.frame {
            pipeline.frame = self.frame;
            pipeline.used = 0;
        }
        let slot = pipeline.used;
        if slot == pipeline.pool.len() {
            pipeline.pool.push(Uniform::new(
                device,
                &pipeline.render,
                size_of::<Params>() as u64,
            ));
        }
        let mut values = self.values;
        values[1][0] = f32::from(materials.srgb);
        pipeline.pool[slot].write(queue, values.as_flattened());
        self.slot.store(slot, Ordering::Relaxed);
        pipeline.used += 1;
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let materials = resources
            .get::<Materials>()
            .expect("UI materials installed");
        let pipeline = &materials.pipelines[self.kind as usize];
        pass.set_pipeline(&pipeline.render);
        pass.set_bind_group(
            0,
            &pipeline.pool[self.slot.load(Ordering::Relaxed)].group,
            &[],
        );
        pass.draw(0..3, 0..1);
    }
}

pub(super) fn paint(painter: &Painter, rect: Rect, kind: Kind, values: Params) {
    paint_at(painter, rect, kind, values, None);
}

pub(super) fn paint_at(
    painter: &Painter,
    rect: Rect,
    kind: Kind,
    mut values: Params,
    slot: Option<egui::layers::ShapeIdx>,
) {
    let clip = rect
        .intersect(painter.clip_rect())
        .intersect(painter.ctx().viewport_rect());
    if !clip.is_positive() || !rect.is_finite() {
        return;
    }
    // egui clamps the viewport at the screen edges. Preserve the original UVs
    // so panning a node off-screen cannot squash or detach the visible wire.
    let offset = (clip.min - rect.min) / rect.size();
    let scale = clip.size() / rect.size();
    values[0] = [offset.x, offset.y, scale.x, scale.y];
    values[1] = [
        0.,
        rect.width(),
        rect.height(),
        painter.ctx().pixels_per_point(),
    ];
    let callback = Callback::new_paint_callback(
        clip,
        Draw {
            kind,
            frame: painter.ctx().cumulative_frame_nr(),
            values,
            slot: AtomicUsize::new(0),
        },
    );
    if let Some(slot) = slot {
        painter.set(slot, callback);
    } else {
        painter.add(callback);
    }
}

pub(super) fn tint(color: Color32, alpha: f32) -> [f32; 4] {
    let [r, g, b, _] = egui::Rgba::from(color).to_array();
    [r, g, b, alpha]
}
