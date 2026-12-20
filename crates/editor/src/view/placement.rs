use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

use anyhow::Result;
use astrae_assets::{Assets, Material, authoring::resolve_asset};
use astrae_render::{Frame, Gpu, RenderObject, SceneMaterials};
use egui::{Color32, Painter, Rect, Stroke, Vec2};
use glam::{Mat4, Vec3};

use crate::{
    editor::Editor,
    files::model::reference::Reference,
    navigation::{CameraView, Pointer, aspect, project},
    preview::{PreviewScene, ViewportContent},
};

use super::View;

const MAX_DISTANCE: f32 = 200.;
const POSITION_LIMIT: f32 = 1000.;

pub(crate) struct PlacementPreview {
    path: PathBuf,
    reference: Option<Reference>,
    assets: Assets,
    materials: SceneMaterials,
    position: Vec3,
    pub(crate) visible: bool,
    min: Vec3,
    max: Vec3,
}

pub(super) struct PlacementJob {
    path: PathBuf,
    receiver: Receiver<Result<PlacementPreview>>,
}

impl PlacementJob {
    fn start(root: PathBuf, path: PathBuf, wake: egui::Context) -> Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let request = path.clone();
        std::thread::Builder::new()
            .name("Astrae model placement".into())
            .spawn(move || {
                if sender.send(PlacementPreview::load(&root, request)).is_ok() {
                    wake.request_repaint();
                }
            })?;
        Ok(Self { path, receiver })
    }

    fn poll(&self) -> Result<Option<PlacementPreview>> {
        match self.receiver.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

impl PlacementPreview {
    fn load(root: &Path, path: PathBuf) -> Result<Self> {
        let mut assets = Assets::default();
        let reference = astrae_assets::files::is_image(&path)
            .then(|| Reference::prepare(root, &path))
            .transpose()?;
        let id = if let Some(image) = &reference {
            image.preview(&mut assets)?
        } else {
            assets.load_scene_mesh(&resolve_asset(root, &path)?)?
        };
        let mesh = assets.mesh(id);
        let radius = mesh.radius;
        let (min, max) = mesh
            .vertices
            .iter()
            .map(|vertex| Vec3::from(vertex.position))
            .fold(
                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(min, max), point| (min.min(point), max.max(point)),
            );
        let material = assets.add_material(Material {
            version: 1,
            base_color: [0.72, 0.48, 0.24],
        });
        let frame = Frame {
            view_projection: Mat4::IDENTITY,
            light_direction: Vec3::ZERO,
            light_color: Vec3::ONE,
            objects: vec![RenderObject::new(id, material, Mat4::IDENTITY, radius)],
        };
        let mut materials = SceneMaterials::default();
        materials.prepare_all(&mut assets, &frame);
        Ok(Self {
            path,
            reference,
            assets,
            materials,
            position: Vec3::ZERO,
            visible: false,
            min,
            max,
        })
    }

    fn place(self, editor: &mut Editor, point: Vec3) -> Result<()> {
        if let Some(reference) = self.reference {
            editor.add_reference(reference, point)
        } else {
            editor.add_loaded_model(self.path, point)?;
            editor.status = "Модель размещена".into();
            Ok(())
        }
    }

    fn anchor(&self) -> Vec3 {
        let center = (self.min + self.max) * 0.5;
        Vec3::new(center.x, self.min.y, center.z)
    }

    fn paint(&self, painter: &Painter, camera: CameraView, rect: Rect, contact: Vec3) {
        let matrix = camera.matrix(aspect(rect));
        let projection = matrix * Mat4::from_translation(self.position);
        let corners = [
            Vec3::new(self.min.x, self.min.y, self.min.z),
            Vec3::new(self.max.x, self.min.y, self.min.z),
            Vec3::new(self.max.x, self.min.y, self.max.z),
            Vec3::new(self.min.x, self.min.y, self.max.z),
        ]
        .map(|point| project(projection, rect, point));
        let stroke = Stroke::new(1.5_f32, crate::theme::FOCUS);
        for i in 0..4 {
            if let (Some(a), Some(b)) = (corners[i], corners[(i + 1) % 4]) {
                painter.line_segment([a, b], stroke);
            }
        }
        if let Some(point) = project(matrix, rect, contact) {
            painter.line_segment([point - Vec2::X * 5., point + Vec2::X * 5.], stroke);
            painter.line_segment([point - Vec2::Y * 5., point + Vec2::Y * 5.], stroke);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: [u32; 2],
        format: wgpu::TextureFormat,
        camera: CameraView,
        rect: Rect,
        scene: &PreviewScene,
    ) -> Result<()> {
        let frame = Frame {
            view_projection: camera.matrix(aspect(rect)),
            light_direction: scene.frame.light_direction,
            light_color: scene.frame.light_color,
            objects: Vec::new(),
        };
        self.materials.encode(
            gpu,
            &self.assets,
            encoder,
            target,
            size,
            &frame,
            &scene.lighting,
            format,
            camera.eye(),
            scene.legacy_lighting.as_ref(),
            wgpu::Color::TRANSPARENT,
            astrae_render::EditorShading::Lit,
            false,
        )
    }
}

impl View {
    fn complete_placement(&mut self, editor: &mut Editor) {
        for _ in 0..self.placement_drops.len() {
            let (contact, job) = self.placement_drops.pop_front().unwrap();
            match job.poll() {
                Ok(Some(preview)) => {
                    let position = contact - preview.anchor();
                    if !bounded(position) {
                        editor.report(Err(anyhow::anyhow!("Точка размещения вне диапазона")));
                        continue;
                    }
                    let result = preview.place(editor, position);
                    editor.report(result);
                }
                Ok(None) => self.placement_drops.push_back((contact, job)),
                Err(error) => editor.report(Err(error)),
            }
        }
    }

    pub(super) fn place_asset(
        &mut self,
        ui: &egui::Ui,
        editor: &mut Editor,
        viewport: &ViewportContent<'_>,
        pointer: &Pointer,
        inside: bool,
        camera: CameraView,
    ) {
        if pointer.escape {
            self.placement_drops.clear();
        }
        self.complete_placement(editor);
        let Some(path) = editor.dragged_model.as_ref() else {
            self.placement_preview = None;
            self.placement_job = None;
            return;
        };
        if !inside
            || !pointer.focused
            || pointer.escape
            || editor.dialog.is_some()
            || egui::Popup::is_any_open(ui.ctx())
            || !(pointer.down[0] || pointer.released[0])
        {
            return;
        }
        let Some(cursor) = pointer.pos else {
            return;
        };
        let (origin, ray) = camera.ray(self.rect, cursor);
        let hit = viewport.scene.surface_distance(origin, ray, MAX_DISTANCE);
        let Some(contact) =
            placement_contact(origin, ray, hit, self.snap.then_some(self.steps.movement))
        else {
            return;
        };
        if astrae_assets::files::is_image(path) {
            if let Some(point) = project(camera.matrix(aspect(self.rect)), self.rect, contact) {
                ui.painter_at(self.rect).circle_stroke(
                    point,
                    6.,
                    Stroke::new(1.5_f32, crate::theme::FOCUS),
                );
            }
            if pointer.released[0]
                && let Some(path) = editor.dragged_model.take()
            {
                match PlacementJob::start(editor.root.clone(), path, ui.ctx().clone()) {
                    Ok(job) => {
                        self.placement_drops.push_back((contact, job));
                        editor.status = "Подготовка референса…".into();
                    }
                    Err(error) => editor.report(Err(error)),
                }
            }
            return;
        }
        if astrae_assets::authoring::native::is_source(path) {
            if let Some(point) = project(camera.matrix(aspect(self.rect)), self.rect, contact) {
                ui.painter_at(self.rect).circle_stroke(
                    point,
                    6.,
                    Stroke::new(1.5_f32, crate::theme::FOCUS),
                );
            }
            if pointer.released[0]
                && let Some(path) = editor.dragged_model.take()
            {
                let result = editor.add_scene_instance(&path, contact);
                editor.report(result);
            }
            return;
        }
        if self
            .placement_preview
            .as_ref()
            .is_none_or(|preview| preview.path != *path)
        {
            let loaded = if self
                .placement_job
                .as_ref()
                .is_none_or(|job| job.path != *path)
            {
                PlacementJob::start(editor.root.clone(), path.clone(), ui.ctx().clone()).map(
                    |job| {
                        self.placement_job = Some(job);
                        None
                    },
                )
            } else {
                self.placement_job.as_ref().unwrap().poll()
            };
            match loaded {
                Ok(Some(preview)) => {
                    self.placement_preview = Some(preview);
                    self.placement_job = None;
                }
                Ok(None) => {
                    if pointer.released[0]
                        && let Some(job) = self.placement_job.take()
                    {
                        self.placement_drops.push_back((contact, job));
                        editor.dragged_model = None;
                        editor.status = "Загрузка ресурса для размещения…".into();
                    }
                    return;
                }
                Err(error) => {
                    self.placement_job = None;
                    editor.dragged_model = None;
                    editor.report(Err(error));
                    return;
                }
            }
        }
        let preview = self.placement_preview.as_mut().unwrap();
        let position = contact - preview.anchor();
        if !bounded(position) {
            return;
        }
        preview.materials.translate(position - preview.position);
        preview.position = position;
        let painter = ui.painter_at(self.rect);
        if !pointer.released[0]
            && let Some(texture) = viewport.placement
        {
            preview.visible = true;
            painter.image(
                texture,
                self.rect,
                super::camera::uv(),
                Color32::from_white_alpha(132),
            );
        }
        preview.paint(&painter, camera, self.rect, contact);
        if pointer.released[0]
            && editor.dragged_model.take().is_some()
            && let Some(preview) = self.placement_preview.take()
        {
            let result = preview.place(editor, position);
            editor.report(result);
        }
    }
}

fn bounded(position: Vec3) -> bool {
    position.is_finite() && position.abs().max_element() <= POSITION_LIMIT
}

fn placement_contact(origin: Vec3, ray: Vec3, hit: Option<f32>, snap: Option<f32>) -> Option<Vec3> {
    let surface = hit
        .filter(|distance| (0. ..=MAX_DISTANCE).contains(distance))
        .map(|distance| origin + ray * distance)
        .filter(|&point| bounded(point));
    let floor = || {
        if ray.y.abs() <= 1e-4 {
            return None;
        }
        let distance = -origin.y / ray.y;
        (0. ..=MAX_DISTANCE)
            .contains(&distance)
            .then(|| (origin + ray * distance).with_y(0.))
            .filter(|&point| bounded(point))
    };
    let point = surface.or_else(floor).unwrap_or(origin + ray * 5.);
    if !bounded(point) {
        return None;
    }
    let Some(step) = snap else { return Some(point) };
    let snapped = (point / step).round() * step;
    let offset = snapped - origin;
    Some(
        if bounded(snapped)
            && offset.dot(ray) >= 0.
            && offset.length_squared() <= MAX_DISTANCE * MAX_DISTANCE
        {
            snapped
        } else {
            point
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_prefers_the_surface_and_snaps_on_a_quarter_metre_grid() {
        let origin = Vec3::new(1.12, 10., -0.37);
        let surface = placement_contact(origin, -Vec3::Y, Some(2.6), Some(0.25));
        assert_eq!(surface, Some(Vec3::new(1., 7.5, -0.25)));
        assert_eq!(
            placement_contact(origin, -Vec3::Y, Some(2.6), Some(0.5)),
            Some(Vec3::new(1., 7.5, -0.5))
        );
        let floor = placement_contact(origin, -Vec3::Y, None, None);
        assert_eq!(floor, Some(Vec3::new(origin.x, 0., origin.z)));
        let near_origin = Vec3::new(0.1, 1., 0.);
        assert_eq!(
            placement_contact(near_origin, Vec3::X, Some(0.01), Some(0.25)),
            Some(near_origin + Vec3::X * 0.01)
        );
    }

    #[test]
    #[ignore = "requires a graphics device"]
    fn placement_renders_model_over_an_alpha_clear() {
        use astrae_render::{Capture, platform_instance};
        let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("art/starter");
        let mut model = PlacementPreview::load(&root, "superhero_male.glb".into()).unwrap();
        let size = [128, 128];
        let target = Capture::new(&gpu, size[0], size[1]);
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(128.));
        let scene = PreviewScene::default();
        let mut render = |offset: Vec3| {
            model.materials.translate(offset);
            let mut encoder = gpu.encoder();
            model
                .encode(
                    &gpu,
                    &mut encoder,
                    &target.view,
                    size,
                    Capture::FORMAT,
                    CameraView::default(),
                    rect,
                    &scene,
                )
                .unwrap();
            target.copy(&mut encoder);
            let submission = gpu.queue.submit([encoder.finish()]);
            gpu.wait(Some(submission)).unwrap();
            target.rgba(&gpu).unwrap()
        };
        let original = render(Vec3::ZERO);
        assert!(original.chunks_exact(4).any(|pixel| pixel[3] == 0));
        assert!(
            original
                .chunks_exact(4)
                .any(|pixel| pixel[3] > 0 && pixel[..3] != [0; 3])
        );
        assert_ne!(render(Vec3::X), original);
    }
}
