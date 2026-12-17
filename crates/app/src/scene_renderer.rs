use std::path::PathBuf;

use anyhow::Result;
use astrae_assets::{Assets, PbrScene};
use astrae_render::{Gpu, Light, PbrFrame, PbrObject, PbrRenderer, PostProcess, Renderer, Tonemap};

use crate::runtime::Runtime;

/// Prepares the same game scene for a window surface or an offscreen target.
pub(crate) struct SceneRenderer {
    renderer: Renderer,
    pbr: Option<PbrRenderer>,
    format: wgpu::TextureFormat,
    probe_loaded: Option<PathBuf>,
    size: [u32; 2],
    uploaded: bool,
}

impl SceneRenderer {
    pub(crate) fn new(gpu: &Gpu, format: wgpu::TextureFormat, size: [u32; 2]) -> Self {
        Self {
            renderer: Renderer::new(gpu, format, size[0], size[1]),
            pbr: None,
            format,
            probe_loaded: None,
            size,
            uploaded: false,
        }
    }

    pub(crate) fn resize(&mut self, gpu: &Gpu, size: [u32; 2]) {
        self.renderer.resize(gpu, size[0], size[1]);
        if let Some(pbr) = &mut self.pbr {
            pbr.resize(gpu, size[0], size[1]);
        }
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
        if runtime.pbr().is_some() && !runtime.playing() {
            let aspect = self.aspect();
            runtime.extract_view(aspect);
            let scene = runtime.pbr().expect("checked above");
            return self.encode_pbr(gpu, assets, runtime, scene, target, encoder);
        }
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

    /// Native scenes with FBX/GLB materials render through the PBR pipeline,
    /// mirroring the editor preview (level lights, environment and IBL probe).
    fn encode_pbr(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        runtime: &Runtime,
        scene: &PbrScene,
        target: &wgpu::TextureView,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<()> {
        let pbr = self
            .pbr
            .get_or_insert_with(|| PbrRenderer::new(gpu, self.format, self.size[0], self.size[1]));
        if self.probe_loaded != scene.probe {
            self.probe_loaded = scene.probe.clone();
            if let Some(path) = &scene.probe
                && let Ok(bytes) = std::fs::read(path)
            {
                let _ = pbr.load_environment_ktx2(gpu, &bytes);
            }
        }
        let objects: Vec<PbrObject> = scene
            .objects
            .iter()
            .map(|object| {
                let mut result = PbrObject::new(object.mesh, object.material, object.transform);
                if let Some(joints) = &object.joints {
                    result = result.skinned(joints);
                }
                result
            })
            .collect();
        let mut lights: Vec<Light> = scene
            .lights
            .iter()
            .filter_map(|light| {
                let color = glam::Vec3::from_array(light.color);
                match light.kind.as_str() {
                    "directional" => {
                        let mut result = Light::directional(
                            glam::Vec3::from_array(light.direction),
                            color,
                            light.intensity.max(0.5),
                        );
                        if light.shadows {
                            result = result.with_shadows();
                        }
                        Some(result)
                    }
                    "point" | "spot" => {
                        let mut result = Light::point(
                            glam::Vec3::from_array(light.position),
                            color,
                            light.intensity.max(0.002),
                            light.range.max(0.1),
                        );
                        if light.shadows {
                            result = result.with_shadows();
                        }
                        Some(result)
                    }
                    _ => None,
                }
            })
            .collect();
        if lights.is_empty() {
            lights.push(Light::directional(
                runtime.frame.light_direction.normalize_or_zero(),
                runtime.frame.light_color.map(srgb_to_linear),
                3.0,
            ));
        }
        let ambient = match &scene.environment {
            Some(environment) => {
                let linear = environment.ambient_color.map(srgb_to_linear);
                linear.map(|channel| channel * environment.ambient_brightness * 0.004)
            }
            None => [0.22, 0.24, 0.27],
        };
        let exposure = match &scene.environment {
            Some(environment) => 1.15 * 2.0f32.powf((environment.exposure_ev100 - 5.65) * 0.5),
            None => 1.2,
        };
        let post = PostProcess {
            tonemap: Tonemap::AgX,
            exposure,
            saturation: 1.18,
            contrast: 1.03,
            gamma: 0.96,
            tint: [1.02, 1.0, 0.97],
            bloom_intensity: 0.05,
            bloom_threshold: 1.6,
            bloom_softness: 0.5,
            ao_strength: 0.62,
            ao_radius: 0.25,
            ao_bias: 0.02,
            fxaa: true,
            transparent_background: false,
        };
        let frame = PbrFrame {
            view_projection: runtime.frame.view_projection,
            camera_position: runtime.eye(),
            ambient,
            clear: wgpu::Color {
                r: 0.018,
                g: 0.02,
                b: 0.026,
                a: 1.0,
            },
            lights: &lights,
            objects: &objects,
            viewport: [self.size[0] as f32, self.size[1] as f32],
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            time: 0.0,
            post,
            environment: if scene.probe.is_some() {
                [0.32, 0.0]
            } else {
                [0.0, 0.0]
            },
        };
        pbr.render_into(gpu, assets, encoder, target, &frame)
    }
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}
