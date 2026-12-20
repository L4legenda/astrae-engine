//! A tab owns one GPU canvas shared by the main view and the navigator.
//! The UI queues damage rectangles, the render callback consumes each once.
pub mod controls;
pub mod model;
use egui::{Painter, Rect};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};
use std::sync::{Arc, Mutex, OnceLock};
use wgpu::util::DeviceExt;

struct Pipeline {
    model: OnceLock<wgpu::RenderPipeline>,
    render: wgpu::RenderPipeline,
    srgb: bool,
}

pub fn install(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) {
    renderer.callback_resources.insert(Pipeline {
        render: super::fullscreen(
            device,
            format,
            concat!(
                include_str!("../shaders/fullscreen.wgsl"),
                include_str!("../shaders/photo.wgsl")
            ),
            wgpu::BlendState::ALPHA_BLENDING,
        ),
        model: OnceLock::new(),
        srgb: format.is_srgb(),
    });
}

struct Update {
    region: [u32; 4],
    pixels: Vec<u8>,
    slot: usize,
}
struct Buffers {
    size: [u32; 2],
    shapes: Vec<[u32; 2]>,
    gpu: Option<Vec<wgpu::Texture>>,
    mapping: Option<Mapping>,
    model: Option<model::Target>,
    updates: Vec<Update>,
    selected: bool,
}

#[derive(Clone)]
pub struct Canvas(Arc<Mutex<Buffers>>);
#[derive(Clone, Copy)]
pub struct Mapping {
    pub inverse: [[f32; 4]; 3],
    pub frame: [f32; 4],
    pub nearest: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Style {
    pub backdrop: u32,
    pub overview: bool,
    pub zoom: f32,
    pub cursor: [f32; 4],
    pub color: [f32; 4],
    pub gradient: Option<Gradient>,
}
#[derive(Clone, Copy)]
pub struct Gradient {
    pub endpoints: [f32; 4],
    pub colors: [[f32; 4]; 2],
    pub radial: bool,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        Self(Arc::new(Mutex::new(Buffers {
            size: [w, h],
            shapes: vec![[w, h], [w, h]],
            mapping: None,
            model: None,
            gpu: None,
            updates: Vec::new(),
            selected: false,
        })))
    }
    /// Precomposed stationary and moving planes are uploaded once per
    /// transform. Drags only update the inverse projection.
    pub fn layers(planes: astrae_paint::planes::Planes) -> Self {
        let [w, h] = planes.size;
        let canvas = Self::new(w, h);
        canvas.selection(planes.selection);
        {
            let mut data = canvas.0.lock().unwrap();
            for (slot, layer) in [(0, planes.under), (2, planes.moving), (3, planes.above)] {
                let (w, h) = (layer.width, layer.height);
                if slot == 0 {
                    data.shapes[0] = [w, h];
                } else {
                    data.shapes.push([w, h]);
                }
                data.updates.push(Update {
                    region: [0, 0, w, h],
                    pixels: layer.pixels,
                    slot,
                });
            }
        }
        canvas
    }
    pub fn model(planes: astrae_paint::planes::Planes, opacity: f32) -> Self {
        let [w, h] = planes.size;
        let canvas = Self::layers(planes);
        {
            let mut data = canvas.0.lock().unwrap();
            data.updates.retain(|u| u.slot != 2);
            // Limit transient colour/depth memory on very large documents.
            let scale = (2048. / w.max(h) as f32).min(1.);
            data.shapes[2] = [w, h].map(|v| (v as f32 * scale).round().max(1.) as u32);
            data.model = Some(model::Target::new(opacity));
        }
        canvas
    }
    pub fn project(&self, frame: model::Frame) {
        if let Some(model) = self.0.lock().unwrap().model.as_mut() {
            model.next = Some(frame);
        }
    }
    pub fn place(&self, mapping: Mapping) {
        self.0.lock().unwrap().mapping = Some(mapping);
    }
    pub fn update(&self, rect: [u32; 4], pixels: Vec<u8>) {
        let mut buffers = self.0.lock().unwrap();
        if rect == [0, 0, buffers.size[0], buffers.size[1]] {
            buffers.updates.retain(|u| u.slot != 0);
        }
        buffers.updates.push(Update {
            region: rect,
            pixels,
            slot: 0,
        });
    }
    pub fn selection(&self, mask: Option<Vec<u8>>) {
        let mut buffers = self.0.lock().unwrap();
        buffers.selected = mask.is_some();
        buffers.updates.retain(|u| u.slot != 1);
        let region = [0, 0, buffers.size[0], buffers.size[1]];
        if let Some(pixels) = mask {
            buffers.updates.push(Update {
                region,
                pixels,
                slot: 1,
            });
        }
    }
    pub fn draw(&self, painter: &Painter, rect: Rect, picture: Rect, style: Style) {
        let clip = rect
            .intersect(painter.clip_rect())
            .intersect(painter.ctx().viewport_rect());
        if !clip.is_positive() || !picture.is_positive() {
            return;
        }
        let offset = picture.min - clip.min;
        let mut values = [[0.; 4]; 14];
        let data = self.0.lock().unwrap();
        let selected = data.selected && !style.overview;
        if let Some(model) = &data.model {
            values[13] = [2., model.opacity, data.size[0] as f32, data.size[1] as f32];
        } else if let Some(map) = data.mapping {
            values[9..12].copy_from_slice(&map.inverse);
            values[12] = map.frame;
            values[13] = [
                1.,
                f32::from(map.nearest),
                data.size[0] as f32,
                data.size[1] as f32,
            ];
        }
        values[0] = [clip.width(), clip.height(), style.backdrop as f32, 0.];
        values[1] = [offset.x, offset.y, picture.width(), picture.height()];
        values[2] = [
            style.zoom,
            f32::from(selected),
            painter.ctx().input(|i| i.time as f32) * 18.,
            f32::from(style.overview),
        ];
        values[3] = style.cursor;
        values[4] = style.color;
        if let Some(g) = style.gradient {
            values[5] = g.endpoints;
            values[6] = g.colors[0];
            values[7] = g.colors[1];
            values[8][0] = if g.radial { 2. } else { 1. };
        }
        painter.add(Callback::new_paint_callback(
            clip,
            Draw {
                canvas: self.clone(),
                values,
                group: OnceLock::new(),
            },
        ));
    }
}

struct Draw {
    canvas: Canvas,
    values: [[f32; 4]; 14],
    group: OnceLock<wgpu::BindGroup>,
}

impl CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(pipeline) = resources.get::<Pipeline>() else {
            return vec![];
        };
        let mut buf = self.canvas.0.lock().unwrap();
        let Buffers {
            gpu,
            shapes,
            updates,
            model,
            size,
            ..
        } = &mut *buf;
        if shapes
            .iter()
            .flatten()
            .any(|&v| v > device.limits().max_texture_dimension_2d)
        {
            return vec![];
        }
        let textures = gpu.get_or_insert_with(|| {
            shapes
                .iter()
                .enumerate()
                .map(|(i, &[width, height])| {
                    let format = if i == 1 {
                        wgpu::TextureFormat::R8Unorm
                    } else {
                        wgpu::TextureFormat::Rgba8Unorm
                    };
                    let mut usage =
                        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
                    if i == 2 && model.is_some() {
                        usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
                    }
                    device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("Image canvas"),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                })
                .collect()
        });
        for update in updates.drain(..) {
            let [x, y, w, h] = update.region;
            let [width, height] = shapes[update.slot];
            let stride = w * if update.slot == 1 { 1 } else { 4 };
            if w == 0
                || h == 0
                || x + w > width
                || y + h > height
                || update.pixels.len() != stride as usize * h as usize
            {
                continue;
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &textures[update.slot],
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &update.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        if let Some(target) = model {
            target.render(
                device,
                queue,
                encoder,
                pipeline.model.get_or_init(|| model::pipeline(device)),
                &textures[2],
                *size,
            );
        }
        let mut params = self.values;
        params[0][3] = f32::from(pipeline.srgb);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Image view"),
            contents: bytemuck::cast_slice(&params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let views: Vec<_> = textures
            .iter()
            .map(|tex| tex.create_view(&Default::default()))
            .collect();
        let _ = self
            .group
            .set(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Image canvas"),
                layout: &pipeline.render.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&views[0]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&views[1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(
                            views.get(2).unwrap_or(&views[0]),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(
                            views.get(3).unwrap_or(&views[0]),
                        ),
                    },
                ],
            }));
        vec![]
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        if let (Some(p), Some(group)) = (resources.get::<Pipeline>(), self.group.get()) {
            pass.set_pipeline(&p.render);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
