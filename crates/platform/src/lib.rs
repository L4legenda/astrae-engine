//! Window surface ownership shared by the game window and the editor.
//! Covers sRGB format selection, resize configuration and swapchain recovery.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use astrae_render::{Gpu, platform_instance};
use wgpu::CurrentSurfaceTexture;

#[cfg(feature = "debug-menu")]
pub mod debug_menu;
pub mod window;
use winit::window::Window;

pub struct Frame {
    pub texture: wgpu::SurfaceTexture,
    pub suboptimal: bool,
}

pub struct WindowSurface {
    window: Arc<Window>,
    instance: wgpu::Instance,
    surface: Option<wgpu::Surface<'static>>,
    occluded: bool,
    pub gpu: Gpu,
    pub config: wgpu::SurfaceConfiguration,
}

impl WindowSurface {
    /// Create the surface, GPU device and initial configuration for `window`.
    pub fn new(window: Arc<Window>, prefer_srgb: bool) -> Result<Self> {
        Self::with_profiling(window, prefer_srgb, false)
    }

    pub fn with_profiling(window: Arc<Window>, prefer_srgb: bool, profile: bool) -> Result<Self> {
        let instance = platform_instance();
        let surface = instance.create_surface(window.clone())?;
        let gpu = pollster::block_on(Gpu::new(&instance, Some(&surface), profile))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .context("window surface configuration")?;
        if prefer_srgb
            && let Some(srgb) = surface
                .get_capabilities(&gpu.adapter)
                .formats
                .into_iter()
                .find(wgpu::TextureFormat::is_srgb)
        {
            config.format = srgb;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&gpu.device, &config);
        Ok(Self {
            window,
            instance,
            surface: Some(surface),
            occluded: false,
            gpu,
            config,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width, height) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.reconfigure();
    }

    pub fn reconfigure(&mut self) {
        self.surface().configure(&self.gpu.device, &self.config);
    }

    pub fn enable_copy_source(&mut self) {
        let usage = wgpu::TextureUsages::COPY_SRC;
        if self
            .surface()
            .get_capabilities(&self.gpu.adapter)
            .usages
            .contains(usage)
        {
            self.config.usage |= usage;
            self.reconfigure();
        }
    }

    pub fn surface(&self) -> &wgpu::Surface<'static> {
        self.surface
            .as_ref()
            .expect("surface is configured and owned by WindowSurface")
    }

    /// The graphics backend can detect a completely hidden window before
    /// winit sends an occlusion event. The next acquire probes it again.
    pub fn occluded(&self) -> bool {
        self.occluded
    }

    /// Acquire the next swapchain texture. Outdated/Lost surfaces are repaired
    /// and return `None`; the caller simply retries on the next frame.
    pub fn acquire(&mut self) -> Result<Option<Frame>> {
        self.occluded = false;
        match self.surface().get_current_texture() {
            CurrentSurfaceTexture::Success(texture) => Ok(Some(Frame {
                texture,
                suboptimal: false,
            })),
            CurrentSurfaceTexture::Suboptimal(texture) => Ok(Some(Frame {
                texture,
                suboptimal: true,
            })),
            CurrentSurfaceTexture::Outdated => {
                self.reconfigure();
                Ok(None)
            }
            CurrentSurfaceTexture::Lost => {
                // Release the old swapchain before recreating the surface.
                drop(self.surface.take());
                let surface = self
                    .instance
                    .create_surface(self.window.clone())
                    .context("recreating the lost window surface")?;
                surface.configure(&self.gpu.device, &self.config);
                self.surface = Some(surface);
                Ok(None)
            }
            CurrentSurfaceTexture::Timeout => Ok(None),
            CurrentSurfaceTexture::Occluded => {
                self.occluded = true;
                Ok(None)
            }
            CurrentSurfaceTexture::Validation => bail!("surface acquisition failed validation"),
        }
    }
}
