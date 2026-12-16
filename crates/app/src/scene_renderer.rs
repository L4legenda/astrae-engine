use anyhow::Result;
use astrae_assets::Assets;
use astrae_render::{Gpu, Renderer};

use crate::runtime::Runtime;

/// Prepares the same game scene for a window surface or an offscreen target.
pub(crate) struct SceneRenderer {
    renderer: Renderer,
    size: [u32; 2],
    uploaded: bool,
}

impl SceneRenderer {
    pub(crate) fn new(gpu: &Gpu, format: wgpu::TextureFormat, size: [u32; 2]) -> Self {
        Self {
            renderer: Renderer::new(gpu, format, size[0], size[1]),
            size,
            uploaded: false,
        }
    }

    pub(crate) fn resize(&mut self, gpu: &Gpu, size: [u32; 2]) {
        self.renderer.resize(gpu, size[0], size[1]);
        self.size = size;
    }

    fn aspect(&self) -> f32 {
        self.size[0] as f32 / self.size[1] as f32
    }

    pub(crate) fn upload_scene(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        runtime: &mut Runtime,
    ) -> Result<()> {
        runtime.extract(self.aspect());
        self.renderer.upload_static(gpu, assets, &runtime.frame)?;
        self.uploaded = true;
        Ok(())
    }

    pub(crate) fn encode(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        runtime: &mut Runtime,
        alpha: f32,
        target: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<()> {
        if !self.uploaded {
            self.upload_scene(gpu, assets, runtime)?;
        }
        let aspect = self.aspect();
        if runtime.playing() {
            runtime.extract_play(aspect, alpha);
            self.renderer.upload(gpu, assets, &runtime.moving);
            self.renderer
                .prepare_mixed(gpu, &runtime.frame, &runtime.moving)?;
            self.renderer.encode_mixed(encoder, target);
        } else {
            runtime.extract_view(aspect);
            self.renderer.prepare_static(gpu, &runtime.frame)?;
            self.renderer.encode(encoder, target, None);
        }
        Ok(())
    }
}
