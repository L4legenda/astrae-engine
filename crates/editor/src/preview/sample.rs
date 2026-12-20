//! Interactive material thumbnail. Requests come only from visible inspector
//! rows and reuse the last rendered image until a parameter or pose changes.
use super::*;
use astrae_assets::{
    materials::{Material3d, SurfaceSample},
    model::{ModelMesh, ModelMeshId, ModelVertex},
};
use astrae_render::{Light, PbrFrame, PbrObject, PbrRenderer, PostProcess, Tonemap};
use egui::{Color32, Id, Pos2, Sense, Stroke, StrokeKind, Ui};
use glam::{Mat4, Vec3};

const SIZE: u32 = 192;

#[derive(Clone, Copy, Default, PartialEq)]
struct Pose {
    shape: u8,
    yaw: f32,
    pitch: f32,
}

#[derive(Clone, PartialEq, Default)]
struct Request {
    node: u64,
    surface: usize,
    material: Material3d,
    pose: Pose,
}

fn output_key() -> Id {
    Id::unique("material-sample-output")
}
fn request_key() -> Id {
    Id::unique("material-sample-request")
}

pub(crate) fn show(ui: &Ui, rect: Rect, node: u64, surface: usize, mat: &Material3d) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let id = ui.scope_id().with("material-sample");
    let mut pose = ui.data(|d| d.get_temp::<Pose>(id)).unwrap_or_default();
    let response = ui.interact(rect, id, Sense::click_and_drag());
    crate::mcp::inspect::response(ui, "material.preview", "button", &response);
    if response.double_clicked() {
        pose = Pose::default();
    } else if response.clicked() {
        pose.shape = (pose.shape + 1) % 3;
    }
    if response.dragged() {
        let delta = response.drag_delta();
        pose.yaw += delta.x * 0.025;
        pose.pitch = (pose.pitch + delta.y * 0.025).clamp(-1.5, 1.5);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, "Форма предпросмотра материала")
    });
    let edge = if response.has_focus() || response.hovered() {
        crate::theme::FOCUS
    } else {
        crate::theme::EDGE
    };
    let response = response.on_hover_cursor(egui::CursorIcon::Grab);
    response.on_hover_text(
        "Нажмите для смены формы. Потяните, чтобы повернуть.\nДвойное нажатие вернёт сферу.",
    );
    ui.data_mut(|d| {
        d.insert_temp(id, pose);
        d.insert_temp(
            request_key(),
            Request {
                node,
                surface,
                material: mat.clone(),
                pose,
            },
        );
    });
    ui.painter().rect_filled(rect, 7., crate::theme::CHROME);
    if let Some(texture) = ui.data(|d| d.get_temp::<TextureId>(output_key())) {
        ui.painter().add(
            egui::epaint::RectShape::filled(rect, 7., Color32::WHITE)
                .with_texture(texture, Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.))),
        );
    } else {
        let [r, g, b] = mat.albedo.map(egui::ecolor::gamma_u8_from_linear_f32);
        ui.painter()
            .rect_filled(rect.shrink(6.), 6., Color32::from_rgb(r, g, b));
    }
    ui.painter()
        .rect_stroke(rect, 7., Stroke::new(1., edge), StrokeKind::Inside);
}

pub(super) struct MaterialImage {
    target: wgpu::TextureView,
    texture: TextureId,
    renderer: Option<PbrRenderer>,
    sample: SurfaceSample,
    shapes: Option<(u64, [ModelMeshId; 3])>,
    last: Option<(u64, Request)>,
}

impl MaterialImage {
    pub fn new(gpu: &Gpu, ui: &mut egui_wgpu::Renderer) -> Self {
        let (target, display) = texture(gpu, [SIZE; 2]);
        Self {
            target,
            texture: ui.register_native_texture(&gpu.device, &display, wgpu::FilterMode::Linear),
            renderer: None,
            sample: SurfaceSample::default(),
            shapes: None,
            last: None,
        }
    }
}

impl Preview {
    pub fn begin_material(&self, ctx: &egui::Context) {
        ctx.data_mut(|d| {
            d.remove::<Request>(request_key());
            d.insert_temp(output_key(), self.material_image.texture);
        });
    }

    pub fn encode_material(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        scene: &PreviewScene,
        root: &std::path::Path,
        ctx: &egui::Context,
    ) -> Result<()> {
        let Some(request) = ctx.data_mut(|d| d.remove_temp::<Request>(request_key())) else {
            return Ok(());
        };
        let image = &mut self.material_image;
        if !request.material.animated()
            && image
                .last
                .as_ref()
                .is_some_and(|(revision, last)| *revision == scene.revision && *last == request)
        {
            return Ok(());
        }
        let (original, active) = scene.sample_sources(request.node, request.surface);
        let material = image
            .sample
            .sync(&scene.assets, root, &request.material, original, active);
        let assets = &mut image.sample.assets;
        if image.shapes.is_none_or(|(id, _)| id != assets.pbr_id()) {
            image.shapes = Some((
                assets.pbr_id(),
                [sphere(), box_mesh(false), box_mesh(true)].map(|mesh| assets.add_model_mesh(mesh)),
            ));
        }
        let pose = request.pose;
        let mesh = image.shapes.unwrap().1[pose.shape as usize];
        let transform = Mat4::from_rotation_x(pose.pitch + if pose.shape == 1 { 0.42 } else { 0. })
            * Mat4::from_rotation_y(pose.yaw + if pose.shape == 1 { -0.55 } else { 0. });
        let objects = [PbrObject::new(mesh, material, transform)];
        let eye = Vec3::Z * 3.5;
        let lights = [Light::directional(
            Vec3::new(0.45, -0.8, -0.6).normalize(),
            Vec3::ONE,
            1.6,
        )];
        let frame = PbrFrame {
            view_projection: Mat4::perspective_rh(0.68, 1., 0.01, 100.)
                * Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y),
            camera_position: eye,
            ambient: [0.12; 3],
            clear: wgpu::Color {
                r: 0.009,
                g: 0.011,
                b: 0.016,
                a: 1.,
            },
            lights: &lights,
            objects: &objects,
            viewport: [SIZE as f32; 2],
            clip_plane: [0., 0., 0., 1.],
            time: scene
                .materials_main
                .material_time()
                .unwrap_or_else(|| ctx.input(|i| i.time as f32)),
            post: PostProcess {
                tonemap: Tonemap::AgX,
                ..Default::default()
            },
            environment: [1., 0.],
        };
        if image.renderer.is_none() {
            let mut renderer = PbrRenderer::new(gpu, FORMAT, SIZE, SIZE);
            let studio = std::sync::Arc::new(astrae_render::hdri::preview_studio()?);
            renderer.use_environment_maps(gpu, Some(&studio));
            image.renderer = Some(renderer);
        }
        image.renderer.as_mut().unwrap().render_into(
            gpu,
            assets,
            encoder,
            &image.target,
            &frame,
        )?;
        image.last = Some((scene.revision, request));
        Ok(())
    }
}

fn vertex(pos: Vec3, normal: Vec3, u: f32, v: f32) -> ModelVertex {
    ModelVertex {
        position: pos.into(),
        normal: normal.into(),
        uv: [u, v],
        color: [1.; 4],
        ..Default::default()
    }
}

fn sphere() -> ModelMesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for j in 0..=32 {
        let v = j as f32 / 32.;
        let (r, y) = (v * std::f32::consts::PI).sin_cos();
        for i in 0..=64 {
            let u = i as f32 / 64.;
            let (x, z) = ((u - 0.5) * std::f32::consts::TAU).sin_cos();
            let n = Vec3::new(r * x, y, r * z);
            vertices.push(vertex(n, n, u, v));
            if j < 32 && i < 64 {
                let a = j * 65 + i;
                indices.extend([a, a + 65, a + 1, a + 1, a + 65, a + 66]);
            }
        }
    }
    ModelMesh {
        vertices,
        indices,
        radius: 1.,
        morph_targets: vec![],
        default_weights: vec![],
    }
}

fn box_mesh(plane: bool) -> ModelMesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for n in [
        Vec3::Z,
        Vec3::X,
        Vec3::NEG_X,
        Vec3::NEG_Z,
        Vec3::Y,
        Vec3::NEG_Y,
    ] {
        let x = if n.y != 0. { Vec3::X } else { Vec3::Y.cross(n) };
        let y = n.cross(x);
        let start = vertices.len() as u32;
        for (u, v) in [(0., 0.), (0., 1.), (1., 1.), (1., 0.)] {
            let offset = x * (u * 2. - 1.) + y * (1. - v * 2.);
            let p = if plane {
                offset * 0.95
            } else {
                (n + offset) * 0.60
            };
            vertices.push(vertex(p, n, u, v));
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| i + start));
        if plane {
            break;
        }
    }
    ModelMesh {
        vertices,
        indices,
        radius: 1.5,
        morph_targets: vec![],
        default_weights: vec![],
    }
}
