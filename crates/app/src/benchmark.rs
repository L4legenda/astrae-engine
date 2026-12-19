use std::time::Instant;

use anyhow::{Result, ensure};
use astrae_assets::{Assets, Camera, Scene};
use astrae_render::{
    Capture, FrameStats, Gpu, RenderOptions, Renderer, Timestamps, platform_instance,
};

use crate::runtime::{CameraUpdate, Runtime};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const ASPECT: f32 = WIDTH as f32 / HEIGHT as f32;
const WARMUP: usize = 30;
const SAMPLES: usize = 120;
const MAX_IN_FLIGHT: usize = 4;
const PHASES: [f32; 3] = [0.0, 1.0 / 3.0, 2.0 / 3.0];
const VARIANTS: [(&str, Mode); 5] = [
    (
        "baseline",
        Mode::Dynamic(RenderOptions {
            culling: false,
            instancing: false,
        }),
    ),
    (
        "culling",
        Mode::Dynamic(RenderOptions {
            culling: true,
            instancing: false,
        }),
    ),
    (
        "instancing",
        Mode::Dynamic(RenderOptions {
            culling: false,
            instancing: true,
        }),
    ),
    (
        "both",
        Mode::Dynamic(RenderOptions {
            culling: true,
            instancing: true,
        }),
    ),
    ("static", Mode::Static),
];

#[derive(Clone, Copy)]
enum Mode {
    Dynamic(RenderOptions),
    Static,
}

impl Mode {
    fn prepare(
        self,
        renderer: &mut Renderer,
        gpu: &Gpu,
        frame: &astrae_render::Frame,
    ) -> Result<FrameStats> {
        match self {
            Self::Dynamic(options) => renderer.prepare(gpu, frame, options),
            Self::Static => renderer.prepare_static(gpu, frame),
        }
    }

    fn verify_counts(
        self,
        name: &str,
        stats: FrameStats,
        count: usize,
        visible: usize,
    ) -> Result<()> {
        let instances = match self {
            Self::Dynamic(options) if options.culling => visible..=visible,
            Self::Dynamic(_) => count..=count,
            Self::Static => visible..=count,
        };
        ensure!(
            instances.contains(&stats.submitted),
            "{name} submitted an unexpected number of instances"
        );
        let instancing = match self {
            Self::Dynamic(options) => options.instancing,
            Self::Static => true,
        };
        if instancing {
            ensure!(
                stats.draws < stats.submitted,
                "{name} did not reduce draw calls"
            );
        } else {
            ensure!(
                stats.draws == stats.submitted,
                "{name} has unexpected draw counts"
            );
        }
        Ok(())
    }
}

pub fn run(scene: Scene, assets: &Assets) -> Result<()> {
    ensure!(
        !scene.objects.is_empty(),
        "the benchmark scene must contain objects"
    );
    let instance = platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, true))?;
    let adapter = gpu.adapter.get_info();
    println!(
        "Astrae Engine v{} | {} | {:?}",
        env!("CARGO_PKG_VERSION"),
        adapter.name,
        adapter.backend
    );
    if !adapter.driver_info.is_empty() {
        println!("Driver: {}", adapter.driver_info);
    }
    println!(
        "{WIDTH}x{HEIGHT} offscreen | {WARMUP} warmup + {SAMPLES} measured frames per variant | up to {MAX_IN_FLIGHT} submissions in flight"
    );
    println!(
        "Times in ms (p50 / p95). CPU prep includes extraction and queued uploads. CPU record includes command encoder finish."
    );
    let capture = Capture::new(&gpu, WIDTH, HEIGHT);
    let mut renderer = Renderer::new(&gpu, Capture::FORMAT, WIDTH, HEIGHT);
    for count in [1_000, 10_000] {
        let scene = mixed_scene(&scene, count);
        let start = scene.camera;
        let mut runtime = Runtime::new(scene, assets);
        runtime.extract(ASPECT);
        renderer.upload_static(&gpu, assets, &runtime.frame)?;
        verify_images(&gpu, &capture, &mut renderer, &mut runtime, start, count)?;
        println!(
            "\n{count} objects | all variants pixel-identical at {} camera positions",
            PHASES.len()
        );
        println!(
            "{:<12} {:>17} {:>17} {:>17} {:>17} {:>17} {:>10} {:>10} {:>10}",
            "variant",
            "ECS update",
            "CPU prep",
            "CPU record",
            "CPU submit",
            "GPU pass",
            "visible*",
            "submitted*",
            "draw calls*"
        );
        let mut visible_counts = Vec::with_capacity(SAMPLES);
        for index in 0..SAMPLES {
            camera_frame(&mut runtime, start, index as f32 / SAMPLES as f32);
            runtime.extract(ASPECT);
            visible_counts.push(runtime.frame.visible_count());
        }
        for (name, mode) in VARIANTS {
            let mut samples = Samples::default();
            let timestamps = Timestamps::new(&gpu, SAMPLES);
            let mut pending = std::collections::VecDeque::with_capacity(MAX_IN_FLIGHT);
            for index in 0..(WARMUP + SAMPLES) {
                if index == WARMUP {
                    gpu.wait(None)?;
                    pending.clear();
                }
                if pending.len() == MAX_IN_FLIGHT {
                    gpu.wait(pending.pop_front())?;
                }
                let sample = index.checked_sub(WARMUP);
                let phase = sample.unwrap_or(index) as f32 / SAMPLES as f32;
                let now = Instant::now();
                camera_frame(&mut runtime, start, phase);
                let update = now.elapsed();
                let now = Instant::now();
                match mode {
                    Mode::Dynamic(_) => runtime.extract(ASPECT),
                    Mode::Static => runtime.extract_view(ASPECT),
                }
                let stats = mode.prepare(&mut renderer, &gpu, &runtime.frame)?;
                let prepare = now.elapsed();
                let now = Instant::now();
                let mut encoder = gpu.encoder();
                let timer = sample.and(timestamps.as_ref());
                renderer.encode(&mut encoder, &capture.view, timer.map(Timestamps::writes));
                if let Some((sample, timer)) = sample.zip(timer) {
                    timer.resolve(&mut encoder, sample);
                }
                let commands = encoder.finish();
                let before_submit = Instant::now();
                let record = before_submit - now;
                pending.push_back(gpu.queue.submit([commands]));
                let submit = before_submit.elapsed();
                if let Some(index) = sample {
                    let visible = visible_counts[index];
                    mode.verify_counts(name, stats, count, visible)?;
                    samples.update.push(update.as_secs_f64() * 1_000.0);
                    samples.prepare.push(prepare.as_secs_f64() * 1_000.0);
                    samples.record.push(record.as_secs_f64() * 1_000.0);
                    samples.submit.push(submit.as_secs_f64() * 1_000.0);
                    samples.visible += visible;
                    samples.submitted += stats.submitted;
                    samples.draws += stats.draws;
                }
            }
            let gpu_ms = if let Some(timestamps) = timestamps {
                percentiles(timestamps.milliseconds(&gpu)?)
            } else {
                gpu.wait(None)?;
                "unavailable".to_owned()
            };
            println!(
                "{name:<12} {:>17} {:>17} {:>17} {:>17} {:>17} {:>10.1} {:>10.1} {:>10.1}",
                percentiles(samples.update),
                percentiles(samples.prepare),
                percentiles(samples.record),
                percentiles(samples.submit),
                gpu_ms,
                samples.visible as f64 / SAMPLES as f64,
                samples.submitted as f64 / SAMPLES as f64,
                samples.draws as f64 / SAMPLES as f64
            );
        }
    }
    println!("\n* Mean object and draw counts. Visibility is estimated with bounding spheres.");
    Ok(())
}

fn mixed_scene(template: &Scene, count: usize) -> Scene {
    let columns = (count as f32).sqrt().ceil() as usize;
    let objects = (0..count)
        .map(|index| {
            let mut object =
                template.objects[(index * 19 + index / columns) % template.objects.len()];
            let x = index % columns;
            let z = index / columns;
            object.transform.translation = [
                (x as f32 - (columns - 1) as f32 / 2.0) * 2.8,
                0.17 * (index as f32 * 0.73).sin(),
                3.0 - z as f32 * 2.8,
            ];
            object
        })
        .collect();
    Scene {
        camera: template.camera,
        light: template.light,
        lighting: template.lighting.clone(),
        objects,
        legacy_lighting: None,
    }
}

fn camera_frame(runtime: &mut Runtime, start: Camera, phase: f32) {
    runtime.update(CameraUpdate::Benchmark { phase, start });
}

fn verify_images(
    gpu: &Gpu,
    capture: &Capture,
    renderer: &mut Renderer,
    runtime: &mut Runtime,
    start: Camera,
    count: usize,
) -> Result<()> {
    for phase in PHASES {
        camera_frame(runtime, start, phase);
        runtime.extract(ASPECT);
        let mut reference: Option<Vec<u8>> = None;
        let visible = runtime.frame.visible_count();
        ensure!(
            visible > 0 && visible < count,
            "benchmark view must contain both visible and culled objects"
        );
        for (name, mode) in VARIANTS {
            let stats = mode.prepare(renderer, gpu, &runtime.frame)?;
            mode.verify_counts(name, stats, count, visible)?;
            let mut encoder = gpu.encoder();
            renderer.encode(&mut encoder, &capture.view, None);
            capture.copy(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            let pixels = capture.rgba(gpu)?;
            if let Some(reference) = &reference {
                ensure!(
                    pixels == *reference,
                    "{name} changed the {count}-object image at camera phase {phase}"
                );
            } else {
                ensure!(
                    pixels.chunks_exact(4).any(|pixel| pixel != &pixels[..4]),
                    "benchmark frame is a solid color"
                );
                reference = Some(pixels);
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Samples {
    update: Vec<f64>,
    prepare: Vec<f64>,
    record: Vec<f64>,
    submit: Vec<f64>,
    visible: usize,
    submitted: usize,
    draws: usize,
}

fn percentiles(mut values: Vec<f64>) -> String {
    values.sort_unstable_by(f64::total_cmp);
    let rank = |percent: usize| (percent * values.len()).div_ceil(100) - 1;
    format!("{:.3} / {:.3}", values[rank(50)], values[rank(95)])
}
