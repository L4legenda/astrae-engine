//! Screen-space model and skeleton handles share the same orthographic
//! projection and rotation basis as the rendered reference layer.
use super::*;
use crate::theme::VIEW_AXES;

const RADIUS: f32 = 64.;
const FREE: f32 = 82.;
const LENGTH: f32 = 87.5;
const SELECTED: Color32 = Color32::from_rgb(255, 206, 96);
const PURPLE: Color32 = Color32::from_rgb(184, 143, 255);
const OUTLINE: Color32 = Color32::from_rgb(20, 23, 31);
const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
const XY: [Vec2; 2] = [Vec2::X, vec2(0., -1.)];

pub(super) enum Motion {
    Move(Option<usize>),
    Scale,
    Turn {
        center: Pos2,
        axis: Vec3,
        tangent: Option<Vec2>,
        joint: Option<(String, Quat, f32)>,
        bend: Option<Bend>,
    },
    Reach(Reach),
    Bend(Bend),
    Hips(Vec<Reach>),
}
pub(super) struct Gesture {
    start: Pos2,
    value: Reference,
    motion: Motion,
}

struct Handle<'a> {
    joint: rig::Joint<'a>,
    at: Pos2,
    visible: bool,
    head_detail: bool,
    color: Color32,
}
impl Handle<'_> {
    fn control(&self) -> bool {
        self.joint.trunk.is_some() || self.joint.effector.is_some()
    }

    fn hover_hint(&self) -> String {
        let action = match (self.joint.trunk, self.joint.effector) {
            (Some(Trunk::Hips), _) => "тяните таз, стопы останутся на месте",
            (Some(Trunk::Chest), _) => "тяните, чтобы согнуть спину",
            (Some(Trunk::Head), _) => "тяните, чтобы наклонить голову",
            (_, Some(rig::Effector::Hand)) => "тяните, чтобы двигать руку",
            (_, Some(rig::Effector::Foot)) => "тяните, чтобы двигать ногу",
            _ => "щелчок — выбрать",
        };
        format!("{} · {action}", self.joint.label)
    }

    fn instruction(&self) -> String {
        match (self.joint.trunk, self.joint.effector) {
            (Some(Trunk::Hips), _) => "Тяните квадрат, чтобы двигать тело. Ноги сгибаются, стопы остаются на месте. Кольцо поворачивает таз.".into(),
            (Some(Trunk::Chest), _) => "Тяните квадрат, чтобы согнуть спину плавной дугой. Кольцо поворачивает позвоночник.".into(),
            (Some(Trunk::Head), _) => "Тяните квадрат, чтобы наклонить голову вместе с шеей. Кольцо задаёт поворот.".into(),
            (_, Some(rig::Effector::Hand)) => "Тяните квадрат, чтобы согнуть руку. Кольцо поворачивает кисть. Нажмите D, чтобы показать пальцы.".into(),
            (_, Some(rig::Effector::Foot)) => "Тяните квадрат, чтобы согнуть ногу. Кольцо поворачивает стопу. Нажмите D, чтобы показать пальцы.".into(),
            _ => {
                let limit = self.joint.part.limit().to_degrees().round();
                if limit < 180. {
                    format!("Предел поворота {limit}°. Потяните кольцо, чтобы повернуть.")
                } else {
                    "Потяните кольцо, чтобы повернуть сустав.".into()
                }
            }
        }
    }
}

fn context_card(p: &Painter, canvas: Rect, active: Option<&Handle<'_>>) {
    if canvas.width() < 640. || canvas.height() < 360. {
        return;
    }
    let (name, detail) = match active {
        Some(h) => (h.joint.label.as_str(), h.instruction()),
        None => ("Поза", "Тяните квадраты, чтобы двигать конечности и корпус. Выберите точку, чтобы повернуть сустав кольцом. Синие маркеры слева у модели, красные справа.".into()),
    };
    let width = (canvas.width() - 24.).clamp(100., 324.);
    let galley = p.layout(detail, FontId::proportional(11.), MUTED, width - 20.);
    let card = Rect::from_min_size(
        canvas.min + vec2(12., 12.),
        vec2(width, 33. + galley.size().y),
    );
    p.rect_filled(card, 6., PANEL);
    label(
        p,
        card.min + vec2(10., 6.),
        Align2::LEFT_TOP,
        name,
        13.,
        TEXT,
    );
    p.galley(card.min + vec2(10., 25.), galley, MUTED);
}

struct Ring {
    axis: Vec3,
    points: Vec<Pos2>,
    marker: Pos2,
}
fn projected(v: Vec3) -> Vec2 {
    vec2(v.x, -v.y)
}
fn rings(center: Pos2, axes: Quat) -> [Ring; 3] {
    std::array::from_fn(|i| {
        let axis = axes * AXES[i];
        let normal = axis.cross(Vec3::Z).try_normalize().unwrap_or(Vec3::X);
        let forward = axis.cross(normal);
        let at = |t: f32| center + projected(normal * t.cos() + forward * t.sin()) * RADIUS;
        let points = (0..=64)
            .map(|n| at(-std::f32::consts::PI * n as f32 / 64.))
            .collect();
        Ring {
            axis,
            points,
            marker: at(-0.8 - i as f32 * 0.32),
        }
    })
}

fn pick_ring(at: Pos2, center: Pos2, axes: Quat) -> Option<(Vec3, Option<Vec2>)> {
    let mut best = 8.;
    let mut selected = None;
    for ring in rings(center, axes) {
        for edge in ring.points.windows(2) {
            let d = edge[1] - edge[0];
            let t = ((at - edge[0]).dot(d) / d.length_sq().max(0.000001)).clamp(0., 1.);
            let dist = (edge[0] + d * t).distance(at);
            if dist < best {
                best = dist;
                selected = Some((ring.axis, Some(-d.normalized())));
            }
        }
    }
    if selected.is_none() && ((at - center).length() - FREE).abs() <= 8. {
        Some((Vec3::Z, None))
    } else {
        selected
    }
}

fn paint_rings(p: &Painter, center: Pos2, axes: Quat) {
    p.circle_stroke(center, FREE, Stroke::new(1.2_f32, Color32::from_gray(193)));
    for (i, ring) in rings(center, axes).into_iter().enumerate() {
        let c = VIEW_AXES[i];
        p.add(egui::Shape::line(
            ring.points.clone(),
            Stroke::new(4.0_f32, Color32::from_black_alpha(145)),
        ));
        p.add(egui::Shape::line(ring.points, Stroke::new(2.1_f32, c)));
        p.circle(ring.marker, 8., OUTLINE, Stroke::new(1.0_f32, c));
        label(
            p,
            ring.marker,
            Align2::CENTER_CENTER,
            ["X", "Y", "Z"][i],
            11.,
            TEXT,
        );
    }
}

fn paint_axes(p: &Painter, center: Pos2, scale: bool) {
    for (i, axis) in XY.into_iter().enumerate() {
        let end = center + axis * LENGTH;
        let tint = VIEW_AXES[i];
        p.line_segment([center, end], Stroke::new(4.0_f32, OUTLINE));
        p.line_segment([center, end], Stroke::new(2.0_f32, tint));
        if scale {
            p.rect_filled(Rect::from_center_size(end, Vec2::splat(12.)), 2., tint);
        } else {
            p.arrow(end - axis * 16., axis * 16., Stroke::new(3.0_f32, tint));
        }
        label(
            p,
            end + axis * 14.,
            Align2::CENTER_CENTER,
            ["X", "Y"][i],
            13.,
            tint,
        );
    }
    p.rect(
        Rect::from_center_size(center, Vec2::splat(17.)),
        3.,
        OUTLINE,
        Stroke::new(1.5_f32, FOCUS),
        StrokeKind::Inside,
    );
}

impl Gesture {
    fn value(&self, pos: Pos2, zoom: f32, shift: bool) -> Reference {
        let mut value = self.value.clone();
        let screen = pos - self.start;
        if screen.length_sq() < 0.1 {
            return value;
        }
        let delta = screen / zoom.max(0.0001);
        let camera = orientation(&value);
        let model_delta = camera.inverse() * Vec3::new(delta.x, -delta.y, 0.) / value.scale;
        match &self.motion {
            Motion::Move(axis) => {
                let d = axis.map_or(delta, |i| XY[i] * delta.dot(XY[i]));
                value.center[0] += d.x.round();
                value.center[1] += d.y.round();
            }
            Motion::Scale => {
                let ratio = ((screen.x - screen.y) * 0.008).exp().clamp(0.02, 32.);
                value.scale *= if shift {
                    (ratio * 10.).round().max(1.) / 10.
                } else {
                    ratio
                };
            }
            Motion::Reach(arm) => arm.apply(model_delta, &mut value.joints),
            Motion::Bend(chain) => chain.apply(model_delta, &mut value.joints),
            Motion::Hips(feet) => {
                value.center[0] += delta.x;
                value.center[1] += delta.y;
                for foot in feet {
                    foot.apply(-model_delta, &mut value.joints);
                }
            }
            Motion::Turn {
                center,
                axis,
                tangent,
                joint,
                bend,
            } => {
                let mut angle = if let Some(direction) = tangent {
                    screen.dot(*direction) / RADIUS
                } else {
                    let a = self.start - *center;
                    let b = pos - *center;
                    -a.rot90().dot(b).atan2(a.dot(b))
                };
                if shift {
                    let step = std::f32::consts::PI / 12.;
                    angle = (angle / step).round() * step;
                }
                let turn = Quat::from_axis_angle(*axis, angle);
                if let Some((key, basis, limit)) = joint {
                    let local = camera.inverse() * turn * camera;
                    if let Some(bend) = bend {
                        bend.turn(local, &mut value.joints);
                    } else {
                        let offset = value
                            .joints
                            .get(key)
                            .copied()
                            .map(Quat::from_array)
                            .unwrap_or(Quat::IDENTITY);
                        let desired = basis.inverse() * local * *basis * offset;
                        let (clamped, _) = rig::clamp_offset(desired, *limit);
                        value.joints.insert(key.clone(), clamped.to_array());
                    }
                } else {
                    value.rotation = (Quat::from_array(value.camera) * turn * camera)
                        .normalize()
                        .to_array();
                }
            }
        }
        value
    }
}

struct Projection {
    picture: Rect,
    dims: Vec2,
}
impl Projection {
    fn new(picture: Rect, doc: &PhotoDocument) -> Self {
        Self {
            picture,
            dims: vec2(doc.size().width as f32, doc.size().height as f32),
        }
    }
    fn point(&self, pt: Pos2) -> Pos2 {
        canvas::position(self.picture, self.dims, pt)
    }
    fn zoom(&self) -> f32 {
        self.picture.width() / self.dims.x
    }
    fn handles<'a>(
        &self,
        source: &'a Source,
        value: &Reference,
        details: bool,
        selected: Option<&str>,
    ) -> Vec<Handle<'a>> {
        let matrix = source.matrix(value);
        let mut result = Vec::<Handle>::new();
        for joint in source.rig.joints(&value.joints) {
            let pt = matrix.transform_point3(joint.position);
            let at = self.point(pos2(pt.x, -pt.y));
            let color = if joint.trunk.is_some() {
                PURPLE
            } else {
                match joint.side {
                    Side::Center => TEXT,
                    Side::Left => Color32::from_rgb(76, 158, 255),
                    Side::Right => Color32::from_rgb(255, 120, 92),
                }
            };
            // Hair, eyes and facial controls use very different naming schemes.
            // Their shared head ancestor is stable across model exporters.
            let head_detail = joint.parent.is_some_and(|i| {
                let parent = &result[i];
                parent.head_detail
                    || parent.joint.part == rig::Part::Head
                    || parent.joint.trunk == Some(Trunk::Head)
            }) && joint.effector.is_none()
                && joint.trunk.is_none();
            let visible = details
                || Some(joint.key) == selected
                || (!head_detail
                    && (!joint.part.is_digit()
                        || joint
                            .parent
                            .is_some_and(|i| result[i].at.distance(at) > 60.)));
            result.push(Handle {
                joint,
                at,
                visible,
                head_detail,
                color,
            });
        }
        result
    }
}
fn over(handles: &[Handle<'_>], pos: Pos2) -> Option<usize> {
    handles
        .iter()
        .enumerate()
        .filter(|(_, h)| h.visible)
        .map(|(i, h)| (i, h.at.distance(pos) - if h.control() { 3. } else { 0. }))
        .filter(|(_, d)| *d <= 10.)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|p| p.0)
}
fn presets(canvas: Rect) -> Rect {
    if canvas.width() < 334. || canvas.height() < 295. {
        return Rect::from_min_size(canvas.left_bottom() + vec2(6., -38.), vec2(92., 34.));
    }
    Rect::from_center_size(
        canvas.center_bottom() - vec2(0., 35.),
        vec2(710_f32.min(canvas.width() - 24.), 42.),
    )
}

impl Pose {
    #[cfg(test)]
    pub(in crate::ui::images) fn test_controls(
        &self,
        doc: &PhotoDocument,
        picture: Rect,
    ) -> (usize, usize, Pos2, Pos2) {
        let source = self.loaded.as_ref().unwrap();
        let base = doc.active_layer().and_then(Reference::read).unwrap();
        let handles = Projection::new(picture, doc).handles(
            source,
            &base,
            self.details,
            self.selected.as_deref(),
        );
        let head = handles
            .iter()
            .find(|h| h.joint.trunk == Some(Trunk::Head))
            .unwrap();
        let hand = handles
            .iter()
            .find(|h| h.joint.effector == Some(rig::Effector::Hand))
            .unwrap();
        let details = handles.iter().filter(|h| h.head_detail);
        assert!(head.visible && hand.visible);
        assert_eq!(
            handles[over(&handles, head.at).unwrap()].joint.key,
            head.joint.key
        );
        assert_eq!(
            handles[over(&handles, hand.at).unwrap()].joint.key,
            hand.joint.key
        );
        (
            details.clone().count(),
            details.filter(|h| h.visible).count(),
            head.at,
            hand.at,
        )
    }

    fn motion(
        &mut self,
        source: &Source,
        value: &Reference,
        view: &Projection,
        origin: Pos2,
        doc: &PhotoDocument,
    ) -> Option<Motion> {
        let center = view.point(pos2(value.center[0], value.center[1]));
        let axes = orientation(value);
        if self.posing {
            let handles = view.handles(source, value, self.details, self.selected.as_deref());
            if let Some(i) = over(&handles, origin) {
                let joint = &handles[i].joint;
                self.select_joint(joint);
                if joint.trunk == Some(Trunk::Hips) {
                    return Some(Motion::Hips(source.rig.planted_feet(&value.joints)));
                }
                if let Some(bend) = source.rig.bend(joint.key, &value.joints) {
                    return Some(Motion::Bend(bend));
                }
                if let Some(reach) = source.rig.reach(joint.key, &value.joints) {
                    return Some(Motion::Reach(reach));
                }
                return None;
            }
            if let Some(handle) = handles
                .iter()
                .find(|h| self.selected.as_deref() == Some(h.joint.key))
            {
                let j = &handle.joint;
                if let Some((axis, tangent)) = pick_ring(origin, handle.at, axes * j.basis) {
                    let bend = source.rig.bend(j.key, &value.joints);
                    return Some(Motion::Turn {
                        center: handle.at,
                        axis,
                        tangent,
                        joint: Some((j.key.into(), j.basis, j.part.limit())),
                        bend,
                    });
                }
            }
            self.selected = None;
            return None;
        }
        let pt = canvas::point(view.picture, view.dims, origin);
        let on_model = doc
            .active_layer()
            .and_then(|l| l.surface())
            .is_some_and(|surface| {
                surface.rgba(pt.x.floor() as i32, pt.y.floor() as i32)[3] > 0.04
            });
        let screen = origin - center;
        let axis = XY.iter().position(|axis| {
            let projection = screen.dot(*axis);
            (9.0..=LENGTH + 9.).contains(&projection) && (screen - *axis * projection).length() < 9.
        });
        let target = on_model || screen.length() < 14. || axis.is_some();
        match self.mode {
            Mode::Move if target => Some(Motion::Move(axis)),
            Mode::Pick if on_model => Some(Motion::Move(None)),
            Mode::Rotate => pick_ring(origin, center, axes).map(|(axis, tangent)| Motion::Turn {
                center,
                axis,
                tangent,
                joint: None,
                bend: None,
            }),
            Mode::Scale if target => Some(Motion::Scale),
            _ => None,
        }
    }
    pub fn handle(
        &mut self,
        ui: &Ui,
        canvas: Rect,
        picture: Rect,
        _root: &Path,
        doc: &mut PhotoDocument,
        notice: &mut Option<String>,
    ) {
        let Some(value) = doc.active_layer().and_then(Reference::read) else {
            return;
        };
        let Some(source) = self.loaded.as_ref().filter(|s| s.matches(&value)).cloned() else {
            return;
        };
        let press = |key| ui.input(|i| i.key_pressed(key));
        let mods = ui.input(|i| i.modifiers);
        if press(Key::Escape) || !ui.input(|i| i.focused) {
            if self.drag.is_some() {
                self.reset();
            } else if self.selected.take().is_none() {
                self.mode(Mode::Pick);
            }
            return;
        }
        if !mods.command && !mods.ctrl {
            for (key, mode) in [
                (Key::V, Mode::Move),
                (Key::R, Mode::Rotate),
                (Key::S, Mode::Scale),
                (Key::P, Mode::Pose),
            ] {
                if press(key) && (mode != Mode::Pose || !source.rig.is_empty()) {
                    self.mode(mode);
                }
            }
            if self.posing {
                if press(Key::M) {
                    self.modify(
                        ui,
                        doc,
                        &source,
                        &value,
                        if mods.shift { Edit::Copy } else { Edit::Mirror },
                        notice,
                    );
                    return;
                }
                if press(Key::Backspace) || press(Key::Delete) {
                    self.modify(ui, doc, &source, &value, Edit::Reset, notice);
                    return;
                }
                if press(Key::D) {
                    self.details ^= true;
                }
            }
        }
        if ui.input(|i| i.pointer.middle_down() || i.key_down(Key::Space)) {
            return;
        }
        let projection = Projection::new(picture, doc);
        let (cursor, pressed, down) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
            )
        });
        if let Some(pos) = cursor {
            if pressed
                && canvas.contains(pos)
                && !(self.posing && presets(canvas).contains(pos))
                && let Some(motion) = self.motion(&source, &value, &projection, pos, doc)
            {
                self.drag = Some(Gesture {
                    motion,
                    value: value.clone(),
                    start: pos,
                });
            }
            if let Some(drag) = self.drag.as_ref() {
                let mut edited = drag.value(pos, projection.zoom(), mods.shift);
                edited.scale = edited
                    .scale
                    .clamp(source.frame.scale * 0.01, source.frame.scale * 16.);
                if edited != value || self.draft.is_some() {
                    self.edit(ui, doc, edited, !down, notice);
                }
            }
        }
        if !down
            && self.drag.take().is_some()
            && let Some(d) = &mut self.draft
        {
            d.commit = true;
        }
    }
    fn modify(
        &mut self,
        ui: &Ui,
        doc: &PhotoDocument,
        source: &Source,
        model: &Reference,
        edit: Edit,
        notice: &mut Option<String>,
    ) {
        let mut next = model.clone();
        let rig = &source.rig;
        match edit {
            Edit::Preset(preset) => {
                if let Some(pose) = rig.preset(preset) {
                    next.joints = pose;
                } else {
                    *notice = Some("Для пресета нужен скелет персонажа".into());
                    return;
                }
            }
            Edit::Mirror => {
                if let Some(pose) = rig.mirrored(&model.joints) {
                    next.joints = pose;
                } else {
                    *notice = Some("Не удалось определить парные суставы".into());
                    return;
                }
            }
            Edit::Copy => {
                if let Some(pose) = self
                    .selected
                    .as_ref()
                    .and_then(|key| rig.copy_side(&model.joints, key))
                {
                    next.joints = pose;
                } else {
                    *notice = Some("Выберите сустав левой или правой стороны".into());
                    return;
                }
            }
            Edit::Reset => {
                if let Some(key) = self.selected.as_deref() {
                    next.joints.remove(key);
                } else {
                    next.joints.clear();
                }
            }
        }
        self.edit(ui, doc, next, true, notice);
    }
    pub fn overlay(
        &mut self,
        ui: &mut Ui,
        canvas: Rect,
        picture: Rect,
        root: &Path,
        doc: &mut PhotoDocument,
        notice: &mut Option<String>,
    ) {
        let Some(base) = doc.active_layer().and_then(Reference::read) else {
            return;
        };
        let model = self
            .draft
            .as_ref()
            .map_or_else(|| base.clone(), |d| d.value.clone());
        let Some(source) = self.loaded.as_ref().filter(|s| s.matches(&base)).cloned() else {
            if self.unavailable.as_deref() != Some(base.asset.as_str()) {
                self.load(ui, root, base.asset, base.uid, doc.size(), None);
            }
            return;
        };
        let p = ui.painter_at(canvas);
        let projection = Projection::new(picture, doc);
        let center = projection.point(pos2(model.center[0], model.center[1]));
        let axes = orientation(&model);
        match self.mode {
            Mode::Rotate => paint_rings(&p, center, axes),
            Mode::Move | Mode::Scale => paint_axes(&p, center, self.mode == Mode::Scale),
            Mode::Pose => {
                let handles =
                    projection.handles(&source, &model, self.details, self.selected.as_deref());
                let active = handles
                    .iter()
                    .find(|h| Some(h.joint.key) == self.selected.as_deref());
                let pointer = ui.input(|i| i.pointer.hover_pos());
                let hover = pointer.and_then(|pt| over(&handles, pt));
                for handle in &handles {
                    if handle.visible
                        && let Some(parent) = handle.joint.parent
                        && handles[parent].visible
                    {
                        let line = [handle.at, handles[parent].at];
                        p.line_segment(line, Stroke::new(3.3_f32, OUTLINE));
                        p.line_segment(line, Stroke::new(1.6_f32, handle.color));
                    }
                }
                if let Some(selected) = active {
                    paint_rings(&p, selected.at, axes * selected.joint.basis);
                }
                for (i, h) in handles.iter().enumerate().filter(|(_, h)| h.visible) {
                    let selected = self.selected.as_deref() == Some(h.joint.key);
                    let radius = if selected || hover == Some(i) {
                        7.
                    } else if h.head_detail || h.joint.part.is_digit() {
                        2.8
                    } else {
                        5.
                    };
                    let color = if selected || hover == Some(i) {
                        SELECTED
                    } else {
                        h.color
                    };
                    if h.control() {
                        p.rect(
                            Rect::from_center_size(h.at, Vec2::splat(radius * 2. + 5.)),
                            3.,
                            color,
                            Stroke::new(2.0_f32, TEXT),
                            StrokeKind::Inside,
                        );
                    } else {
                        p.circle(h.at, radius, color, Stroke::new(1.0_f32, OUTLINE));
                    }
                }
                context_card(&p, canvas, active);
                if let Some(i) = hover
                    && let Some(pt) =
                        pointer.filter(|p| canvas.contains(*p) && !presets(canvas).contains(*p))
                {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    let hint = if ui.input(|i| i.modifiers.alt) {
                        handles[i].joint.name.into()
                    } else {
                        handles[i].hover_hint()
                    };
                    let galley = p.layout(
                        hint,
                        FontId::proportional(11.),
                        TEXT,
                        (canvas.width() - 22.).max(1.),
                    );
                    let size = galley.size() + vec2(14., 10.);
                    let mut pos = pt + vec2(12., 13.);
                    if pos.x + size.x > canvas.right() {
                        pos.x = pt.x - size.x - 12.;
                    }
                    if pos.y + size.y > canvas.bottom() {
                        pos.y = pt.y - size.y - 13.;
                    }
                    pos = pos.max(canvas.min + Vec2::splat(3.));
                    let tag = Rect::from_min_size(pos, size);
                    p.rect_filled(tag, 4., WELL);
                    p.galley(tag.min + vec2(7., 5.), galley, TEXT);
                }
                let mut cmd = None;
                let bar = presets(canvas);
                p.rect(
                    bar,
                    7.,
                    PANEL,
                    Stroke::new(1.0_f32, EDGE),
                    StrokeKind::Inside,
                );
                let compact = bar.width() < 650.;
                row(ui, bar.shrink(5.), "pose-presets", |ui| {
                    let tiny = bar.width() < 120.;
                    let actions = |ui: &mut Ui, cmd: &mut Option<Edit>| {
                        let mut command =
                            |ui: &mut Ui, name: &str, edit: Edit, enabled, hint: &str| {
                                if ui
                                    .add_enabled(enabled, egui::Button::new(name))
                                    .on_hover_text(hint)
                                    .clicked()
                                {
                                    *cmd = Some(edit);
                                    if tiny {
                                        ui.close();
                                    }
                                }
                            };
                        command(ui, "Отразить", Edit::Mirror, true, "M");
                        command(
                            ui,
                            if compact && !tiny {
                                "Копия"
                            } else {
                                "На другую сторону"
                            },
                            Edit::Copy,
                            active.is_some() && self.paired,
                            "Shift+M",
                        );
                        command(
                            ui,
                            if compact && !tiny {
                                "Сброс"
                            } else if active.is_some() {
                                "Сбросить сустав"
                            } else {
                                "Сбросить позу"
                            },
                            Edit::Reset,
                            true,
                            "Delete",
                        );
                    };
                    if compact {
                        ui.menu_button(if tiny { "Поза" } else { "Пресеты" }, |ui| {
                            for preset in Preset::ALL {
                                if ui.button(preset.label()).clicked() {
                                    cmd = Some(Edit::Preset(preset));
                                    ui.close();
                                }
                            }
                            if tiny {
                                ui.separator();
                                actions(ui, &mut cmd);
                            }
                        });
                    } else {
                        ui.colored_label(MUTED, "Пресеты");
                        for preset in Preset::ALL {
                            if ui.button(preset.label()).clicked() {
                                cmd = Some(Edit::Preset(preset));
                            }
                        }
                    }
                    if !tiny {
                        actions(ui, &mut cmd);
                    }
                });
                if let Some(cmd) = cmd
                    && !self.busy()
                {
                    self.modify(ui, doc, &source, &base, cmd, notice);
                }
            }
            Mode::Pick => {}
        }
    }
}

enum Edit {
    Preset(Preset),
    Mirror,
    Copy,
    Reset,
}
