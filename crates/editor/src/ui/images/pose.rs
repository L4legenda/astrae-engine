//! 3D image layers. The model is reloaded by UID. A saved raster remains
//! visible if the source is missing, and only a completed gesture edits the book.
mod gizmo;
mod rig;
use super::*;
use crate::model_preview::{self, Framing};
use anyhow::{Context, Result, ensure};
use astrae_assets::{Assets, authoring::resolve_asset_ref, model::ModelId};
use astrae_paint::{
    ModelReference as Reference, ReferenceTarget, doc::LayerId, geom::Size, raster::Surface,
};
use gizmo::Gesture;
use glam::{EulerRot, Mat4, Quat, Vec3};
use rig::{Bend, Preset, Reach, Rig, Side, Trunk};
use std::sync::Arc;

struct Source {
    asset: String,
    uid: Option<String>,
    scene: Arc<photo::model::Scene>,
    gpu: bool,
    model: ModelId,
    frame: Framing,
    rig: Rig,
}
impl Source {
    fn read(root: &Path, mut asset: String, mut uid: Option<String>, size: Size) -> Result<Self> {
        let file = resolve_asset_ref(root, Path::new(&asset), uid.as_deref())?;
        let index = astrae_assets::registry::index(root)?;
        index.read_ref(&mut asset, &mut uid);
        if uid.is_none() {
            uid = index.uid(&asset).map(str::to_owned);
        }
        let mut assets = Assets::default();
        let model = assets.load_model(&file)?;
        let frame = model_preview::framing(&assets, assets.model(model), size)
            .context("В модели нет видимой геометрии")?;
        let rig = Rig::new(assets.model(model));
        let object = assets.model(model);
        let gpu = object.nodes.iter().flat_map(|n| &n.primitives).all(|p| {
            let mesh = assets.model_mesh(p.mesh);
            !mesh.indices.is_empty()
                && !mesh.vertices.is_empty()
                && assets
                    .pbr_material(p.material)
                    .base_color_texture
                    .is_none_or(|id| {
                        let t = assets.texture(id);
                        (1..=8192).contains(&t.width) && (1..=8192).contains(&t.height)
                    })
        }) && object.skins.iter().all(|s| s.joints.len() <= 4096);
        Ok(Self {
            asset,
            uid,
            scene: Arc::new(photo::model::Scene::new(assets)),
            gpu,
            model,
            frame,
            rig,
        })
    }
    fn initial(&self, center: Pos2) -> Reference {
        Reference {
            asset: self.asset.clone(),
            uid: self.uid.clone(),
            center: [center.x, center.y],
            scale: self.frame.scale,
            rotation: Quat::IDENTITY.to_array(),
            camera: Quat::IDENTITY.to_array(),
            joints: Default::default(),
            pending_frame: None,
        }
    }
    fn matches(&self, value: &Reference) -> bool {
        if let Some(id) = self.uid.as_deref()
            && let Some(other) = value.uid.as_deref()
        {
            id == other
        } else {
            self.asset == value.asset
        }
    }
    fn matrix(&self, value: &Reference) -> Mat4 {
        let translation = Vec3::new(value.center[0], -value.center[1], 0.);
        Mat4::from_scale_rotation_translation(
            Vec3::splat(value.scale),
            orientation(value),
            translation,
        ) * Mat4::from_translation(-self.frame.pivot)
    }
    fn project(&self, value: &Reference) -> photo::model::Frame {
        let model = self.scene.assets.model(self.model);
        let pose = self.rig.pose(model, &value.joints);
        let draws = model_preview::drawables(model, &pose, self.matrix(value));
        photo::model::Frame {
            scene: self.scene.clone(),
            draws,
        }
    }
    fn render(&self, value: &Reference, size: Size, quality: bool) -> Result<Surface> {
        ensure!(
            rig::valid(&value.joints) && self.rig.contains_pose(&value.joints),
            "Скелет модели изменился. Сбросьте позу или верните исходную модель."
        );
        let model = self.scene.assets.model(self.model);
        let pose = self.rig.pose(model, &value.joints);
        model_preview::transparent(
            &self.scene.assets,
            model,
            &pose,
            self.matrix(value),
            size,
            quality,
        )
        .context("Не удалось отрисовать 3D-слой в пределах холста")
    }
}
fn orientation(value: &Reference) -> Quat {
    Quat::from_array(value.camera).inverse() * Quat::from_array(value.rotation)
}

struct Open {
    key: String,
    job: Task<Arc<Source>>,
    initial: Option<(u64, Pos2)>,
}
struct Draft {
    id: Option<LayerId>,
    revision: u64,
    value: Reference,
    commit: bool,
}
struct Render {
    value: Reference,
    commit: bool,
    job: Task<(Surface, Option<astrae_paint::raster::Rgba8Image>)>,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Pick,
    Move,
    Rotate,
    Scale,
    Pose,
}
#[derive(Default)]
pub struct Pose {
    pub posing: bool,
    mode: Mode,
    loaded: Option<Arc<Source>>,
    loading: Option<Open>,
    unavailable: Option<String>,
    draft: Option<Draft>,
    job: Option<Render>,
    pub live: Option<photo::Canvas>,
    backdrop: Option<Task<photo::Canvas>>,
    fallback: bool,
    selected: Option<String>,
    paired: bool,
    layer: Option<LayerId>,
    drag: Option<Gesture>,
    details: bool,
    joint_query: Option<String>,
    last: Option<Reference>,
}

impl Pose {
    pub fn busy(&self) -> bool {
        self.loading.is_some() || self.draft.as_ref().is_some_and(|d| d.commit)
    }
    pub fn status_hint(&self) -> &'static str {
        if self.dragging() {
            return "Esc — отменить жест · Shift — шаг поворота 15°";
        }
        if !self.posing {
            return "V — переместить · R — повернуть · S — масштаб · Пробел — панорама";
        }
        if self.selected.is_none() {
            "Выберите сустав · Тяните квадраты для позирования · M — отразить позу · D — детали"
        } else if self.paired {
            "Кольцо — повернуть · Shift — шаг · Del — сбросить сустав · Shift+M — на другую сторону · Esc — снять выбор"
        } else {
            "Кольцо — повернуть · Shift — шаг · Del — сбросить сустав · M — отразить позу · Esc — снять выбор"
        }
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn finish(&mut self) {
        if let Some(draft) = &mut self.draft {
            draft.commit = true;
        }
        self.drag = None;
    }
    pub fn pending(&self) -> bool {
        self.draft.is_some() || self.loading.as_ref().is_some_and(|o| o.initial.is_some())
    }
    pub fn selected(&self, doc: &PhotoDocument) -> bool {
        !doc.mask_target && doc.active_layer().and_then(Reference::read).is_some()
    }
    fn select_joint(&mut self, joint: &rig::Joint<'_>) {
        self.selected = Some(joint.key.into());
        self.paired = joint.side != Side::Center;
    }

    /// Coincident controls such as the jaw and the base of the tongue
    /// cannot always be separated by zooming in.
    fn joint_picker(&mut self, ui: &mut Ui, source: &Source, model: &Reference) {
        ui.set_width(242.);
        let opening = self.joint_query.is_none();
        let query = self.joint_query.get_or_insert_default();
        let search = ui.add(
            egui::TextEdit::singleline(query)
                .desired_width(f32::INFINITY)
                .hint_text("Найти сустав или кость"),
        );
        if opening {
            search.request_focus();
        }
        let query = query.trim().to_lowercase();
        let joints = source.rig.joints(&model.joints);
        // Number repeated names before filtering so a particular spine bone
        // has the same number in search results and in the complete list.
        let mut names = HashMap::new();
        for joint in &joints {
            names.entry(&joint.label).or_insert((0, 0)).0 += 1;
        }
        let mut items = Vec::new();
        for joint in &joints {
            let (count, index) = names.get_mut(&joint.label).unwrap();
            *index += 1;
            let label = if *count > 1 {
                format!("{} · {index}", joint.label)
            } else {
                joint.label.clone()
            };
            if query.is_empty()
                || label.to_lowercase().contains(&query)
                || joint.name.to_lowercase().contains(&query)
            {
                items.push((joint, label));
            }
        }
        if items.is_empty() {
            ui.weak("Сустав не найден");
            return;
        }
        let enter = search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let mut scroll = egui::ScrollArea::vertical()
            .max_height((ui.ctx().content_rect().height() * 0.55).min(360.));
        if search.changed() {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            let single = items.len() == 1;
            for (joint, label) in items {
                let active = self.selected.as_deref() == Some(joint.key);
                let item = egui::Button::selectable(active, label).truncate();
                if ui.add(item).on_hover_text(joint.name).clicked() || (single && enter) {
                    self.select_joint(joint);
                    ui.close();
                }
            }
        });
    }

    fn mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.posing = mode == Mode::Pose;
        if !self.posing {
            self.selected = None;
        }
    }
    pub fn insert(
        &mut self,
        ui: &Ui,
        doc: &PhotoDocument,
        root: &Path,
        asset: &Path,
        point: Pos2,
        notice: &mut Option<String>,
    ) {
        if self.pending() {
            *notice = Some("Дождитесь отрисовки предыдущего 3D-слоя".into());
            return;
        }
        let Some(asset) = astrae_assets::files::portable_asset_path(asset) else {
            *notice = Some("Модель должна быть внутри проекта".into());
            return;
        };
        let pt = pos2(
            point.x.clamp(0., doc.size().width as f32),
            point.y.clamp(0., doc.size().height as f32),
        );
        self.unavailable = None;
        self.load(ui, root, asset, None, doc.size(), Some((doc.revision, pt)));
    }
    fn load(
        &mut self,
        ui: &Ui,
        root: &Path,
        asset: String,
        uid: Option<String>,
        size: Size,
        initial: Option<(u64, Pos2)>,
    ) {
        if self.loading.is_some() {
            return;
        }
        let key = asset.clone();
        let root = root.to_owned();
        let job = Task::spawn(Some(ui.ctx()), move || {
            Source::read(&root, asset, uid, size).map(Arc::new)
        });
        self.loading = Some(Open { key, job, initial });
    }
    fn reset(&mut self) {
        self.draft = None;
        self.drag = None;
        self.job = None;
        self.live = None;
        self.last = None;
        self.backdrop = None;
        self.fallback = false;
    }
    fn edit(
        &mut self,
        ui: &Ui,
        doc: &PhotoDocument,
        value: Reference,
        commit: bool,
        notice: &mut Option<String>,
    ) {
        if !doc.movable() {
            *notice = Some("Положение слоя заблокировано".into());
            return;
        }
        if self.draft.is_none()
            && doc.active_layer().and_then(Reference::read).as_ref() == Some(&value)
        {
            return;
        }
        self.draft = Some(Draft {
            id: doc.active_id(),
            revision: doc.revision,
            value,
            commit,
        });
        self.schedule(ui.ctx(), doc);
    }
    fn schedule(&mut self, ctx: &egui::Context, doc: &PhotoDocument) {
        let (Some(source), Some(draft)) = (&self.loaded, &self.draft) else {
            return;
        };
        if self.job.is_some() || (!draft.commit && self.last.as_ref() == Some(&draft.value)) {
            return;
        }
        // Only the surrounding layers need a CPU composite, once per drag.
        // Masks and non-associative blend modes use the full compositor.
        if !self.fallback
            && source.gpu
            && let Some(id) = draft.id
        {
            if let Some(live) = &self.live {
                if self.last.as_ref() != Some(&draft.value) {
                    live.project(source.project(&draft.value));
                    self.last = Some(draft.value.clone());
                }
                if !draft.commit {
                    return;
                }
            } else if !draft.commit {
                if self.backdrop.is_some() {
                    return;
                }
                if let Some((layers, opacity)) = astrae_paint::planes::Source::for_model(doc, id) {
                    self.backdrop = Some(Task::spawn(Some(ctx), move || {
                        let planes = layers.prepare().map_err(anyhow::Error::msg)?;
                        Ok(photo::Canvas::model(planes, opacity))
                    }));
                    return;
                }
                self.fallback = true;
            }
        }
        let size = doc.size();
        let source = source.clone();
        let value = draft.value.clone();
        let id = draft.id;
        let commit = draft.commit;
        let mut document = id.map(|_| doc.document.clone());
        let render = value.clone();
        let job = Task::spawn(Some(ctx), move || {
            let surface = source.render(&render, size, commit)?;
            let preview = if let (Some(d), Some(layer)) = (&mut document, id) {
                d.layer_mut(layer).context("Слой удалён")?.content =
                    astrae_paint::doc::LayerContent::Raster(surface.clone());
                Some(astrae_paint::composite(d))
            } else {
                None
            };
            Ok((surface, preview))
        });
        self.job = Some(Render { value, commit, job });
    }
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        doc: &mut PhotoDocument,
        image: &mut canvas::Image,
        notice: &mut Option<String>,
    ) {
        if let Some(result) = self.backdrop.as_ref().and_then(Task::poll) {
            self.backdrop = None;
            match result {
                Ok(canvas) => self.live = Some(canvas),
                Err(_) => self.fallback = true,
            }
        }
        if let Some(load) = &self.loading
            && let Some(result) = load.job.poll()
        {
            let initial = load.initial;
            self.unavailable = result.is_err().then(|| load.key.clone());
            self.loading = None;
            match result {
                Err(e) => {
                    *notice = Some(format!("3D-модель недоступна. {e:#}"));
                    self.loaded = None;
                }
                Ok(source) => {
                    if let Some((revision, point)) = initial
                        && revision == doc.revision
                    {
                        self.draft = Some(Draft {
                            revision,
                            id: None,
                            value: source.initial(point),
                            commit: true,
                        });
                    }
                    self.loaded = Some(source);
                }
            }
        }
        if self
            .draft
            .as_ref()
            .is_some_and(|d| d.revision != doc.revision)
        {
            self.reset();
            *notice = Some("Изменение позы отменено после правки слоя".into());
        }
        if let Some(render) = &self.job
            && let Some(result) = render.job.poll()
        {
            let job = self.job.take().unwrap();
            match result {
                Err(e) => {
                    self.reset();
                    *notice = Some(e.to_string());
                }
                Ok((surface, preview)) => {
                    if job.commit && self.draft.as_ref().is_some_and(|d| d.value == job.value) {
                        let draft = self.draft.take().unwrap();
                        *notice = self.publish(doc, draft, &surface).err();
                        if notice.is_none()
                            && let Some(pixels) = preview
                        {
                            image.rendered(doc, pixels);
                        }
                        self.reset();
                    } else {
                        if let Some(pixels) = preview {
                            let size = doc.size();
                            let gpu = self
                                .live
                                .get_or_insert_with(|| photo::Canvas::new(size.width, size.height));
                            gpu.update([0, 0, size.width, size.height], pixels.pixels);
                        }
                        self.last = Some(job.value);
                    }
                }
            }
        }
        self.schedule(ctx, doc);
    }
    fn publish(
        &mut self,
        doc: &mut PhotoDocument,
        draft: Draft,
        surface: &Surface,
    ) -> Result<(), String> {
        let mut value = draft.value;
        if let Some(id) = draft.id {
            if !doc
                .document
                .layer(id)
                .is_some_and(|layer| Reference::read(layer).is_some())
            {
                return Err("Исходный слой удалён".into());
            }
            if doc.document.layer(id).and_then(Reference::read).as_ref() == Some(&value) {
                return Ok(());
            }
            let packet = doc.author_reference(id, &mut value)?;
            value.pending_frame = None;
            doc.finish_reference(
                doc.document.id,
                &ReferenceTarget { packet },
                surface,
                &value,
            )?;
        } else {
            let stem = Path::new(&value.asset)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            doc.add_reference(format!("Референс · {stem}"), surface.clone(), &value)?;
            self.mode(Mode::Pick);
        }
        Ok(())
    }

    pub fn toolbar(
        &mut self,
        ui: &mut Ui,
        rail: Rect,
        context: Rect,
        doc: &mut PhotoDocument,
        model: &Reference,
        notice: &mut Option<String>,
    ) {
        if self.layer != doc.active_id() {
            self.layer = doc.active_id();
            self.selected = None;
            self.mode(Mode::Pick);
        }
        ui.add_enabled_ui(!self.pending(), |ui| {
            controls::history_buttons(ui, rail, doc)
        });
        let rigged = self
            .loaded
            .as_ref()
            .is_some_and(|s| s.matches(model) && !s.rig.is_empty());
        for (i, (mode, icon, name)) in [
            (Mode::Pick, Icon::Cursor, "Выбрать"),
            (Mode::Move, Icon::Move, "Перемещение · V"),
            (Mode::Rotate, Icon::Rotate, "Поворот · R"),
            (Mode::Scale, Icon::Scale, "Масштаб · S"),
            (Mode::Pose, Icon::Pose, "Поза · P"),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = layout::tool(rail, i);
            ui.add_enabled_ui(mode != Mode::Pose || rigged, |ui| {
                if glyph(ui, rect, name, icon, name, self.mode == mode).clicked() {
                    self.mode(mode);
                }
            });
        }
        let Some(source) = self.loaded.as_ref().filter(|s| s.matches(model)).cloned() else {
            if self.unavailable.as_deref() == Some(&model.asset)
                && button(
                    ui,
                    Rect::from_min_size(context.min, vec2(194., 30.)),
                    "retry-model",
                    "Загрузить модель снова",
                    false,
                )
                .clicked()
            {
                self.unavailable = None;
            }
            return;
        };
        if self.posing {
            row(ui, context, "pose-options", |ui| {
                if controls::option(ui, "Детали · D", self.details)
                    .on_hover_text("Показать мелкие суставы головы, волос и пальцев")
                    .clicked()
                {
                    self.details ^= true;
                }
                if !self.details
                    || ui
                        .menu_button("Суставы", |ui| self.joint_picker(ui, &source, model))
                        .inner
                        .is_none()
                {
                    self.joint_query = None;
                }
            });
            return;
        }
        let mut value = self
            .draft
            .as_ref()
            .map_or_else(|| model.clone(), |s| s.value.clone());
        let mut changed = false;
        let mut dragging = false;
        row(ui, context, "model-transform", |ui| {
            let mut field = |ui: &mut Ui,
                             label: &str,
                             x: &mut f32,
                             speed: f64,
                             range: std::ops::RangeInclusive<f32>,
                             suffix: &str| {
                let r = ui.add(
                    egui::DragValue::new(x)
                        .speed(speed)
                        .range(range)
                        .prefix(label)
                        .suffix(suffix)
                        .max_decimals(2),
                );
                changed |= r.changed();
                dragging |= r.dragged();
            };
            match self.mode {
                Mode::Rotate => {
                    let (x, y, z) = Quat::from_array(value.rotation).to_euler(EulerRot::XYZ);
                    let mut angles = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
                    for (i, a) in angles.iter_mut().enumerate() {
                        field(ui, ["X ", "Y ", "Z "][i], a, 0.5, -360.0..=360., "°");
                    }
                    let [x, y, z] = angles.map(f32::to_radians);
                    value.rotation = Quat::from_euler(EulerRot::XYZ, x, y, z).to_array();
                }
                Mode::Move => {
                    field(ui, "X ", &mut value.center[0], 1., -32768.0..=32768., " px");
                    field(ui, "Y ", &mut value.center[1], 1., -32768.0..=32768., " px");
                }
                Mode::Scale => {
                    let mut scale = 100. * value.scale / source.frame.scale;
                    field(ui, "Масштаб ", &mut scale, 0.5, 1.0..=1600., "%");
                    value.scale = source.frame.scale * scale / 100.;
                }
                _ => {}
            }
            if self.mode != Mode::Pick {
                if ui.button("Сбросить").clicked() {
                    match self.mode {
                        Mode::Rotate => value.rotation = Quat::IDENTITY.to_array(),
                        Mode::Move => {
                            value.center =
                                [doc.size().width as f32 / 2., doc.size().height as f32 / 2.]
                        }
                        Mode::Scale => value.scale = source.frame.scale,
                        _ => {}
                    }
                    changed = true;
                }
                ui.menu_button("Ракурс", |ui| {
                    for (name, angle) in [
                        ("Спереди", 0.),
                        ("Слева", -90.),
                        ("Справа", 90.),
                        ("Сзади", 180.),
                    ] {
                        if ui.button(name).clicked() {
                            value.camera = Quat::from_rotation_y(f32::to_radians(angle)).to_array();
                            changed = true;
                            ui.close();
                        }
                    }
                });
            }
        });
        if changed && !self.busy() {
            self.edit(ui, doc, value, !dragging, notice);
        }
        if !dragging
            && self.drag.is_none()
            && let Some(draft) = &mut self.draft
            && !draft.commit
        {
            draft.commit = true;
            self.schedule(ui.ctx(), doc);
        }
    }
}
