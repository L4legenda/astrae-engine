use super::*;
use crate::{
    editor::Tab,
    selection::Target,
    transform,
    tree_order::{self, Drop},
};
use astrae_assets::{
    Assets,
    authoring::{Node, native},
    lighting::LightKind,
};
use astrae_render::EditorShading;
use glam::{Mat4, Vec3};
use std::collections::{HashMap, HashSet};

pub fn run(work: &mut Workspace, cmd: &Command) -> Result<Reply> {
    let ed = &mut work.editor;
    match cmd {
        Command::SceneTree(a) => {
            let t = ed
                .tabs
                .iter()
                .find(|t| t.id == a.tab_id)
                .context("Вкладка сцены не найдена")?;
            ensure!(
                a.node_id.is_none() || a.parent_id.is_none(),
                "Передайте один фильтр node_id или parent_id"
            );
            if let Some(id) = a.node_id.or_else(|| a.parent_id.filter(|id| *id != 0)) {
                find(t, id)?;
            }
            let doc = &t.document;
            let poses = doc.world_poses()?;
            let query = a.query.as_deref().unwrap_or("").to_lowercase();
            let filtered: Vec<_> = doc
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| {
                    a.node_id.is_none_or(|id| n.id == id)
                        && a.parent_id.is_none_or(|id| n.parent.unwrap_or(0) == id)
                        && n.name.to_lowercase().contains(&query)
                })
                .collect();
            // Resuming a filtered page in another subtree would silently skip nodes.
            let version = format!(
                "{}:{}:{:?}:{:?}:{}",
                t.id,
                t.draft_revision(),
                a.node_id,
                a.parent_id,
                blake3::hash(query.as_bytes())
            );
            let (entries, next) = page(&filtered, &version, a.cursor.as_deref(), a.limit)?;
            let rows = entries
                .iter()
                .map(|(order, node)| {
                    let mut row = json!(node);
                    let (pose, visible) = poses[&node.id];
                    row["order"] = json!(order);
                    row["world_matrix"] = json!(pose.to_cols_array());
                    row["world_position"] = json!(pose.w_axis.truncate().to_array());
                    row["effective_visible"] = json!(visible);
                    row["selected"] = json!(t.selection.contains(Target::Node(node.id)));
                    row["inherited"] =
                        json!(doc.native.as_ref().is_some_and(|s| s.is_inherited(node.id)));
                    row["instance"] = json!(
                        doc.native
                            .as_ref()
                            .and_then(|s| s.instance_path(node.id))
                            .map(rel)
                    );
                    row
                })
                .collect::<Vec<_>>();
            let mut data = tabs::summary(ed, t.id)?;
            data["nodes"] = json!(rows);
            data["next_cursor"] = json!(next);
            data["total"] = json!(filtered.len());
            data["camera"] = json!(doc.camera);
            data["play_camera"] = json!(doc.play_camera);
            data["light"] = json!(doc.light);
            data["environment"] = json!(doc.environment);
            if tabs::active(ed) == Some(t.id) {
                data["view"] = view_state(&work.view);
            }
            Ok(Reply::ok(data))
        }
        Command::SceneSelect(a) => {
            let t = active(ed, a.tab_id)?;
            check(t.draft_revision(), a.expected_revision)?;
            let mut selected = vec![];
            for target in &a.targets {
                selected.push(match target {
                    api::SceneTarget::Node(id) => {
                        find(t, *id)?;
                        Target::Node(*id)
                    }
                    api::SceneTarget::Special(api::SpecialTarget::Camera) => Target::Camera,
                    api::SceneTarget::Special(api::SpecialTarget::Environment) => {
                        Target::Environment
                    }
                });
            }
            let focus = if a.focus == Some(true) {
                match selected.last() {
                    Some(Target::Node(id)) => {
                        Some(t.document.world_poses()?[id].0.w_axis.truncate())
                    }
                    Some(Target::Camera) => Some(t.document.camera.position.into()),
                    _ => None,
                }
            } else {
                None
            };
            t.select_in_viewport(selected, egui::Modifiers::NONE, false);
            if let Some(p) = focus {
                set_view(work, None, Some(p))?
            }
            Ok(Reply::ok(tabs::summary(&work.editor, a.tab_id)?))
        }
        Command::SceneView(a) => {
            let t = active(ed, a.tab_id)?;
            ensure!(
                a.focus.is_none() || a.target.is_none(),
                "Неоднозначная цель камеры"
            );
            let target = if let Some(id) = a.focus {
                find(t, id)?;
                Some(t.document.world_poses()?[&id].0.w_axis.truncate())
            } else {
                a.target.map(Vec3::from)
            };
            set_view(work, a.position.map(Vec3::from), target)?;
            if let Some(mode) = a.mode {
                work.view.shading = match mode {
                    api::Shading::Wire => EditorShading::Wire,
                    api::Shading::Solid => EditorShading::Solid,
                    api::Shading::Material => EditorShading::Material,
                    api::Shading::Rendered => EditorShading::Lit,
                };
            }
            Ok(Reply::ok(view_state(&work.view)))
        }
        Command::ScenePlay(a) => {
            ed.check_player();
            // A running F5 player still belongs to the tab that launched it,
            // even after switching to another tab or closing its source.
            if matches!(a.action, api::PlayAction::Start) || !ed.playing() {
                let t = active(ed, a.tab_id)?;
                if let Some(expected) = a.expected_revision {
                    check(t.draft_revision(), expected)?
                }
            } else if let Some(expected) = a.expected_revision
                && let Some((_, revision, _)) = ed.playing_scene()
            {
                check(revision, expected)?
            }
            if let Some((id, _, _)) = ed.playing_scene()
                && id != a.tab_id
            {
                return Err(Rejected(
                    "wrong_tab",
                    "Плеер запущен для другой сцены".into(),
                    json!({"playing_tab":id}),
                )
                .into());
            }
            if matches!(a.action, api::PlayAction::Start) && !ed.playing()
                || matches!(a.action, api::PlayAction::Stop) && ed.playing()
            {
                ed.toggle_scene_preview()?;
            }
            let playing = ed.playing_scene();
            let source =
                playing.map(|(_, _, snapshot)| if snapshot { "snapshot" } else { "saved" });
            Ok(Reply::ok(
                json!({"playing":playing.is_some(),"preparing":ed.preparing_play(),"source":source,"tab_id":a.tab_id,"revision":playing.map(|(_,revision,_)|revision)}),
            ))
        }
        Command::SceneEdit(a) => Batch::new(ed, a)?.prepare(a, None)?.publish(ed, a),
        _ => unreachable!(),
    }
}

/// Stages a single history item. Model decoding and instance expansion can be
/// expensive, so this value must not retain a reference to the window or GPU.
pub(super) struct Batch {
    root: PathBuf,
    selected: crate::selection::Selection,
    staged: Tab,
    dependencies: Vec<(PathBuf, std::time::SystemTime, u64)>,
}
impl Batch {
    pub fn new(ed: &mut Editor, a: &api::SceneEdit) -> Result<Self> {
        ensure!(
            (1..=api::MAX_OPS).contains(&a.ops.len()),
            "Требуется 1–128 операций"
        );
        let root = ed.root.clone();
        let t = active(ed, a.tab_id)?;
        check(t.draft_revision(), a.expected_revision)?;
        Ok(Self {
            root,
            selected: t.selection.clone(),
            staged: t.staged(),
            dependencies: Vec::new(),
        })
    }
    pub fn heavy(&self, a: &api::SceneEdit) -> bool {
        self.staged.document.nodes.len().saturating_mul(a.ops.len()) >= 2000
            || a.ops.iter().any(|o| {
                matches!(
                    o,
                    api::SceneOp::AddInstance { .. } | api::SceneOp::AddModel { .. }
                )
            })
    }
    pub fn prepare(mut self, a: &api::SceneEdit, task: Option<&jobs::Task>) -> Result<Self> {
        if let Some(task) = task {
            task.stage("validating_scene")
        }
        for (i, op) in a.ops.iter().enumerate() {
            if let Some(task) = task {
                task.check()?
            }
            let result = (|| {
                if let api::SceneOp::AddInstance { path, .. }
                | api::SceneOp::AddModel { path, .. }
                | api::SceneOp::SetEnvironment {
                    map: Some(path), ..
                } = op
                    && !path.is_empty()
                {
                    let file = assets::existing(&self.root, path)?;
                    let m = self.root.join(&file).metadata()?;
                    self.dependencies.push((file, m.modified()?, m.len()));
                }
                edit(&mut self.staged, &self.root, op)?;
                self.staged.document.validate()
            })();
            result.map_err(|e| invalid_op(i, e))?;
            self.staged.clear_staging_history();
        }
        Ok(self)
    }
    pub fn publish(self, ed: &mut Editor, a: &api::SceneEdit) -> Result<Reply> {
        let t = active(ed, a.tab_id)?;
        check(t.draft_revision(), a.expected_revision)?;
        if t.selection != self.selected {
            return Err(reject("conflict", "Выделение изменилось во время операции"));
        }
        for (p, time, length) in self.dependencies {
            let meta = self
                .root
                .join(&p)
                .symlink_metadata()
                .map_err(|e| reject("conflict", e))?;
            if assets::is_link(&meta)
                || meta.len() != length
                || meta.modified()? != time
                || assets::existing(&self.root, &rel(&p))? != p
            {
                return Err(reject(
                    "conflict",
                    format!("Ресурс {} изменился", p.display()),
                ));
            }
        }
        let staged = self.staged;
        let before: HashMap<_, _> = t
            .document
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id, (i, n)))
            .collect();
        let mut created = vec![];
        let mut changed = vec![];
        let mut present = HashSet::new();
        for (i, n) in staged.document.nodes.iter().enumerate() {
            present.insert(n.id);
            match before.get(&n.id) {
                None => created.push(n.id),
                Some((order, old)) if *order != i || *old != n => changed.push(n.id),
                _ => {}
            }
        }
        let removed: Vec<_> = t
            .document
            .nodes
            .iter()
            .filter(|n| !present.contains(&n.id))
            .map(|n| n.id)
            .collect();
        t.commit_staged(staged);
        let mut data = tabs::summary(ed, a.tab_id)?;
        data["created_nodes"] = json!(created);
        data["changed_nodes"] = json!(changed);
        data["removed_nodes"] = json!(removed);
        Ok(Reply::ok(data))
    }
}
fn active(ed: &mut Editor, id: u64) -> Result<&mut Tab> {
    if !ed.active_scene().is_some_and(|t| t.id == id) {
        return Err(reject("wrong_tab", "Сначала активируйте нужную сцену"));
    }
    Ok(ed.tab())
}
fn find(t: &Tab, id: u64) -> Result<usize> {
    t.document
        .nodes
        .iter()
        .position(|n| n.id == id)
        .context("Узел не найден")
}
fn node(t: &mut Tab, id: u64) -> Result<&mut Node> {
    let i = find(t, id)?;
    Ok(&mut t.document.nodes[i])
}
fn inherited(t: &Tab, id: u64) -> bool {
    t.document
        .native
        .as_ref()
        .is_some_and(|s| s.is_inherited(id))
}
fn view_state(v: &crate::view::View) -> Value {
    let mode = match v.shading {
        EditorShading::Solid => "solid",
        EditorShading::Wire => "wire",
        EditorShading::Material => "material",
        EditorShading::Lit => "rendered",
    };
    json!({"position":v.camera().eye().to_array(),"target":v.camera().pivot.to_array(),"mode":mode})
}
fn set_view(work: &mut Workspace, pos: Option<Vec3>, target: Option<Vec3>) -> Result<()> {
    work.view.bind_tab(&mut work.editor);
    let mut v = work.view.camera();
    if let Some(point) = target {
        ensure!(point.is_finite(), "Недопустимая цель");
        v.pivot = point;
    }
    if let Some(p) = pos {
        let delta = v.pivot - p;
        let length = delta.length();
        ensure!(
            length.is_finite() && length > 0.001,
            "Камера совпадает с целью"
        );
        let mut camera = work.editor.tab().document.camera;
        camera.position = p.into();
        camera.yaw_degrees = delta.x.atan2(-delta.z).to_degrees();
        camera.pitch_degrees = (delta.y / length)
            .clamp(-1., 1.)
            .asin()
            .to_degrees()
            .clamp(-89.99, 89.99);
        v = crate::navigation::CameraView::from_camera(camera, length);
    }
    work.editor.tab().free_view = Some(v);
    work.view.set_free_camera(v);
    Ok(())
}

fn edit(t: &mut Tab, root: &Path, op: &api::SceneOp) -> Result<()> {
    use api::SceneOp::*;
    match *op {
        AddNode { ref name, position } => t.insert(
            checked_label(name)?,
            None,
            position.unwrap_or_default().into(),
        ),
        AddModel { ref path, position } => {
            let p = assets::existing(root, path)?;
            ensure!(astrae_assets::files::is_model(&p), "Требуется GLB или FBX");
            Assets::default().load_mesh(&root.join(&p))?;
            let name = p.file_stem().unwrap().to_string_lossy().to_string();
            t.insert(name, Some(p), position.unwrap_or_default().into());
            t.document.bind_assets(root)?;
        }
        AddInstance { ref path, position } => {
            let p = assets::existing(root, path)?;
            ensure!(native::is_source(&p), "Требуется .scene");
            let (doc, id) =
                native::instantiate(&t.document, root, &p, position.unwrap_or_default().into())?;
            t.replace_scene(doc, id);
        }
        AddLight {
            ref name,
            kind,
            position,
        } => {
            let kind = match kind {
                api::Lamp::Directional => LightKind::Directional,
                api::Lamp::Point => LightKind::Point,
                api::Lamp::Spot => LightKind::Spot,
                api::Lamp::Rect => LightKind::Rect,
            };
            t.insert_light(
                checked_label(name)?,
                kind,
                position.unwrap_or_default().into(),
            )
        }
        AddCamera { ref name, position } => {
            let mut c = t.document.camera;
            if let Some(p) = position {
                c.position = p;
            }
            t.insert_camera(c);
            if let Some(name) = name {
                let id = t.selected_node().unwrap();
                node(t, id)?.name = checked_label(name)?;
            }
        }
        Duplicate { node_id } | Delete { node_id } => {
            find(t, node_id)?;
            ensure!(
                !inherited(t, node_id),
                "Узел унаследован из вложенной сцены"
            );
            t.selection.replace(Some(Target::Node(node_id)));
            if matches!(op, Delete { .. }) {
                t.delete_selected()
            } else if t.document.native.is_some() {
                let (doc, copies) =
                    native::duplicate_branches(&t.document, root, &t.selection.roots(&t.document))?;
                t.replace_with_copies(doc, &copies);
            } else {
                t.clone_selected()
            }
        }
        Rename { node_id, ref name } => node(t, node_id)?.name = checked_label(name)?,
        SetTransform {
            node_id,
            space,
            translation,
            rotation_degrees,
            scale,
        } => {
            ensure!(
                translation.is_some() || rotation_degrees.is_some() || scale.is_some(),
                "Нет изменений Transform"
            );
            if let Some(s) = scale {
                ensure!(
                    s.into_iter()
                        .all(|n| n.is_finite() && (0.001..=1000.).contains(&n.abs())),
                    "Недопустимый масштаб"
                )
            }
            if space == api::Space::Local {
                let n = node(t, node_id)?;
                if let Some(x) = translation {
                    n.transform.translation = x
                }
                if let Some(x) = rotation_degrees {
                    n.transform.rotation_degrees = x
                }
                if let Some(x) = scale {
                    transform::write_scale(n, x.into())
                }
            } else {
                let poses = t.document.world_poses()?;
                let n = node(t, node_id)?;
                let inverse = transform::parent_matrix(n, &poses).inverse();
                if rotation_degrees.is_none() && scale.is_none() {
                    n.transform.translation =
                        inverse.transform_point3(translation.unwrap().into()).into();
                } else {
                    let world = poses[&node_id].0;
                    let (s, r) = transform::components(world, transform::scale(n));
                    let desired = Mat4::from_scale_rotation_translation(
                        scale.map_or(s, Vec3::from),
                        rotation_degrees.map_or(r, transform::rotation),
                        translation.map_or(world.w_axis.truncate(), Vec3::from),
                    );
                    tree_order::set_local_matrix(n, inverse * desired)?;
                }
            }
        }
        Reparent {
            node_id,
            position,
            target_id,
            keep_world,
        } => {
            ensure!(
                !inherited(t, node_id) && target_id.is_none_or(|id| !inherited(t, id)),
                "Нельзя перестраивать вложенную сцену"
            );
            ensure!(
                position != api::SiblingPosition::Root || target_id.is_none(),
                "У корня нет target_id"
            );
            let target = || target_id.context("Не указан target_id");
            let drop = match position {
                api::SiblingPosition::Root => Drop::Root,
                api::SiblingPosition::Inside => Drop::Inside(target()?),
                api::SiblingPosition::Before => Drop::Before(target()?),
                api::SiblingPosition::After => Drop::After(target()?),
            };
            tree_order::place_with_pose(t, node_id, drop, keep_world.unwrap_or(true))?;
        }
        SetVisibility { node_id, visible } => node(t, node_id)?.visible = visible,
        SetCamera {
            node_id,
            position,
            yaw_degrees,
            pitch_degrees,
            fov_degrees,
            near,
            far,
            active,
        } => {
            let mut c = match node_id {
                Some(id) => t.document.camera_for_node(id).context("Узел не камера")?,
                None => t.document.camera,
            };
            if let Some(v) = position {
                c.position = v
            }
            if let Some(v) = yaw_degrees {
                c.yaw_degrees = v
            }
            if let Some(v) = pitch_degrees {
                c.pitch_degrees = v
            }
            if let Some(v) = fov_degrees {
                c.fov_degrees = v
            }
            if let Some(v) = near {
                c.near = v
            }
            if let Some(v) = far {
                c.far = v
            }
            c.validate()?;
            if let Some(id) = node_id {
                node(t, id)?.camera = Some(c.into());
                if position.is_some() || yaw_degrees.is_some() || pitch_degrees.is_some() {
                    t.document
                        .set_node_camera_pose(id, c)
                        .context("Нельзя установить позу камеры")?;
                }
            } else {
                t.document.camera = c
            }
            if active == Some(true) {
                t.document.play_camera = node_id
            }
            if active == Some(false) && t.document.play_camera == node_id {
                t.document.play_camera = None
            }
        }
        SetLight {
            node_id,
            direction,
            color,
            intensity,
            range,
            shadows,
            inner_angle_degrees,
            outer_angle_degrees,
            width,
            height,
        } => {
            if let Some(id) = node_id {
                ensure!(
                    direction.is_none(),
                    "Поверните узел света через set_transform"
                );
                let l = node(t, id)?
                    .light
                    .as_mut()
                    .context("Узел не источник света")?;
                if let Some(v) = color {
                    l.color = v
                }
                if let Some(v) = intensity {
                    l.intensity = v
                }
                if let Some(v) = range {
                    l.range = v
                }
                if let Some(v) = shadows {
                    l.shadows = v
                }
                if let Some(v) = inner_angle_degrees {
                    l.inner_angle_degrees = v
                }
                if let Some(v) = outer_angle_degrees {
                    l.outer_angle_degrees = v
                }
                if let Some(v) = width {
                    l.width = v
                }
                if let Some(v) = height {
                    l.height = v
                }
            } else {
                ensure!(
                    intensity.is_none()
                        && range.is_none()
                        && shadows.is_none()
                        && inner_angle_degrees.is_none()
                        && outer_angle_degrees.is_none()
                        && width.is_none()
                        && height.is_none(),
                    "Для этих параметров нужен ID узла света"
                );
                if let Some(v) = direction {
                    t.document.light.direction = v
                }
                if let Some(v) = color {
                    t.document.light.color = v
                }
            }
        }
        SetEnvironment {
            ambient,
            ambient_color,
            exposure,
            intensity,
            rotation_degrees,
            background,
            ref map,
        } => {
            let e = &mut t.document.environment;
            if let Some(v) = ambient {
                e.ambient = v
            }
            if let Some(v) = ambient_color {
                e.ambient_color = v
            }
            if let Some(v) = exposure {
                e.exposure = v
            }
            if let Some(v) = intensity {
                e.intensity = v
            }
            if let Some(v) = rotation_degrees {
                e.rotation_degrees = v
            }
            if let Some(v) = background {
                e.background = v
            }
            if let Some(v) = map {
                e.map = if v.is_empty() {
                    None
                } else {
                    Some(assets::existing(root, v)?)
                };
                e.map_uid = None;
                t.document.bind_assets(root)?;
            }
        }
    }
    Ok(())
}
