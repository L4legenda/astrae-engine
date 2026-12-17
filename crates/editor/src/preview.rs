mod scene;

use std::path::PathBuf;

use anyhow::Result;
use astrae_assets::{Camera, DirectionalLight};
use astrae_render::{
    EditorShading, Frame, Gpu, Light, PbrFrame, PbrObject, PbrRenderer, PostProcess, Renderer,
    Tonemap,
};
use egui::{Rect, TextureId};
use glam::Vec3;

use crate::{
    effects::Backdrop,
    navigation::{ASPECT, CameraView, aspect},
    view::View,
};

pub use scene::PreviewScene;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

#[derive(Clone, Copy)]
pub struct ViewportContent<'a> {
    pub scene: &'a PreviewScene,
    pub viewport: Option<TextureId>,
    pub camera: Option<TextureId>,
}

pub struct Preview {
    viewport: PreviewTarget,
    camera_image: Option<CameraImage>,
}

impl Preview {
    pub fn new(gpu: &Gpu, ui: &mut egui_wgpu::Renderer) -> Self {
        Self {
            viewport: PreviewTarget::new(gpu, ui, [1, 1]),
            camera_image: None,
        }
    }

    pub fn content<'a>(&self, scene: &'a PreviewScene) -> ViewportContent<'a> {
        ViewportContent {
            scene,
            viewport: Some(self.viewport.texture),
            camera: self.camera_image.as_ref().map(|image| image.target.texture),
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, ui: &mut egui_wgpu::Renderer, rect: Rect, pixels: f32) {
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let size = [
            (rect.width() * pixels).round() as u32,
            (rect.height() * pixels).round() as u32,
        ]
        .map(|size| size.clamp(1, limit));
        self.viewport.resize(gpu, ui, size);
    }

    /// The scene's CPU asset cache was replaced, so its handles may be reused.
    pub fn reset_assets(&mut self, gpu: &Gpu) {
        self.viewport.reset_assets(gpu);
        if let Some(image) = &mut self.camera_image {
            image.target.reset_assets(gpu);
            image.last = None;
        }
    }

    pub fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        scene: &PreviewScene,
        view: &View,
    ) -> Result<()> {
        self.viewport.encode(
            gpu,
            encoder,
            scene,
            ViewSettings {
                camera: view.camera(),
                aspect: aspect(view.rect),
                shading: view.shading,
                grid: view.grid && !view.piloting(),
            },
        )
    }

    pub fn init_camera_image(&mut self, gpu: &Gpu, ui: &mut egui_wgpu::Renderer) {
        self.camera_image.get_or_insert_with(|| CameraImage {
            target: PreviewTarget::new(gpu, ui, [640, 360]),
            last: None,
        });
    }

    pub fn encode_camera(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        scene: &PreviewScene,
        camera: Camera,
        light: DirectionalLight,
    ) -> Result<()> {
        let Some(image) = self.camera_image.as_mut() else {
            return Ok(());
        };
        let state = (camera, light, scene.revision);
        if image.last == Some(state) {
            return Ok(());
        }
        image.target.encode(
            gpu,
            encoder,
            scene,
            ViewSettings {
                camera: CameraView::from_camera(camera, 3.),
                aspect: ASPECT,
                shading: EditorShading::Lit,
                grid: false,
            },
        )?;
        image.last = Some(state);
        Ok(())
    }
}

struct CameraImage {
    target: PreviewTarget,
    last: Option<(Camera, DirectionalLight, u64)>,
}

struct ViewSettings {
    camera: CameraView,
    aspect: f32,
    shading: EditorShading,
    grid: bool,
}

struct PreviewTarget {
    size: [u32; 2],
    renderer: Renderer,
    pbr: PbrRenderer,
    probe_loaded: Option<PathBuf>,
    backdrop: Backdrop,
    target: wgpu::TextureView,
    texture: TextureId,
    geometry_revision: Option<u64>,
}

impl PreviewTarget {
    fn new(gpu: &Gpu, ui: &mut egui_wgpu::Renderer, size: [u32; 2]) -> Self {
        let (target, display) = texture(gpu, size);
        Self {
            size,
            renderer: Renderer::new_editor(gpu, FORMAT, size[0], size[1]),
            pbr: PbrRenderer::new(gpu, FORMAT, size[0], size[1]),
            probe_loaded: None,
            backdrop: Backdrop::new(&gpu.device, FORMAT),
            target,
            texture: ui.register_native_texture(&gpu.device, &display, wgpu::FilterMode::Linear),
            geometry_revision: None,
        }
    }

    fn resize(&mut self, gpu: &Gpu, ui: &mut egui_wgpu::Renderer, size: [u32; 2]) {
        if self.size == size {
            return;
        }
        self.size = size;
        let (target, display) = texture(gpu, size);
        self.target = target;
        ui.update_egui_texture_from_wgpu_texture(
            &gpu.device,
            &display,
            wgpu::FilterMode::Linear,
            self.texture,
        );
        self.renderer.resize(gpu, size[0], size[1]);
        self.pbr.resize(gpu, size[0], size[1]);
    }

    fn reset_assets(&mut self, gpu: &Gpu) {
        self.renderer = Renderer::new_editor(gpu, FORMAT, self.size[0], self.size[1]);
        self.pbr = PbrRenderer::new(gpu, FORMAT, self.size[0], self.size[1]);
        self.probe_loaded = None;
        self.geometry_revision = None;
    }

    fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        scene: &PreviewScene,
        settings: ViewSettings,
    ) -> Result<()> {
        let target = self.target.clone();
        self.encode_into(gpu, encoder, scene, settings, &target)
    }

    fn encode_into(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        scene: &PreviewScene,
        settings: ViewSettings,
        target: &wgpu::TextureView,
    ) -> Result<()> {
        let matrix = settings.camera.matrix(settings.aspect);
        let textured = !scene.pbr_nodes.is_empty()
            && matches!(
                settings.shading,
                EditorShading::Lit | EditorShading::Material
            );
        if textured {
            // Clear the target, draw the editor backdrop + grid first, then
            // composite the PBR scene over it (transparent background).
            {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Editor preview clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    ..Default::default()
                });
            }
            self.backdrop.encode(
                &gpu.queue,
                encoder,
                target,
                matrix,
                settings.camera.eye(),
                settings.grid,
            );
            if self.probe_loaded != scene.probe_path {
                self.probe_loaded = scene.probe_path.clone();
                if let Some(path) = &scene.probe_path
                    && let Ok(bytes) = std::fs::read(path)
                {
                    let _ = self.pbr.load_environment_ktx2(gpu, &bytes);
                }
            }
            let mut objects = Vec::with_capacity(scene.pbr_nodes.len());
            for node in &scene.pbr_nodes {
                let mut object = PbrObject::new(node.mesh, node.material, node.model);
                if let Some(joints) = &node.joints {
                    object = object.skinned(joints);
                }
                objects.push(object);
            }
            let lights = preview_lights(scene);
            let ambient = preview_ambient(scene);
            let post = preview_post(scene);
            let frame = PbrFrame {
                view_projection: matrix,
                camera_position: settings.camera.eye(),
                ambient,
                clear: wgpu::Color {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                },
                lights: &lights,
                objects: &objects,
                viewport: [self.size[0] as f32, self.size[1] as f32],
                clip_plane: [0.0, 0.0, 0.0, 1.0],
                time: 0.0,
                post,
                environment: if scene.probe_path.is_some() {
                    [0.32, 0.0]
                } else {
                    [0.0, 0.0]
                },
            };
            self.pbr
                .render_into(gpu, &scene.assets, encoder, target, &frame)?;
            return Ok(());
        }
        if self.geometry_revision != Some(scene.revision) {
            self.renderer
                .upload_static(gpu, &scene.assets, &scene.frame)?;
            self.geometry_revision = Some(scene.revision);
        }
        let frame = Frame {
            view_projection: matrix,
            light_direction: scene.frame.light_direction,
            light_color: scene.frame.light_color,
            objects: Vec::new(),
        };
        self.renderer.prepare_static(gpu, &frame)?;
        if settings.shading == EditorShading::Wire {
            self.renderer
                .prepare_wire_edges(gpu, &scene.assets, &scene.frame);
        }
        self.renderer
            .encode_editor(encoder, target, settings.shading);
        self.backdrop.encode(
            &gpu.queue,
            encoder,
            target,
            matrix,
            settings.camera.eye(),
            settings.grid,
        );
        Ok(())
    }
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn preview_lights(scene: &PreviewScene) -> Vec<Light> {
    let mut lights: Vec<Light> = scene
        .pbr_lights
        .iter()
        .filter_map(|light| match light.kind.as_str() {
            "directional" => {
                let mut result = Light::directional(
                    Vec3::from_array(light.direction),
                    Vec3::from_array(light.color),
                    light.intensity.max(0.5),
                );
                if light.shadows {
                    result = result.with_shadows();
                }
                Some(result)
            }
            "point" | "spot" => {
                let mut result = Light::point(
                    Vec3::from_array(light.position),
                    Vec3::from_array(light.color),
                    light.intensity.max(0.002),
                    light.range.max(0.1),
                );
                if light.shadows {
                    result = result.with_shadows();
                }
                Some(result)
            }
            _ => None,
        })
        .collect();
    if lights.is_empty() {
        let color = scene.pbr_doc_light.color.map(srgb_to_linear);
        lights.push(Light::directional(
            Vec3::from_array(scene.pbr_doc_light.direction),
            Vec3::from_array(color),
            3.0,
        ));
    }
    lights
}

fn preview_ambient(scene: &PreviewScene) -> [f32; 3] {
    match &scene.pbr_environment {
        Some(environment) => {
            let linear = environment.ambient_color.map(srgb_to_linear);
            linear.map(|channel| channel * environment.ambient_brightness * 0.004)
        }
        None => [0.22, 0.24, 0.27],
    }
}

fn preview_post(scene: &PreviewScene) -> PostProcess {
    let exposure = match &scene.pbr_environment {
        Some(environment) => 1.15 * 2.0f32.powf((environment.exposure_ev100 - 5.65) * 0.5),
        None => 1.2,
    };
    PostProcess {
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
        fxaa: false,
        transparent_background: true,
    }
}

fn texture(gpu: &Gpu, size: [u32; 2]) -> (wgpu::TextureView, wgpu::TextureView) {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Editor viewport"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[FORMAT],
    });
    let display = texture.create_view(&Default::default());
    let render = texture.create_view(&wgpu::TextureViewDescriptor {
        format: Some(FORMAT),
        ..Default::default()
    });
    (render, display)
}

#[cfg(test)]
mod tests {
    use super::*;
    use astrae_render::{Capture, platform_instance};
    use egui::pos2;

    fn gpu() -> Gpu {
        let instance = platform_instance();
        pollster::block_on(Gpu::new(&instance, None, false)).expect("GPU")
    }

    #[test]
    #[ignore = "requires the local Clinic of Desires project assets and a GPU"]
    fn clinic_level_renders_with_textured_materials_in_the_editor() {
        let root =
            std::path::PathBuf::from(std::env::var("ASTRAE_CLINIC_ASSETS").unwrap_or_else(|_| {
                "/Users/l4legenda/Projects/Clinic-of-desires-astrae/assets".into()
            }));
        let level = root.join(
            std::env::var("ASTRAE_CLINIC_LEVEL")
                .unwrap_or_else(|_| "levels/doctor_office.scene".into()),
        );
        let document = astrae_assets::authoring::Document::read(&level).expect("level");
        let mut scene = PreviewScene::default();
        scene.sync(&document, &root, false).expect("preview scene");
        eprintln!(
            "pbr nodes={} lights={} env={} probe={}",
            scene.pbr_nodes.len(),
            scene.pbr_lights.len(),
            scene.pbr_environment.is_some(),
            scene.probe_path.is_some()
        );
        assert!(!scene.pbr_nodes.is_empty(), "level loaded PBR primitives");
        if level.to_string_lossy().contains("clinic_")
            || level.to_string_lossy().contains("doctor_office")
        {
            assert!(
                scene
                    .pbr_nodes
                    .iter()
                    .any(|node| to_texture_count(&scene.assets, node.material) > 0),
                "clinic palette materials carry textures"
            );
        }

        let gpu = gpu();
        let mut ui = egui_wgpu::Renderer::new(&gpu.device, FORMAT, Default::default());
        let size = [960u32, 600u32];
        let mut target = PreviewTarget::new(&gpu, &mut ui, size);
        let capture = Capture::new(&gpu, size[0], size[1]);
        let rect = Rect::from_min_size(pos2(0., 0.), egui::vec2(size[0] as f32, size[1] as f32));
        let camera = CameraView::from_camera(document.camera, 3.0);
        let settings = ViewSettings {
            camera,
            aspect: aspect(rect),
            shading: EditorShading::Lit,
            grid: true,
        };
        let mut encoder = gpu.encoder();
        target
            .encode_into(&gpu, &mut encoder, &scene, settings, &capture.view)
            .expect("encode preview");
        capture.copy(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        let rgba = capture.rgba(&gpu).expect("readback");
        let image = image::RgbaImage::from_raw(size[0], size[1], rgba).expect("image");
        let out = std::env::var("ASTRAE_PREVIEW_OUT")
            .unwrap_or_else(|_| "/tmp/astrae-editor-preview.png".into());
        image.save(&out).expect("save preview");
        eprintln!("saved preview to {out}");
        // The render must not be a single flat clay/background colour.
        let mut min = [255u8; 3];
        let mut max = [0u8; 3];
        let mut sum = [0u64; 3];
        for pixel in image.pixels() {
            for channel in 0..3 {
                min[channel] = min[channel].min(pixel[channel]);
                max[channel] = max[channel].max(pixel[channel]);
                sum[channel] += u64::from(pixel[channel]);
            }
        }
        let count = (size[0] * size[1]) as u64;
        let mean = sum.map(|value| value / count);
        eprintln!("mean={mean:?} min={min:?} max={max:?}");
        assert!(mean.iter().any(|value| (60..=200).contains(value)));
        assert!(max.iter().any(|value| *value > 150));
        assert!(min.iter().any(|value| *value < 120));
    }

    fn to_texture_count(
        assets: &astrae_assets::Assets,
        id: astrae_assets::model::PbrMaterialId,
    ) -> usize {
        let material = assets.pbr_material(id);
        [
            material.base_color_texture,
            material.metallic_roughness_texture,
            material.emissive_texture,
            material.normal_texture,
        ]
        .into_iter()
        .flatten()
        .count()
    }
}
