use std::{collections::HashMap, path::Path};

use anyhow::Result;
use astrae_assets::{
    Assets, Camera, DirectionalLight, Material,
    authoring::{Document, Node, resolve_asset},
};
use astrae_render::{EditorShading, Frame, Gpu, RenderObject, Renderer};
use egui::{Color32, Pos2, Rect, Stroke, TextureId, Vec2, pos2};
use glam::{Mat4, Vec3, Vec4};

use crate::{
    editor::{Editor, Tab},
    effects::Backdrop,
    navigation::{
        self, ASPECT, CameraView, FocusFlight, Navigation, Navigator, Pointer, SceneInput, aspect,
    },
    selection::Target,
    selection_outline, theme,
    transform::{Gizmo, TransformDrag, distance_segment},
    transform_panel::TransformPanel,
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Move,
    Rotate,
    Scale,
}

struct RenderNode {
    id: u64,
    model: Mat4,
    mesh: astrae_assets::MeshId,
}

pub struct Preview {
    size: [u32; 2],
    renderer: Renderer,
    backdrop: Backdrop,
    frame: Frame,
    assets: Assets,
    materials: HashMap<[u32; 3], astrae_assets::MaterialId>,
    nodes: Vec<RenderNode>,
    node_meshes: HashMap<u64, astrae_assets::MeshId>,
    poses: HashMap<u64, (Mat4, bool)>,
    children: HashMap<u64, Vec<u64>>,
    pub error: Option<String>,
    last: Option<Vec<Node>>,
    bounds: HashMap<astrae_assets::MeshId, (Vec3, Vec3)>,
    revision: u64,
    camera_image: Option<CameraImage>,
    render_view: wgpu::TextureView,
    pub texture: TextureId,
}

impl Preview {
    pub fn new(gpu: &Gpu, ui: &mut egui_wgpu::Renderer) -> Self {
        let (render_view, display) = texture(gpu, [1, 1]);
        let texture = ui.register_native_texture(&gpu.device, &display, wgpu::FilterMode::Linear);
        Self {
            size: [1, 1],
            renderer: Renderer::new_editor(gpu, FORMAT, 1, 1),
            backdrop: Backdrop::new(&gpu.device, FORMAT),
            assets: Assets::default(),
            materials: HashMap::new(),
            nodes: Vec::new(),
            node_meshes: HashMap::new(),
            poses: HashMap::new(),
            children: HashMap::new(),
            last: None,
            bounds: HashMap::new(),
            revision: 0,
            camera_image: None,
            render_view,
            texture,
            error: None,
            frame: Frame {
                view_projection: Mat4::IDENTITY,
                light_direction: -Vec3::Y,
                light_color: Vec3::ONE,
                objects: Vec::new(),
            },
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, ui: &mut egui_wgpu::Renderer, rect: Rect, pixels: f32) {
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let size = [
            (rect.width() * pixels).round() as u32,
            (rect.height() * pixels).round() as u32,
        ]
        .map(|size| size.clamp(1, limit));
        if self.size == size {
            return;
        }
        self.size = size;
        let (render_view, display) = texture(gpu, size);
        self.render_view = render_view;
        ui.update_egui_texture_from_wgpu_texture(
            &gpu.device,
            &display,
            wgpu::FilterMode::Linear,
            self.texture,
        );
        self.renderer.resize(gpu, size[0], size[1]);
    }

    pub fn sync(&mut self, gpu: &Gpu, doc: &Document, root: &Path, reload: bool) -> Result<()> {
        let DirectionalLight { direction, color } = doc.light;
        self.frame.light_direction = Vec3::from_array(direction).normalize_or_zero();
        self.frame.light_color = color.into();
        if !reload && self.last.as_deref() == Some(doc.nodes.as_slice()) {
            return Ok(());
        }
        if reload {
            if let Some(image) = &mut self.camera_image {
                image.renderer = Renderer::new_editor(gpu, FORMAT, 640, 360);
                image.geometry_revision = None;
            }
            self.renderer = Renderer::new_editor(gpu, FORMAT, self.size[0], self.size[1]);
            self.assets = Assets::default();
            self.materials.clear();
            self.bounds.clear();
        }
        let poses = doc.world_poses()?;
        self.nodes.clear();
        self.node_meshes.clear();
        self.frame.objects.clear();
        let mut errors = Vec::new();
        for node in &doc.nodes {
            let (model, visible) = poses[&node.id];
            let Some(path) = node.mesh.as_ref().filter(|_| visible) else {
                continue;
            };
            let mesh = match resolve_asset(root, path).and_then(|path| self.assets.load_mesh(&path))
            {
                Ok(mesh) => mesh,
                Err(error) => {
                    errors.push(format!("{}: {error:#}", node.name));
                    continue;
                }
            };
            self.bounds.entry(mesh).or_insert_with(|| {
                self.assets.mesh(mesh).vertices.iter().fold(
                    (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                    |(min, max), vertex| {
                        let position = Vec3::from_array(vertex.position);
                        (min.min(position), max.max(position))
                    },
                )
            });
            let material = *self
                .materials
                .entry(node.color.map(f32::to_bits))
                .or_insert_with(|| {
                    self.assets.add_material(Material {
                        version: 1,
                        base_color: node.color,
                    })
                });
            let radius = self.assets.mesh(mesh).radius
                * model
                    .x_axis
                    .truncate()
                    .length()
                    .max(model.y_axis.truncate().length())
                    .max(model.z_axis.truncate().length());
            self.node_meshes.insert(node.id, mesh);
            self.nodes.push(RenderNode {
                id: node.id,
                model,
                mesh,
            });
            self.frame
                .objects
                .push(RenderObject::new(mesh, material, model, radius));
        }
        self.renderer
            .upload_static(gpu, &self.assets, &self.frame)?;
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
        self.poses = poses;
        self.children = selection_outline::children(&doc.nodes);
        self.last = Some(doc.nodes.clone());
        self.revision += 1;
        Ok(())
    }

    pub fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        view: &View,
    ) -> Result<()> {
        let camera = view.camera();
        let matrix = camera.matrix(aspect(view.rect));
        self.frame.view_projection = matrix;
        self.renderer.prepare_static(gpu, &self.frame)?;
        if view.shading == EditorShading::Wire {
            self.renderer
                .prepare_wire_edges(gpu, &self.assets, &self.frame);
        }
        self.renderer
            .encode_editor(encoder, &self.render_view, view.shading);
        self.backdrop.encode(
            &gpu.queue,
            encoder,
            &self.render_view,
            matrix,
            camera.eye(),
            view.grid && !view.piloting(),
        );
        Ok(())
    }

    fn pick(&self, origin: Vec3, ray: Vec3) -> Option<u64> {
        let mut best = f32::INFINITY;
        let mut selected = None;
        for node in &self.nodes {
            let inverse = node.model.inverse();
            let start = inverse.transform_point3(origin);
            let dir = inverse.transform_vector3(ray);
            if !ray_bounds(start, dir, self.bounds[&node.mesh], best) {
                continue;
            }
            let mesh = self.assets.mesh(node.mesh);
            for triangle in mesh.indices.chunks_exact(3) {
                let position =
                    |index: u32| Vec3::from_array(mesh.vertices[index as usize].position);
                let a = position(triangle[0]);
                let ab = position(triangle[1]) - a;
                let ac = position(triangle[2]) - a;
                let p = dir.cross(ac);
                let det = ab.dot(p);
                if det.abs() < 1e-8 {
                    continue;
                }
                let s = start - a;
                let u = s.dot(p) / det;
                let q = s.cross(ab);
                let v = dir.dot(q) / det;
                let t = ac.dot(q) / det;
                if u >= 0. && v >= 0. && u + v <= 1. && t >= 0. && t < best {
                    selected = Some(node.id);
                    best = t;
                }
            }
        }
        selected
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

use std::ops::Range;

struct CameraImage {
    renderer: Renderer,
    backdrop: Backdrop,
    target: wgpu::TextureView,
    pub texture: TextureId,
    frame: Frame,
    geometry_revision: Option<u64>,
    last: Option<(Camera, DirectionalLight, u64)>,
}

impl CameraImage {
    fn new(gpu: &Gpu, ui: &mut egui_wgpu::Renderer) -> Self {
        let size = [640, 360];
        let (target, display) = texture(gpu, size);
        Self {
            renderer: Renderer::new_editor(gpu, FORMAT, size[0], size[1]),
            backdrop: Backdrop::new(&gpu.device, FORMAT),
            target,
            texture: ui.register_native_texture(&gpu.device, &display, wgpu::FilterMode::Linear),
            frame: Frame {
                view_projection: Mat4::IDENTITY,
                light_direction: Vec3::ZERO,
                light_color: Vec3::ONE,
                objects: Vec::new(),
            },
            geometry_revision: None,
            last: None,
        }
    }
}

impl Preview {
    pub fn init_camera_image(&mut self, gpu: &Gpu, ui: &mut egui_wgpu::Renderer) {
        self.camera_image
            .get_or_insert_with(|| CameraImage::new(gpu, ui));
    }

    pub fn encode_camera(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        camera: Camera,
        light: DirectionalLight,
    ) -> Result<()> {
        let Some(image) = self.camera_image.as_mut() else {
            return Ok(());
        };
        if image.last == Some((camera, light, self.revision)) {
            return Ok(());
        }
        if image.geometry_revision != Some(self.revision) {
            image
                .renderer
                .upload_static(gpu, &self.assets, &self.frame)?;
            image.geometry_revision = Some(self.revision);
        }
        let view = CameraView::from_camera(camera, 3.);
        image.frame.view_projection = view.matrix(ASPECT);
        image.frame.light_direction = self.frame.light_direction;
        image.frame.light_color = self.frame.light_color;
        image.renderer.prepare_static(gpu, &image.frame)?;
        image
            .renderer
            .encode_editor(encoder, &image.target, EditorShading::Lit);
        image.backdrop.encode(
            &gpu.queue,
            encoder,
            &image.target,
            image.frame.view_projection,
            view.eye(),
            false,
        );
        image.last = Some((camera, light, self.revision));
        Ok(())
    }

    fn paint_selection(&self, painter: &egui::Painter, tab: &Tab, camera: CameraView, rect: Rect) {
        if tab.selection.ids().next().is_none() {
            return;
        }
        let mesh_bounds = |id| {
            self.node_meshes
                .get(&id)
                .and_then(|mesh| self.bounds.get(mesh).copied())
        };
        if self.last.as_deref() == Some(tab.document.nodes.as_slice()) {
            selection_outline::paint(
                painter,
                rect,
                camera,
                &tab.selection,
                &self.poses,
                &self.children,
                mesh_bounds,
            );
        } else if let Ok(poses) = tab.document.world_poses() {
            let children = selection_outline::children(&tab.document.nodes);
            selection_outline::paint(
                painter,
                rect,
                camera,
                &tab.selection,
                &poses,
                &children,
                mesh_bounds,
            );
        }
    }

    fn pick_box(&self, matrix: Mat4, viewport: Rect, selection: Rect) -> Vec<Target> {
        self.nodes
            .iter()
            .filter(|node| {
                projected_bounds(matrix * node.model, viewport, self.bounds[&node.mesh])
                    .is_some_and(|bounds| bounds.intersects(selection))
            })
            .map(|node| Target::Node(node.id))
            .collect()
    }
}

struct Pilot {
    tab: u64,
    camera: CameraView,
    before: Option<Document>,
}

pub struct View {
    pub rect: Rect,
    pub tool: Tool,
    pub grid: bool,
    pub shading: EditorShading,
    pub local_space: bool,
    pub snap: bool,
    free: CameraView,
    pilot: Option<Pilot>,
    toggle_pilot_next_frame: bool,
    navigation: Option<Navigation>,
    navigator: Navigator,
    drag: Option<(u64, TransformDrag)>,
    marquee: Option<Pos2>,
    focus_flight: Option<FocusFlight>,
    panel: TransformPanel,
    pub camera_card_visible: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            rect: Rect::NOTHING,
            tool: Tool::Select,
            grid: true,
            shading: EditorShading::Lit,
            local_space: false,
            snap: false,
            free: CameraView::default(),
            pilot: None,
            toggle_pilot_next_frame: false,
            navigation: None,
            navigator: Navigator::default(),
            drag: None,
            marquee: None,
            focus_flight: None,
            panel: TransformPanel::default(),
            camera_card_visible: false,
        }
    }
}

impl View {
    pub fn model_view() -> Self {
        let mut view = Self {
            grid: false,
            ..Self::default()
        };
        view.free.pivot = Vec3::ZERO;
        view.free.distance = 3.;
        view
    }

    pub fn clear_interaction(&mut self, editor: &mut Editor) {
        self.toggle_pilot_next_frame = false;
        self.finish_editing(editor);
        self.stop_pilot(editor);
        self.camera_card_visible = false;
    }

    pub fn finish_editing(&mut self, editor: &mut Editor) {
        self.panel.finish(editor);
        self.cancel_gesture(editor);
    }

    pub fn cancel_gesture(&mut self, editor: &mut Editor) {
        if let Some((id, drag)) = self.drag.take()
            && let Some(tab) = editor.tabs.iter_mut().find(|tab| tab.id == id)
        {
            tab.document = drag.before;
        }
        self.marquee = None;
        self.navigator.cancel();
        self.focus_flight = None;
        self.finish_navigation(editor);
    }

    pub fn interacting(&self) -> bool {
        self.navigation.is_some() || self.drag.is_some() || self.marquee.is_some()
    }

    fn finish_navigation(&mut self, editor: &mut Editor) {
        self.navigation = None;
        self.commit_pilot(editor);
    }

    fn commit_pilot(&mut self, editor: &mut Editor) {
        if let Some(pilot) = &mut self.pilot
            && let Some(before) = pilot.before.take()
            && let Some(tab) = editor.tabs.iter_mut().find(|tab| tab.id == pilot.tab)
        {
            tab.checkpoint(before);
        }
    }

    pub fn piloting(&self) -> bool {
        self.pilot.is_some()
    }

    pub fn toggle_pilot(&mut self, editor: &mut Editor) {
        if self.piloting() {
            self.stop_pilot(editor);
        } else if editor
            .active_scene()
            .is_some_and(|tab| tab.selection.active() == Some(Target::Camera))
        {
            self.cancel_gesture(editor);
            let tab = editor.tab();
            self.pilot = Some(Pilot {
                tab: tab.id,
                camera: CameraView::from_camera(tab.document.camera, 3.),
                before: None,
            });
        }
    }

    pub fn stop_pilot(&mut self, editor: &mut Editor) {
        if self.pilot.is_some() {
            self.finish_navigation(editor);
            self.pilot = None;
        }
    }

    pub fn camera(&self) -> CameraView {
        self.pilot.as_ref().map_or(self.free, |pilot| pilot.camera)
    }

    pub fn camera_from_view(&mut self, editor: &mut Editor) {
        let tab = editor.tab();
        let before = tab.document.clone();
        self.free.write_pose(&mut tab.document.camera);
        tab.checkpoint(before);
    }

    pub fn placement(&self) -> Vec3 {
        self.camera().pivot
    }

    pub fn toggle_panel(&mut self) {
        self.panel.open = !self.panel.open;
    }

    pub fn focus_on_selection(&mut self, tab: &Tab) {
        if !self.piloting() {
            self.focus_flight = Some(FocusFlight::new(self.free, tab));
        }
    }

    fn track_camera(&mut self, editor: &mut Editor) {
        if let Some(pilot) = &mut self.pilot {
            let tab = editor.tab();
            pilot.before.get_or_insert_with(|| tab.document.clone());
            pilot.camera.write_pose(&mut tab.document.camera);
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        preview: &Preview,
        drawer: Option<Rect>,
        keys: &SceneInput,
        resizing: bool,
    ) {
        let (outer, response) = ui.allocate_exact_size(
            ui.available_size().max(Vec2::splat(1.)),
            egui::Sense::click_and_drag(),
        );
        let model = editor.active_tab().is_some_and(|tab| tab.is_model);
        let tab_id = editor.tab().id;
        if std::mem::take(&mut self.toggle_pilot_next_frame) {
            self.toggle_pilot(editor);
        }
        if self.panel.switching_tab(tab_id) {
            self.panel.finish(editor);
        }
        if self.pilot.as_ref().is_some_and(|pilot| {
            pilot.tab != tab_id || editor.tab().selection.active() != Some(Target::Camera)
        }) {
            self.stop_pilot(editor);
        }
        if self.drag.as_ref().is_some_and(|(id, _)| *id != tab_id) {
            self.cancel_gesture(editor);
        }
        let pointer = Pointer::read(ui);
        let overlay_enabled = pointer.focused
            && !resizing
            && editor.dialog.is_none()
            && !egui::Popup::is_any_open(ui.ctx())
            && editor.dragged_model.is_none();
        let enabled = overlay_enabled && !ui.ctx().text_edit_focused();
        if !enabled || pointer.escape {
            self.cancel_gesture(editor);
        }
        if pointer.escape && !model {
            self.stop_pilot(editor);
        }
        if let Some(pilot) = &mut self.pilot
            && pilot.before.is_none()
            && self.navigation.is_none()
        {
            pilot.camera =
                CameraView::from_camera(editor.tab().document.camera, pilot.camera.distance);
        }

        self.rect = if self.piloting() {
            navigation::camera_rect(outer)
        } else {
            outer
        };
        let panel_available = !model
            && editor.dialog.is_none()
            && !self.piloting()
            && matches!(
                editor.tab().selection.active(),
                Some(Target::Camera | Target::Node(_))
            );
        let panel_bottom = drawer.map_or(outer.bottom(), |rect| rect.top());
        let panel = self.panel.layout(ui, outer, panel_bottom, panel_available);
        let navigator = Navigator::rect(outer, panel.shift);
        let card = (!model
            && !self.piloting()
            && editor.tab().selection.active() == Some(Target::Camera)
            && outer.width() >= 330.
            && outer.height() >= 270.)
            .then(|| camera_card_rect(outer, drawer));
        let pilot_button = self.piloting().then(|| {
            Rect::from_min_size(
                outer.left_top() + egui::vec2(12., 12.),
                egui::vec2(176., 29.),
            )
        });
        let shading = shading_rect(outer);
        let excluded = |pos| {
            drawer.is_some_and(|rect| rect.contains(pos))
                || card.is_some_and(|rect| rect.contains(pos))
                || panel.contains(pos)
                || shading.contains(pos)
                || pilot_button.is_some_and(|rect| rect.contains(pos))
        };
        let layer_contains = |pos| {
            ui.ctx()
                .layer_id_at(pos)
                .is_none_or(|layer| layer == response.layer_id)
        };
        let inside = pointer.pos.is_some_and(|pos| {
            self.rect.contains(pos)
                && !excluded(pos)
                && layer_contains(pos)
                && (self.piloting() || model || !navigator.contains(pos))
        });
        let can_start = enabled && inside && !pointer.escape;
        let can_orient = enabled && !model && !self.piloting() && !self.interacting();
        let over_navigator = pointer
            .pos
            .is_some_and(|pos| navigator.contains(pos) && !excluded(pos) && layer_contains(pos));
        if self.navigator.update(
            &mut self.free,
            navigator,
            &pointer,
            can_orient,
            over_navigator,
        ) {
            self.focus_flight = None;
        }

        if self.navigation.is_some_and(|mode| !mode.held(&pointer)) {
            self.finish_navigation(editor);
        }
        if can_start
            && self.drag.is_none()
            && self.marquee.is_none()
            && self.navigation.is_none()
            && !pointer.modifiers.ctrl
        {
            self.navigation = if model && pointer.pressed[1] {
                Some(Navigation::ModelOrbit)
            } else {
                Navigation::start(&pointer)
            };
        }
        let mut camera = self.camera();
        let can_zoom =
            can_start && self.drag.is_none() && self.marquee.is_none() && !pointer.modifiers.ctrl;
        if (can_start && pointer.pressed[0])
            || self.navigation.is_some()
            || (can_zoom && pointer.wheel != 0.)
        {
            self.focus_flight = None;
        }
        let moved = self.navigation.is_some_and(|mode| {
            mode.advance(&mut camera, &pointer, keys, ui.ctx().pixels_per_point())
        });
        let zoomed =
            can_zoom && pointer.wheel != 0. && navigation::zoom(&mut camera, pointer.wheel);
        if moved || zoomed {
            if let Some(pilot) = &mut self.pilot {
                pilot.camera = camera;
                self.track_camera(editor);
                if self.navigation.is_none() {
                    self.commit_pilot(editor);
                }
            } else {
                self.free = camera;
            }
        }
        if let Some(flight) = &mut self.focus_flight
            && flight.advance(&mut self.free, editor.tab(), pointer.dt)
        {
            self.focus_flight = None;
        }

        let camera = self.camera();
        let matrix = camera.matrix(aspect(self.rect));
        if self.piloting() {
            ui.painter_at(outer).rect_filled(outer, 0., Color32::BLACK);
        }
        let painter = ui.painter_at(self.rect);
        painter.image(preview.texture, self.rect, uv(), Color32::WHITE);
        if model {
            return;
        }

        let rect = self.rect;
        if !self.piloting() {
            let mut gizmo = Gizmo::new(editor.tab(), camera, rect, self.tool, self.local_space);
            let mut hot = if can_start && self.navigation.is_none() {
                pointer.pos.and_then(|pos| gizmo.as_ref()?.hit(pos))
            } else {
                None
            };
            if can_start
                && self.navigation.is_none()
                && !pointer.modifiers.alt
                && pointer.pressed[0]
                && let Some(pos) = pointer.pos
            {
                if self.tool == Tool::Select {
                    self.marquee = Some(pos);
                } else if let (Some(handle), Some(gizmo)) = (hot, gizmo.take())
                    && let Some(drag) = TransformDrag::new(editor.tab(), gizmo, handle, pos)
                {
                    self.drag = Some((tab_id, drag));
                }
            }
            if let Some((_, drag)) = &self.drag {
                hot = Some(drag.handle);
                if let Some(pos) = pointer.pos {
                    drag.apply(&mut editor.tab().document, pos, self.snap);
                }
                if (pointer.released[0] || !pointer.down[0])
                    && let Some((_, drag)) = self.drag.take()
                {
                    editor.tab().checkpoint(drag.before);
                }
                gizmo = Gizmo::new(editor.tab(), camera, rect, self.tool, self.local_space);
            }
            let marker = editor
                .tab()
                .camera_visible
                .then(|| CameraMarker::new(editor.tab().document.camera, matrix, rect))
                .flatten();
            if let Some(start) = self.marquee
                && let Some(cursor) = pointer.pos
            {
                let allowed = Rect::from_min_max(
                    rect.min,
                    pos2(rect.right(), panel_bottom.clamp(rect.top(), rect.bottom())),
                );
                let end = cursor.clamp(allowed.min, allowed.max);
                let area = Rect::from_two_pos(start, end).intersect(allowed);
                let boxed = start.distance(end) >= 4.;
                if pointer.released[0] {
                    if boxed {
                        let mut hits = preview.pick_box(matrix, rect, area);
                        if marker
                            .as_ref()
                            .is_some_and(|marker| marker.bounds().intersects(area))
                        {
                            hits.push(Target::Camera);
                        }
                        editor
                            .tab()
                            .select_in_viewport(hits, pointer.modifiers, false);
                    } else if inside {
                        let hit = if marker.as_ref().is_some_and(|marker| marker.hit(cursor)) {
                            Some(Target::Camera)
                        } else {
                            let (origin, ray) = camera.ray(rect, cursor);
                            preview.pick(origin, ray).map(Target::Node)
                        };
                        editor
                            .tab()
                            .select_in_viewport(hit, pointer.modifiers, true);
                    }
                    self.marquee = None;
                } else if boxed {
                    painter.rect(
                        area,
                        1.,
                        Color32::from_rgba_unmultiplied(15, 184, 255, 26),
                        Stroke::new(1.5_f32, Color32::from_rgb(46, 212, 255)),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            if !pointer.down[0] {
                self.marquee = None;
            }
            if let Some(marker) = marker {
                marker.paint(&painter, editor.tab().selection.contains(Target::Camera));
            }
            preview.paint_selection(&painter, editor.tab(), camera, rect);
            if let Some(gizmo) = gizmo {
                gizmo.paint(&painter, hot);
            }
            if pointer.released[0]
                && pointer.focused
                && !resizing
                && inside
                && editor.dialog.is_none()
                && !egui::Popup::is_any_open(ui.ctx())
                && let Some(cursor) = pointer.pos
                && let Some(path) = editor.dragged_model.take()
            {
                let (start, ray) = camera.ray(rect, cursor);
                let distance = -start.y / ray.y;
                let point = if ray.y.abs() > 0.02 && (0.0..1000.).contains(&distance) {
                    start + ray * distance
                } else {
                    camera.pivot
                };
                let result = editor.add_model(path, point);
                editor.report(result);
            }
            self.navigator.paint(
                &painter,
                camera,
                navigator,
                pointer.pos.filter(|_| over_navigator),
            );
            self.badge(&painter, outer, camera);
            let mut local = self.local_space;
            ui.add_enabled_ui(overlay_enabled, |ui| {
                self.panel.show(ui, panel, editor.tab(), &mut local)
            });
            self.local_space = local;
        }
        self.camera_card_visible =
            card.is_some_and(|card| drawer.is_none_or(|drawer| !drawer.contains_rect(card)));
        if let Some(card) = card
            && self.camera_card_visible
            && ui
                .add_enabled_ui(overlay_enabled, |ui| {
                    paint_camera_card(
                        ui,
                        card,
                        preview.camera_image.as_ref().map(|image| image.texture),
                    )
                })
                .inner
        {
            self.toggle_pilot_next_frame = true;
        }
        if let Some(button) = pilot_button
            && ui
                .add_enabled_ui(overlay_enabled, |ui| {
                    overlay_button(ui, button, "exit_pilot", "Выйти из камеры · Esc")
                })
                .inner
        {
            self.toggle_pilot_next_frame = true;
        }
        if let Some(error) = &preview.error {
            painter.text(
                rect.left_bottom() + egui::vec2(12., -12.),
                egui::Align2::LEFT_BOTTOM,
                error,
                egui::FontId::proportional(12.),
                theme::ERROR,
            );
        }
    }

    fn badge(&self, painter: &egui::Painter, outer: Rect, camera: CameraView) {
        let projection = if camera.orthographic() {
            "Ортографический вид"
        } else {
            "Перспектива"
        };
        let shading = match self.shading {
            EditorShading::Lit => "Свет сцены",
            EditorShading::Wire => "Каркас",
            EditorShading::Solid => "Сплошной",
            EditorShading::Material => "Материал",
        };
        let label = format!("{projection} · {shading}");
        let galley = painter.layout_no_wrap(label, egui::FontId::proportional(12.), theme::TEXT);
        let rect = Rect::from_min_size(
            outer.left_top() + egui::vec2(12., 12.),
            egui::vec2(galley.size().x + 24., 27.),
        );
        painter.rect(
            rect,
            8.,
            theme::PANEL.gamma_multiply(0.84),
            Stroke::new(1.0_f32, theme::EDGE),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.center() - galley.size() / 2., galley, theme::TEXT);
    }
}

pub fn shading_rect(outer: Rect) -> Rect {
    Rect::from_min_size(
        outer.right_top() + egui::vec2(-143., 12.),
        egui::vec2(138., 34.),
    )
}

fn camera_card_rect(outer: Rect, drawer: Option<Rect>) -> Rect {
    let bottom = drawer
        .map_or(outer.bottom(), |drawer| drawer.top())
        .min(outer.bottom());
    Rect::from_min_size(
        pos2(outer.right() - 320., bottom - 256.),
        Vec2::new(306., 242.),
    )
    .translate(egui::vec2(
        0.,
        (outer.top() + 12. - (bottom - 256.)).max(0.),
    ))
}

fn paint_camera_card(ui: &mut egui::Ui, rect: Rect, image: Option<TextureId>) -> bool {
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        9.,
        theme::PANEL,
        Stroke::new(1.0_f32, theme::EDGE),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.min + egui::vec2(9., 9.),
        egui::Align2::LEFT_TOP,
        "Главная камера",
        egui::FontId::proportional(13.),
        theme::TEXT,
    );
    let preview = Rect::from_min_size(rect.min + egui::vec2(9., 32.), egui::vec2(288., 162.));
    painter.rect_filled(preview, 0., Color32::BLACK);
    if let Some(image) = image {
        painter.image(image, preview, uv(), Color32::WHITE);
    }
    overlay_button(
        ui,
        Rect::from_min_size(rect.min + egui::vec2(9., 201.), egui::vec2(288., 32.)),
        "pilot",
        "Управление камерой",
    )
}

fn overlay_button(ui: &mut egui::Ui, rect: Rect, id: &str, label: &str) -> bool {
    let response = ui.interact(rect, ui.id().with(id), egui::Sense::click());
    ui.painter_at(rect).rect(
        rect,
        6.,
        theme::WELL,
        Stroke::new(1.0_f32, theme::EDGE),
        egui::StrokeKind::Inside,
    );
    theme::control_surface(ui, &response, false, 6., 1.);
    ui.painter_at(rect).text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(12.),
        theme::TEXT,
    );
    response.clicked()
}

fn uv() -> Rect {
    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))
}

struct CameraMarker {
    origin: Pos2,
    corners: [Option<Pos2>; 4],
}

impl CameraMarker {
    fn new(camera: Camera, matrix: Mat4, rect: Rect) -> Option<Self> {
        let eye = Vec3::from_array(camera.position);
        let camera_view = CameraView::from_camera(camera, 3.);
        let (right, up) = camera_view.basis();
        let height = (0.5 * camera.fov_degrees.to_radians()).tan() * 0.85;
        let x = right * (height * ASPECT);
        let y = up * height;
        let center = eye - camera_view.back() * 0.85;
        let corners = [
            center - x - y,
            center + x - y,
            center + x + y,
            center - x + y,
        ]
        .map(|point| project(matrix, rect, point));
        Some(Self {
            origin: project(matrix, rect, eye)?,
            corners,
        })
    }

    fn segments(&self) -> impl Iterator<Item = [Pos2; 2]> + '_ {
        self.corners
            .into_iter()
            .enumerate()
            .filter_map(|(index, point)| {
                let point = point?;
                Some([
                    [self.origin, point],
                    [point, self.corners[(index + 1) % 4].unwrap_or(point)],
                ])
            })
            .flatten()
    }

    fn bounds(&self) -> Rect {
        self.corners
            .into_iter()
            .flatten()
            .fold(
                Rect::from_two_pos(self.origin, self.origin),
                |rect, point| rect.union(Rect::from_two_pos(point, point)),
            )
            .expand(3.)
    }

    fn hit(&self, point: Pos2) -> bool {
        self.origin.distance(point) <= 9.
            || self
                .segments()
                .any(|[a, b]| distance_segment(point, a, b) <= 7.)
    }

    fn paint(&self, painter: &egui::Painter, selected: bool) {
        let color = if selected { theme::FOCUS } else { theme::MUTED };
        for segment in self.segments() {
            painter.line_segment(segment, Stroke::new(1.25_f32, color));
        }
    }
}

fn ray_bounds(origin: Vec3, ray: Vec3, (min, max): (Vec3, Vec3), mut end: f32) -> bool {
    let mut start = 0.0_f32;
    for axis in 0..3 {
        if ray[axis].abs() < 1e-8 {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return false;
            }
        } else {
            let a = (min[axis] - origin[axis]) / ray[axis];
            let b = (max[axis] - origin[axis]) / ray[axis];
            start = start.max(a.min(b));
            end = end.min(a.max(b));
        }
    }
    end >= start
}

fn corners((min, max): (Vec3, Vec3)) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        )
    })
}

fn edges() -> impl Iterator<Item = (usize, usize)> {
    (0..8).flat_map(|i| {
        [1, 2, 4]
            .into_iter()
            .filter(move |bit| i & bit == 0)
            .map(move |bit| (i, i ^ bit))
    })
}

fn projected_bounds(matrix: Mat4, rect: Rect, bounds: (Vec3, Vec3)) -> Option<Rect> {
    let clip = corners(bounds).map(|point| matrix * point.extend(1.));
    let mut result = Rect::NOTHING;
    let mut add = |point: Vec4| {
        if let Some(pos) = from_clip(point, rect, 0.0..1.00001) {
            result.extend_with(pos);
        }
    };
    for point in clip {
        add(point);
    }
    for (a, b) in edges() {
        let [a, b] = [clip[a], clip[b]];
        for (da, db) in [(a.z, b.z), (a.w - a.z, b.w - b.z)] {
            if (da < 0.) != (db < 0.) {
                let mut point = a.lerp(b, da / (da - db));
                point.z = point.z.clamp(0., point.w.max(0.));
                add(point);
            }
        }
    }
    let result = result.intersect(rect);
    (result.width() >= 0. && result.height() >= 0.).then_some(result)
}

fn from_clip(clip: Vec4, rect: Rect, depth: Range<f32>) -> Option<Pos2> {
    if !clip.is_finite() || clip.w <= 0. || !depth.contains(&(clip.z / clip.w)) {
        return None;
    }
    Some(pos2(
        rect.left() + (0.5 + 0.5 * clip.x / clip.w) * rect.width(),
        rect.top() + (0.5 - 0.5 * clip.y / clip.w) * rect.height(),
    ))
}

pub fn project(matrix: Mat4, rect: Rect, point: Vec3) -> Option<Pos2> {
    from_clip(matrix * point.extend(1.), rect, 0.0..1.00001)
}
