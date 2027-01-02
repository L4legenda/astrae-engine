//! Render a file card with the scene's cameras, material overrides and lighting.
use std::path::Path;

use anyhow::{Result, ensure};
use astrae_assets::authoring::Document;
use astrae_render::{Capture, EditorShading, Gpu};
use egui::ColorImage;

use super::PreviewScene;
use crate::navigation::CameraView;

impl PreviewScene {
    pub(crate) fn thumbnail(
        &mut self,
        gpu: &Gpu,
        root: &Path,
        doc: &Document,
        [width, height]: [u32; 2],
    ) -> Result<ColorImage> {
        self.update_light(doc);
        self.rebuild(doc, root, false)?;
        ensure!(self.materials_main.active(), "Нет материалов для рендера");
        let camera = self
            .cameras
            .iter()
            .find(|(id, _)| Some(*id) == doc.play_camera)
            .map_or(doc.camera, |(_, camera)| *camera);
        let camera = CameraView::from_camera(camera, 3.);
        self.frame.view_projection = camera.matrix(width as f32 / height as f32);
        let capture = Capture::try_new(gpu, width, height)?;
        let mut encoder = gpu.encoder();
        self.materials_main.encode(
            gpu,
            &self.assets,
            &mut encoder,
            &capture.view,
            [width, height],
            &self.frame,
            &self.lighting,
            Capture::FORMAT,
            camera.eye(),
            self.legacy_lighting.as_ref(),
            wgpu::Color {
                r: 0.045,
                g: 0.048,
                b: 0.065,
                a: 1.,
            },
            EditorShading::Lit,
            true,
        )?;
        capture.copy(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        let pixels = capture.rgba(gpu)?;
        ensure!(
            pixels.chunks_exact(4).any(|pixel| pixel != &pixels[..4]),
            "Пустой кадр"
        );
        Ok(ColorImage::from_rgba_unmultiplied(
            [width as usize, height as usize],
            &pixels,
        ))
    }
}
