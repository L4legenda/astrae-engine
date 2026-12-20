//! Render the 3D layer separately on high-density displays. Menus, text and
//! pointer events always use the full window resolution. Captures default to 1:1.
use std::time::Instant;

use astrae_render::Gpu;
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

#[derive(Default)]
pub(crate) struct SceneOutput {
    pub size: [u32; 2],
    pub view: Option<wgpu::TextureView>,
    blitter: Option<TextureBlitter>,
}

impl SceneOutput {
    pub fn resize(
        &mut self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        native: [u32; 2],
        dpi: f64,
        preview: bool,
    ) {
        let requested = std::env::var("ASTRAE_RENDER_SCALE")
            .ok()
            .and_then(|v| v.parse().ok());
        let size = if preview {
            native
        } else {
            scene_size(native, dpi, requested)
        };
        self.prepare(gpu, format, native, size);
    }

    pub(super) fn prepare(
        &mut self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        native: [u32; 2],
        size: [u32; 2],
    ) {
        if size == self.size && (size != native) == self.view.is_some() {
            return;
        }
        self.size = size;
        if size == native {
            self.view = None;
            return;
        }
        let device = &gpu.device;
        self.blitter.get_or_insert_with(|| {
            TextureBlitterBuilder::new(device, format)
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
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        self.view = Some(texture.create_view(&Default::default()));
    }

    pub fn composite(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        if let (Some(view), Some(blitter)) = (&self.view, &self.blitter) {
            blitter.copy(&gpu.device, encoder, view, target);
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
    detail_frames: usize,
    pub auto_dialogue: bool,
}

impl WindowBenchmark {
    pub fn new(count: usize, auto_dialogue: bool) -> Self {
        let start = Instant::now();
        Self {
            start,
            last: start,
            missed_since: None,
            warmup: 12,
            count,
            times: Vec::with_capacity(count),
            detail_frames: 0,
            auto_dialogue,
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

    /// With automatic dialogue, measure the settled gameplay camera, including
    /// the distant actor. Never include the room reveal in steady-state timings.
    pub fn ready(&self, game: &crate::game::Game) -> anyhow::Result<bool> {
        let ready = game.arrival.is_none()
            && (!self.auto_dialogue
                || (!game.has_active_dialogue()
                    && (game.room != crate::rooms::Room::Office
                        || game.office.as_ref().is_some_and(|office| {
                            !office.flow.locks_controls() && office.camera.gameplay_ready()
                        }))));
        anyhow::ensure!(
            ready || self.start.elapsed().as_secs() < 45,
            "Window benchmark could not reach the gameplay camera"
        );
        Ok(ready)
    }

    pub fn presented(&mut self, native: [u32; 2], scene: [u32; 2], detail: bool) -> bool {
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
        self.detail_frames += usize::from(detail);
        if self.times.len() < self.count {
            return false;
        }
        self.times.sort_unstable_by(f64::total_cmp);
        let percentile = |q: f64| self.times[((self.count - 1) as f64 * q).round() as usize];
        let fps = self.count as f64 * 1000.0 / self.times.iter().sum::<f64>();
        println!(
            "window {}x{} scene={}x{} vsync=on frames={} p50_ms={:.3} p95_ms={:.3} fps={fps:.1} detail_frames={}",
            native[0],
            native[1],
            scene[0],
            scene[1],
            self.count,
            percentile(0.5),
            percentile(0.95),
            self.detail_frames,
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
