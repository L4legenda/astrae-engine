use std::{
    cell::RefCell,
    fs::OpenOptions,
    io::{BufWriter, Write},
    path::Path,
    rc::Rc,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};

use anyhow::{Context, Result};
use astrae_render::Gpu;

const TIMESTAMP_COUNT: u32 = 4;
const QUERY_BYTES: u64 = TIMESTAMP_COUNT as u64 * 8;

#[derive(Clone)]
pub(super) struct ProfileLog(Rc<RefCell<Log>>);

struct Log {
    writer: BufWriter<std::fs::File>,
    start: Instant,
    last_presented: Option<Instant>,
    frame: u64,
}

impl ProfileLog {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .with_context(|| format!("Opening frame profile {}", path.display()))?;
        let mut writer = BufWriter::new(file);
        writeln!(
            writer,
            "frame,start_ms,interval_ms,cpu_ms,scene_sync_ms,ui_layout_ms,ui_encode_ms,acquire_ms,viewport_encode_ms,capture_ms,gpu_viewport_ms,gpu_ui_ms,width,height,presented,browser_open,capture"
        )?;
        writer.flush()?;
        Ok(Self(Rc::new(RefCell::new(Log {
            writer,
            start: Instant::now(),
            last_presented: None,
            frame: 0,
        }))))
    }

    fn write(&self, frame: Sample, gpu: [Option<f64>; 2]) -> Result<()> {
        let mut log = self.0.borrow_mut();
        let start = ms(frame.start.saturating_duration_since(log.start));
        let val = |time: Option<f64>| time.map_or_else(String::new, |time| format!("{time:.4}"));
        let [gpu_viewport, gpu_ui] = gpu;
        writeln!(
            log.writer,
            "{},{start:.4},{},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{},{},{},{},{},{},{}",
            frame.id,
            val(frame.interval),
            frame.cpu,
            frame.scene_sync,
            frame.ui_layout,
            frame.ui_encode,
            frame.acquire,
            frame.viewport_encode,
            frame.capture_cpu,
            val(gpu_viewport),
            val(gpu_ui),
            frame.size[0],
            frame.size[1],
            u8::from(frame.presented),
            u8::from(frame.browser_open),
            u8::from(frame.capture),
        )?;
        log.writer.flush()?;
        Ok(())
    }
}

fn ms(duration: std::time::Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

pub(super) struct Sample {
    id: u64,
    start: Instant,
    interval: Option<f64>,
    size: [u32; 2],
    cpu: f64,
    pub(super) scene_sync: f64,
    pub(super) ui_layout: f64,
    pub(super) ui_encode: f64,
    pub(super) acquire: f64,
    pub(super) viewport_encode: f64,
    pub(super) capture_cpu: f64,
    pub(super) browser_open: bool,
    pub(super) presented: bool,
    pub(super) capture: bool,
}

pub(super) fn measure<T>(
    sample: &mut Option<Sample>,
    field: impl FnOnce(&mut Sample) -> &mut f64,
    work: impl FnOnce() -> T,
) -> T {
    let start = sample.as_ref().map(|_| Instant::now());
    let result = work();
    if let (Some(start), Some(sample)) = (start, sample) {
        *field(sample) += ms(start.elapsed());
    }
    result
}

struct Slot {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    pending: Option<(Sample, Receiver<Result<(), wgpu::BufferAsyncError>>)>,
}

pub(super) struct Profiler {
    log: ProfileLog,
    slots: Vec<Slot>,
    encoder_timestamps: bool,
    marker: Option<(wgpu::TextureView, wgpu::RenderPipeline)>,
}

impl Profiler {
    pub(super) fn new(log: ProfileLog, gpu: &Gpu) -> Self {
        let slots = if gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            (0..4)
                .map(|_| {
                    let buffer = |usage| {
                        gpu.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("Editor frame profile"),
                            size: QUERY_BYTES,
                            usage,
                            mapped_at_creation: false,
                        })
                    };
                    Slot {
                        queries: gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                            label: Some("Editor viewport and UI timings"),
                            ty: wgpu::QueryType::Timestamp,
                            count: TIMESTAMP_COUNT,
                        }),
                        resolve: buffer(
                            wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                        ),
                        readback: buffer(
                            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        ),
                        pending: None,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        let encoder_timestamps = gpu.adapter.get_info().backend != wgpu::Backend::Metal
            && gpu
                .device
                .features()
                .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        // Metal's encoder timestamps can be deferred to the next GPU stage.
        let marker = (!slots.is_empty() && !encoder_timestamps).then(|| {
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let view = gpu
                .device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("Editor profiling marker"),
                    size: wgpu::Extent3d::default(),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default());
            let shader = gpu
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("Editor profiling marker"),
                    source: wgpu::ShaderSource::Wgsl(
                        "
                    @vertex fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
                        let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
                        return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
                    }
                    @fragment fn fs_main() -> @location(0) vec4f { return vec4f(1.0); }
                "
                        .into(),
                    ),
                });
            let pipeline = gpu
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("Editor profiling marker"),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(format.into())],
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                });
            (view, pipeline)
        });
        Self {
            log,
            slots,
            encoder_timestamps,
            marker,
        }
    }

    pub(super) fn begin(&self, size: [u32; 2], browser_open: bool) -> Sample {
        let mut log = self.log.0.borrow_mut();
        log.frame += 1;
        Sample {
            id: log.frame,
            start: Instant::now(),
            interval: None,
            size,
            cpu: 0.,
            scene_sync: 0.,
            ui_layout: 0.,
            ui_encode: 0.,
            acquire: 0.,
            viewport_encode: 0.,
            capture_cpu: 0.,
            presented: false,
            capture: false,
            browser_open,
        }
    }

    pub(super) fn available_slot(&self) -> Option<usize> {
        self.slots.iter().position(|slot| slot.pending.is_none())
    }

    pub(super) fn mark(&self, slot: usize, encoder: &mut wgpu::CommandEncoder, index: u32) {
        let queries = &self.slots[slot].queries;
        if self.encoder_timestamps {
            encoder.write_timestamp(queries, index);
        } else if let Some((view, pipeline)) = &self.marker {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Editor viewport timing marker"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: Some(wgpu::RenderPassTimestampWrites {
                    query_set: queries,
                    beginning_of_pass_write_index: Some(index),
                    end_of_pass_write_index: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.draw(0..3, 0..1);
        }
    }

    pub(super) fn ui_timestamps(&self, slot: usize) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.slots[slot].queries,
            beginning_of_pass_write_index: Some(2),
            end_of_pass_write_index: Some(3),
        }
    }

    pub(super) fn resolve(&self, index: usize, encoder: &mut wgpu::CommandEncoder) {
        let slot = &self.slots[index];
        encoder.resolve_query_set(&slot.queries, 0..TIMESTAMP_COUNT, &slot.resolve, 0);
        encoder.copy_buffer_to_buffer(&slot.resolve, 0, &slot.readback, 0, QUERY_BYTES);
    }

    pub(super) fn finish(&mut self, slot: Option<usize>, mut sample: Sample) -> Result<()> {
        sample.cpu = ms(sample.start.elapsed());
        if sample.presented {
            sample.interval = self
                .log
                .0
                .borrow_mut()
                .last_presented
                .replace(sample.start)
                .map(|last| ms(sample.start.saturating_duration_since(last)));
        }
        if let Some(slot) = slot {
            let slot = &mut self.slots[slot];
            let (send, receive) = mpsc::channel();
            slot.readback
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    let _ = send.send(result);
                });
            slot.pending = Some((sample, receive));
        } else {
            self.log.write(sample, [None; 2])?;
        }
        Ok(())
    }

    pub(super) fn pending(&self) -> bool {
        self.slots.iter().any(|slot| slot.pending.is_some())
    }

    pub(super) fn collect(&mut self, gpu: &Gpu) -> Result<()> {
        if !self.pending() {
            return Ok(());
        }
        gpu.device.poll(wgpu::PollType::Poll)?;
        let period = f64::from(gpu.queue.get_timestamp_period()) / 1_000_000.;
        for slot in &mut self.slots {
            let Some((_, receiver)) = &slot.pending else {
                continue;
            };
            let result = match receiver.try_recv() {
                Err(TryRecvError::Empty) => continue,
                result => result,
            };
            let (sample, _) = slot.pending.take().unwrap();
            let gpu = if matches!(result, Ok(Ok(()))) {
                let data = slot.readback.slice(..).get_mapped_range()?;
                let stamps: [u64; TIMESTAMP_COUNT as usize] = std::array::from_fn(|i| {
                    u64::from_le_bytes(data[i * 8..i * 8 + 8].try_into().unwrap())
                });
                drop(data);
                slot.readback.unmap();
                let interval = |a: usize, b: usize| {
                    (stamps[a] > 0 && stamps[b] >= stamps[a] && period > 0.)
                        .then(|| (stamps[b] - stamps[a]) as f64 * period)
                };
                [interval(0, 1), interval(2, 3)]
            } else {
                [None; 2]
            };
            self.log.write(sample, gpu)?;
        }
        Ok(())
    }
}

impl Drop for Profiler {
    fn drop(&mut self) {
        // Preserve the CPU timings of outstanding GPU queries when the window closes.
        for slot in &mut self.slots {
            if let Some((sample, _)) = slot.pending.take() {
                let _ = self.log.write(sample, [None; 2]);
            }
        }
    }
}
