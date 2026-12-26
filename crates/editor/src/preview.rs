pub(crate) mod sample;
mod scene;

use anyhow::Result;
use astrae_assets::{Camera, DirectionalLight, SceneLighting, lighting::Lighting};
use astrae_render::{EditorShading, Frame, Gpu, Renderer, SceneMaterials};
use egui::{Rect, TextureId};

use crate::{
    effects::Backdrop,
    navigation::{ASPECT, CameraView, aspect},
    view::View,
};

pub use scene::PreviewScene;
pub(crate) use scene::animation::{AnimationSample, AnimationTarget, Rig};
pub(crate) use scene::resolve_mesh;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

#[derive(Clone, Copy)]
pub struct ViewportContent<'a> {
    pub scene: &'a PreviewScene,
    pub viewport: Option<TextureId>,
    pub camera: Option<TextureId>,
    pub placement: Option<TextureId>,
}

pub struct Preview {
    material_image: sample::MaterialImage,
    viewport: PreviewTarget,
    last_viewport: Option<ViewportFrame>,
    camera_image: Option<CameraImage>,
    placement: Option<PlacementImage>,
}

impl Preview {
    pub(crate) fn viewport_texture(&self) -> &wgpu::Texture {
        self.viewport.target.texture()
    }
    pub(crate) fn camera_texture(&self) -> Option<&wgpu::Texture> {
        self.camera_image
            .as_ref()
            .map(|c| c.target.target.texture())
    }
    pub fn new(gpu: &Gpu, ui: &mut egui_wgpu::Renderer) -> Self {
        Self {
            material_image: sample::MaterialImage::new(gpu, ui),
            viewport: PreviewTarget::new(gpu, ui, [1, 1]),
            last_viewport: None,
            camera_image: None,
            placement: None,
        }
    }

    pub fn content<'a>(&self, scene: &'a PreviewScene) -> ViewportContent<'a> {
        ViewportContent {
            scene,
            viewport: Some(self.viewport.texture),
            camera: self.camera_image.as_ref().map(|image| image.target.texture),
            placement: self.placement.as_ref().map(|image| image.texture),
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, ui: &mut egui_wgpu::Renderer, rect: Rect, pixels: f32) {
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let size = [
            (rect.width() * pixels).round() as u32,
            (rect.height() * pixels).round() as u32,
        ]
        .map(|size| size.clamp(1, limit));
        if self.viewport.size != size {
            self.last_viewport = None;
            self.viewport.resize(gpu, ui, size);
        }
        if let Some(image) = &mut self.placement
            && image.size != size
        {
            let (target, display) = texture(gpu, size);
            image.size = size;
            image.target = target;
            ui.update_egui_texture_from_wgpu_texture(
                &gpu.device,
                &display,
                wgpu::FilterMode::Linear,
                image.texture,
            );
        }
    }

    /// The scene's CPU asset cache was replaced, so its handles may be reused.
    pub fn reset_assets(&mut self, gpu: &Gpu) {
        self.last_viewport = None;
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
        scene: &mut PreviewScene,
        view: &mut View,
    ) -> Result<()> {
        let camera = view.camera();
        let frame = ViewportFrame {
            revision: scene.revision,
            highlight_revision: scene.highlight_revision,
            light_direction: scene.frame.light_direction,
            light_color: scene.frame.light_color,
            settings: ViewSettings {
                camera: view.camera(),
                aspect: aspect(view.rect),
                shading: view.shading,
                grid: view.grid && !view.piloting(),
            },
        };
        if self.last_viewport != Some(frame) || scene.materials_main.material_time().is_some() {
            scene.upload_pose(gpu, &mut self.viewport.renderer);
            self.viewport.encode(
                gpu,
                encoder,
                &scene.assets,
                &scene.frame,
                &scene.lighting,
                scene.static_revision,
                &mut scene.materials_main,
                scene.legacy_lighting.as_ref(),
                &self.viewport.target.clone(),
                frame.settings,
            )?;
            if scene.highlight.active() {
                let depth = match view.shading {
                    EditorShading::Lit | EditorShading::Material
                        if scene.materials_main.active() =>
                    {
                        scene.materials_main.scene_depth()
                    }
                    _ => Some(self.viewport.renderer.editor_depth()),
                };
                if let Some(depth) = depth {
                    scene.highlight.draw(
                        gpu,
                        &scene.assets,
                        encoder,
                        &self.viewport.target,
                        FORMAT,
                        depth,
                        frame.settings.camera.matrix(frame.settings.aspect),
                        scene.materials_main.posed_parts(scene.highlighted_instance),
                    );
                }
            }
            self.last_viewport = Some(frame);
        }
        if let (Some(image), Some(placement)) = (&self.placement, &mut view.placement_preview)
            && placement.visible
        {
            placement.encode(
                gpu,
                encoder,
                &image.target,
                image.size,
                FORMAT,
                camera,
                view.rect,
                scene,
            )?;
        }
        Ok(())
    }

    pub fn init_placement(&mut self, gpu: &Gpu, ui: &mut egui_wgpu::Renderer) {
        self.placement.get_or_insert_with(|| {
            let size = self.viewport.size;
            let (target, display) = texture(gpu, size);
            let texture =
                ui.register_native_texture(&gpu.device, &display, wgpu::FilterMode::Linear);
            PlacementImage {
                size,
                target,
                texture,
            }
        });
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
        scene: &mut PreviewScene,
        camera: Camera,
        light: DirectionalLight,
    ) -> Result<()> {
        let Some(image) = self.camera_image.as_mut() else {
            return Ok(());
        };
        scene.materials_camera.share_geometry(&scene.materials_main);
        let state = (camera, light, scene.revision);
        if image.last == Some(state) && scene.materials_camera.material_time().is_none() {
            return Ok(());
        }
        if !scene.materials_camera.active() {
            scene.upload_pose(gpu, &mut image.target.renderer);
        }
        image.target.encode(
            gpu,
            encoder,
            &scene.assets,
            &scene.frame,
            &scene.lighting,
            scene.static_revision,
            &mut scene.materials_camera,
            scene.legacy_lighting.as_ref(),
            &image.target.target.clone(),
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

struct PlacementImage {
    size: [u32; 2],
    target: wgpu::TextureView,
    texture: TextureId,
}

#[derive(Clone, Copy, PartialEq)]
struct ViewportFrame {
    revision: u64,
    highlight_revision: u64,
    light_direction: glam::Vec3,
    light_color: glam::Vec3,
    settings: ViewSettings,
}

#[derive(Clone, Copy, PartialEq)]
struct ViewSettings {
    camera: CameraView,
    aspect: f32,
    shading: EditorShading,
    grid: bool,
}

struct PreviewTarget {
    size: [u32; 2],
    renderer: Renderer,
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
    }

    fn reset_assets(&mut self, gpu: &Gpu) {
        self.renderer = Renderer::new_editor(gpu, FORMAT, self.size[0], self.size[1]);
        self.geometry_revision = None;
    }

    #[allow(clippy::too_many_arguments)]
    fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        assets: &astrae_assets::Assets,
        source: &Frame,
        lighting: &Lighting,
        revision: u64,
        materials: &mut SceneMaterials,
        legacy_lighting: Option<&SceneLighting>,
        target: &wgpu::TextureView,
        settings: ViewSettings,
    ) -> Result<()> {
        let matrix = settings.camera.matrix(settings.aspect);
        let frame = Frame {
            view_projection: matrix,
            light_direction: source.light_direction,
            light_color: source.light_color,
            objects: Vec::new(),
        };
        if materials.active()
            && matches!(
                settings.shading,
                EditorShading::Lit | EditorShading::Material
            )
        {
            materials.encode(
                gpu,
                assets,
                encoder,
                target,
                self.size,
                &frame,
                lighting,
                FORMAT,
                settings.camera.eye(),
                legacy_lighting,
                wgpu::Color::TRANSPARENT,
                settings.shading,
                true,
            )?;
        } else {
            if self.geometry_revision != Some(revision) {
                self.renderer.upload_static(gpu, assets, source)?;
                self.geometry_revision = Some(revision);
            }
            self.renderer.prepare_static(gpu, &frame)?;
            if settings.shading == EditorShading::Wire {
                self.renderer.prepare_wire_edges(gpu, assets, source);
            }
            self.renderer
                .encode_editor(encoder, target, settings.shading);
        }
        self.backdrop.encode(
            &gpu.queue,
            encoder,
            target,
            matrix,
            settings.camera.eye(),
            settings.grid,
            settings.shading,
        );
        Ok(())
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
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
    #[ignore = "requires a GPU"]
    fn material_preview_ignores_light_but_scene_light_mode_uses_it() {
        use astrae_assets::authoring::{Document, Node};
        use glam::Vec3;

        let root = tempfile::tempdir().unwrap();
        let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/crate.glb");
        std::fs::copy(model, root.path().join("crate.glb")).unwrap();
        let mut document = Document::new("Material preview".into());
        document
            .nodes
            .push(Node::new(1, "Cube".into(), Some("crate.glb".into())));
        let mut scene = PreviewScene::default();
        scene.sync(&document, root.path(), false).unwrap();
        scene
            .materials_main
            .prepare_all(&mut scene.assets, &scene.frame);

        let gpu = gpu();
        let mut ui = egui_wgpu::Renderer::new(&gpu.device, FORMAT, Default::default());
        let mut target = PreviewTarget::new(&gpu, &mut ui, [128, 128]);
        let capture = Capture::new(&gpu, 128, 128);
        let mut render = |shading, color| {
            scene.frame.light_color = color;
            let mut encoder = gpu.encoder();
            target
                .encode(
                    &gpu,
                    &mut encoder,
                    &scene.assets,
                    &scene.frame,
                    &scene.lighting,
                    scene.revision,
                    &mut scene.materials_main,
                    None,
                    &capture.view,
                    ViewSettings {
                        camera: CameraView::default(),
                        aspect: 1.,
                        shading,
                        grid: false,
                    },
                )
                .unwrap();
            capture.copy(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            capture.rgba(&gpu).unwrap()
        };
        let wire = render(EditorShading::Wire, Vec3::X);
        let solid = render(EditorShading::Solid, Vec3::X);
        let material = render(EditorShading::Material, Vec3::X);
        let lit = render(EditorShading::Lit, Vec3::X);
        assert!(wire != solid && solid != material && material != lit);
        assert!(lit != render(EditorShading::Lit, Vec3::Y));
        assert!(material == render(EditorShading::Material, Vec3::Y));
        assert!(solid == render(EditorShading::Solid, Vec3::Y));
        assert!(wire == render(EditorShading::Wire, Vec3::Y));
        assert!(lit == render(EditorShading::Lit, Vec3::X));
    }

    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../ai-tests/editor/project_preview.rs"
    ));
}
