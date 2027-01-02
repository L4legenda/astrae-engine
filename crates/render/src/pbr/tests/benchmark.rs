//! CPU cost of preparing and recording a frame, excluding queue submission and GPU waits.
use super::*;
use astrae_assets::materials::{Material3d, MaterialSlots, MaterialStack, PreparedMaterials};
use std::{path::Path, time::Instant};

#[test]
#[ignore = "release benchmark, requires a headless GPU adapter"]
fn benchmark_pbr_frames() -> Result<()> {
    const WARMUP: usize = 12;
    const SAMPLES: usize = 80;
    const SIDE: usize = 64;
    let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
    let mut assets = Assets::default();
    let mesh = textured_quad(&mut assets);
    let solid = assets.add_pbr_material(Default::default());
    let mut prepared = PreparedMaterials::default();
    let slots = MaterialSlots {
        all: Some(MaterialStack {
            file: None,
            base: Material3d {
                refraction_enabled: true,
                albedo: [0.4, 0.8, 1.0],
                ..Default::default()
            },
            passes: vec![],
        }),
        ..Default::default()
    };
    assets.prepare_surfaces(Path::new("."), &slots, None, &mut prepared)?;
    let glass = prepared.surface(0)[0];
    let capture = crate::Capture::new(&gpu, 320, 180);
    for (label, mixed, temporal) in [
        ("opaque", false, false),
        ("refraction", true, false),
        ("motion", false, true),
    ] {
        let mut renderer = PbrRenderer::new(&gpu, crate::Capture::FORMAT, 320, 180);
        let mut objects: Vec<_> = (0..SIDE * SIDE)
            .map(|i| {
                let axis = |v| (v as f32 + 0.5) * (2. / SIDE as f32) - 1.;
                let z = 0.1 + 0.8 * ((i * 571) % 4096) as f32 / 4096.;
                let transform =
                    Mat4::from_translation(Vec3::new(axis(i % SIDE), axis(i / SIDE), z))
                        * Mat4::from_scale(Vec3::splat(1.6 / SIDE as f32));
                let material = if mixed && i % 3 == 0 { glass } else { solid };
                let object = PbrObject::new(mesh, material, transform);
                if temporal {
                    object.track_motion(MotionId::new())
                } else {
                    object
                }
            })
            .collect();
        let mut times = Vec::with_capacity(SAMPLES);
        for step in 0..WARMUP + SAMPLES {
            if temporal {
                for object in objects.iter_mut().step_by(8) {
                    object.transform.w_axis.x += if step % 2 == 0 { 0.008 } else { -0.008 };
                }
            }
            let frame = PbrFrame {
                view_projection: Mat4::IDENTITY,
                camera_position: Vec3::Z * 10.,
                ambient: [0.6; 3],
                clear: wgpu::Color::BLACK,
                lights: &[],
                objects: &objects,
                viewport: [320., 180.],
                clip_plane: [0., 0., 0., 1.],
                time: step as f32 / 60.,
                post: PostProcess {
                    anti_aliasing: if temporal {
                        AntiAliasing::Taa
                    } else {
                        AntiAliasing::Off
                    },
                    ..Default::default()
                },
                environment: [0.; 2],
            };
            let mut encoder = gpu.encoder();
            let start = Instant::now();
            renderer.render_into(&gpu, &assets, &mut encoder, &capture.view, &frame)?;
            let commands = encoder.finish();
            let elapsed = start.elapsed();
            if step >= WARMUP {
                times.push(elapsed);
            }
            gpu.wait(Some(gpu.queue.submit([commands])))?;
        }
        times.sort_unstable();
        println!(
            "{label} objects={} cpu_us p50={} p95={}",
            objects.len(),
            times[SAMPLES / 2].as_micros(),
            times[SAMPLES * 95 / 100 - 1].as_micros()
        );
        let mut encoder = gpu.encoder();
        capture.copy(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        let pixels = capture.rgba(&gpu)?;
        assert!(pixels.chunks_exact(4).any(|p| p[0] > 0));
        if let Some(dir) = std::env::var_os("ASTRAE_PBR_BENCH_DIR") {
            std::fs::write(Path::new(&dir).join(format!("{label}.rgba")), pixels)?;
        }
    }
    Ok(())
}
