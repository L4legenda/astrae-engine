//! GPU materials used exclusively by the dialogue workspace. Each visible
//! primitive gets a distinct uniform until egui has submitted the whole frame.
mod lens;
pub(crate) use lens::PortraitLens;

use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{Color32, Painter, Pos2, Rect, Vec2};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{Uniform, fullscreen};

#[derive(Clone, Copy)]
enum Kind {
    Canvas,
    Connection,
    Effect,
    Picker,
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
    pipelines: [Pipeline; 6],
    srgb: bool,
}

pub fn install(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    macro_rules! shader {
        ($name:literal) => {
            concat!(
                include_str!("../shaders/fullscreen.wgsl"),
                include_str!("../shaders/narrative.wgsl"),
                include_str!(concat!("../shaders/narrative_", $name, ".wgsl")),
            )
        };
    }
    let pipelines = [
        shader!("canvas"),
        shader!("connection"),
        shader!("effect"),
        shader!("picker"),
        shader!("portrait"),
        shader!("signal"),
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
    lens::install(renderer, device, format);
}

type Params = [[f32; 4]; 7];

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
            .expect("dialogue materials installed");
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
            .expect("dialogue materials installed");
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

fn paint(painter: &Painter, rect: Rect, kind: Kind, mut values: Params) {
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
    values[1] = [0., rect.width(), rect.height(), 0.];
    painter.add(Callback::new_paint_callback(
        clip,
        Draw {
            kind,
            frame: painter.ctx().cumulative_frame_nr(),
            values,
            slot: AtomicUsize::new(0),
        },
    ));
}

fn tint(color: Color32, alpha: f32) -> [f32; 4] {
    let [r, g, b, _] = egui::Rgba::from(color).to_array();
    [r, g, b, alpha]
}

pub fn canvas(painter: &Painter, rect: Rect, pan: Vec2, zoom: f32, time: f32) {
    let mut values = Params::default();
    values[2] = [pan.x, pan.y, zoom, time];
    paint(painter, rect, Kind::Canvas, values);
}

#[derive(Clone, Copy)]
pub enum Wire {
    Normal {
        selected: bool,
        highlighted: bool,
        replaced: bool,
    },
    Arrive(f32),
    Break(f32),
    Drag {
        time: f32,
        valid: bool,
    },
}

pub fn connection(painter: &Painter, a: Pos2, b: Pos2, zoom: f32, wire: Wire) {
    use crate::theme::{FOCUS, OK};
    let bend = Vec2::X * ((b.x - a.x).abs() * 0.5).max(75. * zoom);
    let (c1, c2) = (a + bend, b - bend);
    let rect = Rect::from_min_max(
        a.min(b).min(c1).min(c2).floor(),
        a.max(b).max(c1).max(c2).ceil(),
    )
    .expand(18.);
    let (color, width, motion) = match wire {
        Wire::Normal { replaced: true, .. } => (tint(FOCUS, 0.14), 1.7, [1., 0., 0., 0.]),
        Wire::Normal {
            highlighted: true, ..
        } => (tint(OK, 1.), 2.8, [1., 0., 0., 1.]),
        Wire::Normal { selected, .. } => (
            tint(FOCUS, if selected { 0.85 } else { 0.48 }),
            1.7,
            [1., 0., 0., 0.],
        ),
        Wire::Arrive(t) => (tint(FOCUS, 0.85), 1.7, [t, 0., 1., 0.]),
        Wire::Break(t) => (tint(FOCUS, 0.7), 1.7, [t, 0., 2., 0.]),
        Wire::Drag { time, valid } => (
            tint(if valid { OK } else { FOCUS }, 1.),
            1.7,
            [1., time, 3., 0.],
        ),
    };
    let pair = |a: Pos2, b: Pos2| {
        [
            a.x - rect.min.x,
            a.y - rect.min.y,
            b.x - rect.min.x,
            b.y - rect.min.y,
        ]
    };
    let mut values = Params::default();
    values[2] = [rect.width(), rect.height(), width, 0.];
    values[3] = color;
    values[4] = motion;
    values[5] = pair(a, b);
    values[6] = pair(c1, c2);
    paint(painter, rect, Kind::Connection, values);
}

pub fn card(painter: &Painter, rect: Rect, color: Color32, zoom: f32, phase: f32, removing: bool) {
    let rect = rect.expand(20.);
    let mut values = Params::default();
    values[2] = [rect.width(), rect.height(), phase, f32::from(removing)];
    values[3] = tint(color, zoom);
    paint(painter, rect, Kind::Effect, values);
}

/// The same aperture clips the real controls and positions the two wavefronts.
#[derive(Clone, Copy)]
pub struct Signal {
    pub rect: Rect,
    pub zoom: f32,
    pub life: f32,
    pub closing: bool,
}

impl Signal {
    pub fn aperture(self) -> Rect {
        let t = egui::remap_clamp(self.life, 0.24..=0.90, 0.0..=1.0);
        let open = t * t * (3. - 2. * t);
        // Keep the source near the speech field even on lines with many answers.
        let source = self.rect.top() + (self.rect.height() * 0.5).min(220. * self.zoom);
        let full = self.rect.expand(8. * self.zoom);
        full.with_min_y(egui::lerp(source..=full.top(), open))
            .with_max_y(egui::lerp(source..=full.bottom(), open))
    }

    pub fn paint(self, painter: &Painter) {
        let mut values = Params::default();
        let band = self.aperture();
        values[2] = [
            self.rect.width(),
            self.rect.height(),
            self.life,
            f32::from(self.closing),
        ];
        values[3] = tint(crate::theme::FOCUS, self.zoom);
        values[4] = [
            band.top() - self.rect.top(),
            band.bottom() - self.rect.top(),
            0.,
            0.,
        ];
        paint(
            painter,
            self.rect.expand(28. * self.zoom),
            Kind::Signal,
            values,
        );
    }
}

#[derive(Clone, Copy)]
pub enum PortraitEffect {
    Eclipse(f32),
    Dust(f32),
}

pub fn portrait(painter: &Painter, rect: Rect, effect: PortraitEffect, opacity: f32) {
    let mut values = Params::default();
    let (phase, mode) = match effect {
        PortraitEffect::Dust(t) => (t, 0.),
        PortraitEffect::Eclipse(t) => (t, 1.),
    };
    values[2] = [rect.width(), rect.height(), phase, opacity];
    values[3] = tint(crate::theme::FOCUS, 1.);
    values[4][0] = mode;
    paint(painter, rect.expand(6.), Kind::Portrait, values);
}

/// Distance from the row's right edge to the star, in logical points.
pub const PICKER_STAR_INSET: f32 = 23.;

pub enum Picker {
    Panel,
    Row { selected: bool, hover: f32 },
    Confirm,
    Star { hovered: bool },
}

pub fn picker(painter: &Painter, rect: Rect, step: Picker, phase: f32, opacity: f32) {
    let mut values = Params::default();
    let (selected, hover, mode) = match step {
        Picker::Panel => (0., 0., 0.),
        Picker::Row { selected, hover } => (f32::from(selected), hover, 1.),
        Picker::Confirm => (0., 0., 2.),
        Picker::Star { hovered } => (1., f32::from(hovered), 3.),
    };
    values[2] = [rect.width(), rect.height(), opacity, hover];
    values[3] = tint(crate::theme::FOCUS, 1.);
    values[4] = [phase, selected, mode, PICKER_STAR_INSET];
    paint(painter, rect, Kind::Picker, values);
}
