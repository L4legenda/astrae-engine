//! Render the 3D layer separately on high-density displays. Menus, text and
//! pointer events always use the full window resolution. Captures bypass this.
use std::time::Instant;

use astrae_platform::WindowSurface;
use wgpu::util::{TextureBlitter, TextureBlitterBuilder};

fn scene_size([width, height]: [u32; 2], dpi: f64, requested: Option<f64>) -> [u32; 2] {
    let physical_pixels = f64::from(width) * f64::from(height);
    // Avoid spending four times the fill rate on a 2x Retina panel. Keep at
    // least 720p worth of detail when the window is smaller than 1280x720 pt.
    let logical = (1.0 / dpi.max(1.0)).max((1280.0 * 720.0 / physical_pixels.max(1.0)).sqrt());
    let scale = requested
        .filter(|n| n.is_finite())
        .unwrap_or(logical)
        .clamp(0.5, 1.0);
    [width, height].map(|n| ((f64::from(n) * scale).round() as u32).max(1))
}

pub(super) struct SceneOutput {
    pub size: [u32; 2],
    pub view: Option<wgpu::TextureView>,
    blitter: Option<TextureBlitter>,
}

impl SceneOutput {
    pub fn new(surface: &WindowSurface, dpi: f64, preview: bool) -> Self {
        let mut output = Self {
            size: [0; 2],
            view: None,
            blitter: None,
        };
        output.resize(surface, dpi, preview);
        output
    }

    pub fn resize(&mut self, surface: &WindowSurface, dpi: f64, preview: bool) {
        let config = &surface.config;
        let native = [config.width, config.height];
        let requested = std::env::var("ASTRAE_RENDER_SCALE")
            .ok()
            .and_then(|v| v.parse().ok());
        let size = if preview {
            native
        } else {
            scene_size(native, dpi, requested)
        };
        if size == self.size && (size != native) == self.view.is_some() {
            return;
        }
        self.size = size;
        if size == native {
            self.view = None;
            return;
        }
        let device = &surface.gpu.device;
        self.blitter.get_or_insert_with(|| {
            TextureBlitterBuilder::new(device, config.format)
                .sample_type(wgpu::FilterMode::Linear)
                .build()
        });
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Game 3D layer"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            dimension: wgpu::TextureDimension::D2,
            mip_level_count: 1,
            sample_count: 1,
            format: config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        self.view = Some(texture.create_view(&Default::default()));
    }

    pub fn composite(
        &self,
        surface: &WindowSurface,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        if let (Some(view), Some(blitter)) = (&self.view, &self.blitter) {
            blitter.copy(&surface.gpu.device, encoder, view, target);
        }
    }
}

/// The office and both room transitions share the original progress animation.
/// Keep advancing the loader while pausing the first dialogue until the overlay
/// has been removed. A completed background prefetch still gets a transition.
#[derive(Default)]
pub(super) struct Loading {
    elapsed: f32,
    displayed: f32,
    target: f32,
    complete: f32,
    pub warmed: bool,
}

impl Loading {
    pub fn percent(&self) -> u8 {
        self.displayed as u8
    }

    pub fn advance(&mut self, dt: f32, loading: Option<f32>) -> bool {
        if self.displayed >= 100.0 {
            self.complete += dt;
            return self.complete >= 0.25;
        }
        self.elapsed += dt;
        let target = loading.map_or(100.0, |v| (v * 100.0).min(99.0));
        self.target = self.target.max(target);
        let advance = ((self.elapsed - 0.75).clamp(0.0, dt) * 45.0).min(2.0);
        self.displayed = (self.displayed + advance).min(self.target);
        false
    }
}

/// Presentation intervals include the window scheduler and vsync. Skip loading
/// and the first 12 frames, including initial scene uploads and pipeline warmup.
pub(super) struct WindowBenchmark {
    start: Instant,
    last: Instant,
    missed_since: Option<Instant>,
    warmup: usize,
    count: usize,
    times: Vec<f64>,
}

impl WindowBenchmark {
    pub fn new(count: usize) -> Self {
        let start = Instant::now();
        Self {
            start,
            last: start,
            missed_since: None,
            warmup: 12,
            count,
            times: Vec::with_capacity(count),
        }
    }

    pub fn missed(&mut self, occluded: bool) -> anyhow::Result<()> {
        let since = self.missed_since.get_or_insert_with(Instant::now);
        anyhow::ensure!(
            since.elapsed().as_secs() < 5,
            "Window benchmark needs a visible drawable surface (occluded={occluded}). Use --benchmark for offscreen rendering."
        );
        Ok(())
    }

    pub fn acquired(&mut self) {
        self.missed_since = None;
    }

    pub fn presented(&mut self, native: [u32; 2], scene: [u32; 2]) -> bool {
        let now = Instant::now();
        let duration = now.duration_since(self.last).as_secs_f64() * 1000.0;
        self.last = now;
        if self.warmup > 0 {
            if self.warmup == 12 {
                println!(
                    "first game frame {:.3}s",
                    self.start.elapsed().as_secs_f64()
                );
            }
            self.warmup -= 1;
            return false;
        }
        self.times.push(duration);
        if self.times.len() < self.count {
            return false;
        }
        self.times.sort_unstable_by(f64::total_cmp);
        let percentile = |q: f64| self.times[((self.count - 1) as f64 * q).round() as usize];
        let fps = self.count as f64 * 1000.0 / self.times.iter().sum::<f64>();
        println!(
            "window {}x{} scene={}x{} vsync=on frames={} p50_ms={:.3} p95_ms={:.3} fps={fps:.1}",
            native[0],
            native[1],
            scene[0],
            scene[1],
            self.count,
            percentile(0.5),
            percentile(0.95)
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_waits_for_real_assets_then_keeps_the_100_percent_label_visible() {
        let mut loading = Loading::default();
        for _ in 0..44 {
            assert!(!loading.advance(1.0 / 60.0, Some(0.9)));
        }
        assert_eq!(loading.percent(), 0);
        for _ in 0..200 {
            assert!(!loading.advance(0.03, Some(0.9)));
        }
        assert_eq!(loading.percent(), 90);
        loading.advance(0.1, Some(0.3));
        assert_eq!(loading.percent(), 90);
        for _ in 0..5 {
            assert!(!loading.advance(0.1, None));
        }
        assert_eq!(loading.percent(), 100);
        assert!(!loading.advance(0.24, None));
        assert!(loading.advance(0.02, None));
    }

    #[test]
    fn high_density_displays_can_keep_ui_and_world_at_different_resolutions() {
        assert_eq!(scene_size([2560, 1440], 2.0, None), [1280, 720]);
        assert_eq!(scene_size([2560, 1440], 2.0, Some(1.0)), [2560, 1440]);
        assert_eq!(scene_size([1920, 1080], 1.0, None), [1920, 1080]);
        assert_eq!(scene_size([1920, 1080], 1.0, Some(0.75)), [1440, 810]);
        assert_eq!(scene_size([768, 432], 2.0, None), [768, 432]);
        assert_eq!(scene_size([1, 1], 2.0, Some(f64::NAN)), [1, 1]);
    }
}
