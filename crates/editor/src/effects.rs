use egui::{Painter, Rect};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};
use glam::{Mat4, Vec3};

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
        let data = Uniform::new(device, &pipeline, 80);
        Self { pipeline, data }
    }

    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clip_from_world: Mat4,
        eye: Vec3,
        grid: bool,
    ) {
        let mut params = [0.; 20];
        params[..16].copy_from_slice(&clip_from_world.inverse().to_cols_array());
        params[16..].copy_from_slice(&eye.extend(f32::from(grid)).to_array());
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

struct StarPipeline {
    pipeline: wgpu::RenderPipeline,
    panels: [Uniform; 5],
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
            include_str!("shaders/fullscreen.wgsl"),
            include_str!("shaders/stars.wgsl")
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
        let [opacity, speed, seed] = match self.panel {
            StarPanel::Space => [0.70, 1., 5.],
            _ => [0.26, 0.7, 37.],
        };
        field.panels[self.panel as usize].write(
            queue,
            &[
                self.time,
                self.rect.width() * scale,
                self.rect.height() * scale,
                0.,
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
            include_str!("shaders/fullscreen.wgsl"),
            include_str!("shaders/orbital.wgsl")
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

pub fn paint_orbital(painter: &Painter, rect: Rect, time: f32) {
    painter.add(Callback::new_paint_callback(rect, Orbital { rect, time }));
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
            include_str!("shaders/fullscreen.wgsl"),
            include_str!("shaders/handles.wgsl")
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

struct ButtonPipeline {
    pipeline: wgpu::RenderPipeline,
    uniforms: std::collections::HashMap<egui::Id, (u64, Uniform)>,
    frame: u64,
}

pub fn install_buttons(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    let pipeline = fullscreen(
        device,
        format,
        concat!(
            include_str!("shaders/fullscreen.wgsl"),
            include_str!("shaders/button.wgsl")
        ),
        wgpu::BlendState::ALPHA_BLENDING,
    );
    renderer.callback_resources.insert(ButtonPipeline {
        pipeline,
        uniforms: Default::default(),
        frame: 0,
    });
}

struct ButtonFx {
    id: egui::Id,
    frame: u64,
    values: [f32; 16],
}

#[derive(Clone, Default)]
struct ButtonMotion {
    hover: f32,
    press: f32,
    was_pressed: bool,
    keyboard_pulse: bool,
    last_frame: Option<f64>,
    ripple: Option<(f64, egui::Vec2)>,
    activation: Option<(f64, egui::Vec2)>,
    pointer: Option<egui::Vec2>,
}

pub fn button_fx(ui: &egui::Ui, response: egui::Response) -> egui::Response {
    paint_button_fx(ui, &response, 0.85, 4.);
    response
}

pub fn paint_button_fx(ui: &egui::Ui, response: &egui::Response, strength: f32, radius: f32) {
    paint_button_effect(ui, response, strength, radius, 0., true);
}

pub fn paint_regular_button_fx(ui: &egui::Ui, response: &egui::Response, radius: f32) {
    paint_button_effect(ui, response, 1., radius, 1., false);
}

pub fn paint_outline_button_fx(ui: &egui::Ui, response: &egui::Response, radius: f32) {
    paint_button_effect(ui, response, 0.75, radius, 1., false);
}

fn paint_button_effect(
    ui: &egui::Ui,
    response: &egui::Response,
    strength: f32,
    radius: f32,
    border: f32,
    click_afterglow: bool,
) {
    let rect = response.rect;
    if !response.enabled() || !rect.is_positive() || !ui.is_rect_visible(rect) {
        return;
    }
    let ctx = ui.ctx();
    let id = response.id.with("button_motion");
    let (time, frame_delta, focused) =
        ctx.input(|input| (input.time, input.stable_dt, input.focused));
    let hovered = response.hovered();
    let pressed = response.is_pointer_button_down_on();
    let activated = response.clicked();
    let uv = |point: egui::Pos2| {
        ((point - rect.min) / rect.size()).clamp(egui::Vec2::ZERO, egui::Vec2::splat(1.))
    };
    let cursor = response.hover_pos().map(uv);
    let activation_at = response.interact_pointer_pos().map(uv);
    let center = egui::Vec2::splat(0.5);
    let values = ctx.data_mut(|memory| {
        if !focused {
            memory.remove::<ButtonMotion>(id);
            return None;
        }
        let mut motion = memory.get_temp::<ButtonMotion>(id).unwrap_or_default();
        let delta = motion
            .last_frame
            .map_or(frame_delta, |last| (time - last) as f32)
            .clamp(0., 0.05);
        let smooth = |value: f32, target: f32, rate: f32| {
            let next = target + (value - target) * (-delta * rate).exp();
            if (next - target).abs() < 0.001 {
                target
            } else {
                next
            }
        };
        if cursor.is_some() {
            motion.pointer = cursor;
        }
        let pointer = motion.pointer.unwrap_or(center);
        if !motion.was_pressed && (pressed || activated) {
            motion.ripple = Some((time, if hovered { pointer } else { center }));
            motion.keyboard_pulse = !pressed;
        }
        if activated && click_afterglow {
            let origin = if motion.was_pressed {
                motion.ripple.map_or(pointer, |(_, origin)| origin)
            } else {
                activation_at.unwrap_or(center)
            };
            motion.activation = Some((time, origin));
        }
        let (age, origin) = motion.ripple.map_or((1.2, center), |(start, origin)| {
            (((time - start) as f32).clamp(0., 1.2), origin)
        });
        let (click_age, click_origin) =
            motion.activation.map_or((0.55, center), |(start, origin)| {
                (((time - start) as f32).clamp(0., 0.55), origin)
            });
        let pressure = if pressed {
            1.
        } else if motion.keyboard_pulse && age < 0.18 {
            0.8 * (1. - age / 0.18)
        } else {
            0.
        };
        motion.hover = smooth(motion.hover, f32::from(hovered), 14.);
        motion.press = smooth(motion.press, pressure, 26.);
        motion.was_pressed = pressed;
        motion.last_frame = Some(time);
        if motion.hover == 0.
            && motion.press == 0.
            && age >= 1.2
            && click_age >= 0.55
            && !hovered
            && !pressed
        {
            memory.remove::<ButtonMotion>(id);
            return None;
        }
        let result = (
            motion.hover,
            motion.press,
            age,
            pointer,
            origin,
            click_age,
            click_origin,
        );
        memory.insert_temp(id, motion);
        Some(result)
    });
    if let Some((hover, press, age, pointer, origin, click_age, click_origin)) = values {
        let scale = ctx.pixels_per_point();
        let values = [
            hover,
            press,
            age,
            strength,
            pointer.x,
            pointer.y,
            origin.x,
            origin.y,
            rect.width() * scale,
            rect.height() * scale,
            time as f32,
            radius * scale,
            click_age,
            click_origin.x,
            click_origin.y,
            border * scale,
        ];
        ui.painter().add(Callback::new_paint_callback(
            rect,
            ButtonFx {
                id: response.id,
                frame: ctx.cumulative_frame_nr(),
                values,
            },
        ));
        ctx.request_repaint();
    }
}

impl CallbackTrait for ButtonFx {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let effect = resources
            .get_mut::<ButtonPipeline>()
            .expect("installed button effects");
        if effect.frame != self.frame {
            effect.frame = self.frame;
            effect
                .uniforms
                .retain(|_, (last, _)| self.frame.saturating_sub(*last) <= 90);
        }
        let (last, data) = effect
            .uniforms
            .entry(self.id)
            .or_insert_with(|| (self.frame, Uniform::new(device, &effect.pipeline, 64)));
        *last = self.frame;
        data.write(queue, &self.values);
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let effect = resources
            .get::<ButtonPipeline>()
            .expect("installed button effects");
        pass.set_pipeline(&effect.pipeline);
        pass.set_bind_group(0, &effect.uniforms[&self.id].1.group, &[]);
        pass.draw(0..3, 0..1);
    }
}
