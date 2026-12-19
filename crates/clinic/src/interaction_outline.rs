//! Shared hover transitions and compact silhouette meshes for grouped props.

use std::collections::HashMap;

use astrae_assets::Assets;
use astrae_assets::model::{ModelMesh, ModelMeshId, ModelVertex};
use astrae_render::PbrObject;
use glam::{Mat4, Vec3};

use crate::scene::{Level, SceneObject};

/// Keep the interaction immediate while the visible highlight eases in and out.
#[derive(Default, Clone, Copy)]
pub struct HoverFade(f32);

impl HoverFade {
    pub fn update(&mut self, hovered: bool, dt: f32) {
        let target = f32::from(hovered);
        let duration = if hovered { 0.12 } else { 0.18 };
        let limit = dt.max(0.0) / duration;
        self.0 += (target - self.0).clamp(-limit, limit);
    }

    pub fn alpha(self) -> f32 {
        self.0 * self.0 * (3.0 - 2.0 * self.0)
    }

    pub fn rim(self) -> [f32; 4] {
        [0.11, 0.62, 0.48, self.alpha() * 0.75]
    }

    pub fn outline(self) -> [f32; 4] {
        [0.0, 0.0, 0.0, self.alpha()]
    }
}

pub fn for_group(assets: &mut Assets, level: &Level, name: &str) -> Option<SceneObject> {
    let mut objects = level
        .groups
        .get(name)?
        .iter()
        .map(|&index| level.objects[index]);
    let first = objects.next()?;
    let transform = level.named.get(name).copied().unwrap_or(first.transform);
    let inverse = transform.inverse();
    if !inverse.is_finite() {
        return None;
    }
    let sources = std::iter::once(first)
        .chain(objects)
        .filter(|object| object.skin.is_none())
        .map(|object| (object.mesh, inverse * object.transform));
    let mesh = weld(assets, sources)?;
    Some(SceneObject {
        motion_id: None,
        mesh,
        material: first.material,
        transform,
        skin: None,
    })
}

pub fn render(object: SceneObject, fade: HoverFade) -> PbrObject<'static> {
    PbrObject::new(object.mesh, object.material, object.transform)
        .with_glow(fade.outline())
        .as_outline()
}

/// Batch static parts into one mask draw. The silhouette pass is two-sided
/// and uses positions and height only, so hard normal seams can share a vertex.
pub fn weld(
    assets: &mut Assets,
    sources: impl IntoIterator<Item = (ModelMeshId, Mat4)>,
) -> Option<ModelMeshId> {
    let mut welded = HashMap::new();
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    for (mesh, transform) in sources {
        let source = assets.model_mesh(mesh);
        let remap: Vec<u32> = source
            .vertices
            .iter()
            .map(|vertex| {
                let position = transform.transform_point3(Vec3::from_array(vertex.position));
                let key = position
                    .to_array()
                    .map(|value| (value * 100_000.0).round() as i64);
                *welded.entry(key).or_insert_with(|| {
                    let index = positions.len() as u32;
                    positions.push(position);
                    index
                })
            })
            .collect();
        for triangle in source.indices.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|i| remap[triangle[i] as usize]);
            if a != b && a != c && b != c {
                indices.extend([a, b, c]);
            }
        }
    }
    if indices.is_empty() {
        return None;
    }
    let (bottom, top, radius) = positions.iter().fold(
        (f32::INFINITY, f32::NEG_INFINITY, 0.0f32),
        |(bottom, top, radius), p| (bottom.min(p.y), top.max(p.y), radius.max(p.length())),
    );
    let height = (top - bottom).max(0.0001);
    let vertices = positions
        .into_iter()
        .map(|p| ModelVertex {
            position: p.to_array(),
            normal: Vec3::Y.to_array(),
            color: [((p.y - bottom) / height).clamp(0.0, 1.0), 0.0, 0.0, 1.0],
            ..Default::default()
        })
        .collect();
    Some(assets.add_model_mesh(ModelMesh {
        vertices,
        indices,
        radius,
        morph_targets: Vec::new(),
        default_weights: Vec::new(),
    }))
}

/// Fading borders for the exit leaf and, in the corridor, its WC sign.
#[derive(Default)]
pub struct DoorHighlight {
    panels: Vec<SceneObject>,
    fade: HoverFade,
}

impl DoorHighlight {
    pub fn prepare(assets: &mut Assets, level: &Level, room: crate::rooms::Room) -> Self {
        use crate::rooms::Room;
        let sources: &[(&str, f32, f32)] = match room {
            Room::Office => &[("EntranceDoor", 0.003, 3.0)],
            Room::Corridor => &[("WCDoor", 0.035, 4.0), ("RoomPlaque5", 0.035, 3.0)],
            Room::Toilet => &[("DoorLeaf", 0.003, 3.0)],
        };
        Self {
            panels: sources
                .iter()
                .filter_map(|&(name, clearance, width)| {
                    panel(assets, level, name, clearance, width)
                })
                .collect(),
            fade: HoverFade::default(),
        }
    }

    pub fn update(&mut self, hovered: bool, dt: f32) {
        self.fade.update(hovered, dt);
    }

    pub fn append<'a>(&self, objects: &mut Vec<PbrObject<'a>>) {
        let alpha = self.fade.alpha();
        if alpha > 0.0 {
            objects.extend(self.panels.iter().map(|panel| {
                PbrObject::new(panel.mesh, panel.material, panel.transform).with_opacity(alpha)
            }));
        }
    }
}

fn panel(
    assets: &mut Assets,
    level: &Level,
    name: &str,
    clearance: f32,
    width: f32,
) -> Option<SceneObject> {
    let transform = *level.named.get(name)?;
    let inverse = transform.inverse();
    if !inverse.is_finite() {
        return None;
    }
    // Pick the widest surface in the leaf's own frame. Knobs and lettering
    // have smaller bounds and must not move the border off the main panel.
    let bounds = level
        .groups
        .get(name)?
        .iter()
        .filter_map(|&index| {
            let object = &level.objects[index];
            let local = inverse * object.transform;
            let mesh = assets.model_mesh(object.mesh);
            let points = mesh
                .vertices
                .iter()
                .map(|vertex| local.transform_point3(Vec3::from_array(vertex.position)));
            let (min, max) = points.fold(
                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(min, max), p| (min.min(p), max.max(p)),
            );
            let size = max - min;
            (min.is_finite() && max.is_finite() && size.x > 0.08 && size.y > 0.08).then_some((
                min,
                max,
                size.x * size.y,
            ))
        })
        .max_by(|a, b| a.2.total_cmp(&b.2));
    let (min, max, _) = bounds?;
    let half = (max - min) * 0.5 + Vec3::new(-0.04, -0.04, clearance);
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (normal, u, v) in [
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
        (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
    ] {
        let first = vertices.len() as u32;
        vertices.extend([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|uv| {
            let p = (normal + u * (2.0 * uv[0] - 1.0) + v * (2.0 * uv[1] - 1.0)) * half;
            ModelVertex {
                position: p.to_array(),
                normal: normal.to_array(),
                uv,
                color: [p.y / (2.0 * half.y) + 0.5, 0.0, 0.0, 1.0],
                ..Default::default()
            }
        }));
        indices.extend([0, 1, 2, 0, 2, 3].map(|index| first + index));
    }
    let mesh = assets.add_model_mesh(ModelMesh {
        vertices,
        indices,
        radius: half.length(),
        morph_targets: Vec::new(),
        default_weights: Vec::new(),
    });
    let material = assets.add_pbr_material(astrae_assets::model::PbrMaterial {
        name: format!("{name} hover border"),
        alpha_mode: astrae_assets::model::AlphaMode::Blend,
        unlit: true,
        double_sided: true,
        hover_border_width: width,
        ..Default::default()
    });
    Some(SceneObject {
        motion_id: None,
        mesh,
        material,
        transform: transform * Mat4::from_translation((min + max) * 0.5),
        skin: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rooms::Room;

    #[test]
    fn weld_preserves_the_visible_mesh_and_builds_one_height_range_across_seams() {
        let mut assets = Assets::default();
        let add_quad = |assets: &mut Assets, normal: Vec3, u: Vec3, v: Vec3| {
            assets.add_model_mesh(ModelMesh {
                vertices: [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                    .map(|(x, y)| ModelVertex {
                        position: (normal + u * x + v * y).to_array(),
                        normal: normal.to_array(),
                        ..Default::default()
                    })
                    .to_vec(),
                indices: vec![0, 1, 2, 0, 2, 3],
                radius: 3.0f32.sqrt(),
                morph_targets: vec![],
                default_weights: vec![],
            })
        };
        let faces = [
            (Vec3::Z, Vec3::X, Vec3::Y),
            (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
            (Vec3::X, Vec3::NEG_Z, Vec3::Y),
            (Vec3::NEG_X, Vec3::Z, Vec3::Y),
            (Vec3::Y, Vec3::X, Vec3::NEG_Z),
            (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        ]
        .map(|(n, u, v)| add_quad(&mut assets, n, u, v));
        let outline = weld(&mut assets, faces.map(|mesh| (mesh, Mat4::IDENTITY))).unwrap();
        let mesh = assets.model_mesh(outline);
        assert_eq!(mesh.vertices.len(), 8);
        assert_eq!(mesh.indices.len(), 36);
        for v in &mesh.vertices {
            let pos = Vec3::from(v.position);
            assert_eq!(v.color[0], (pos.y + 1.0) * 0.5);
        }
        assert_eq!(
            assets.model_mesh(faces[0]).vertices[0].normal,
            Vec3::Z.to_array()
        );
    }

    #[test]
    fn authored_rooms_prepare_door_panels_and_fade_them_in_and_out() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        for (room, count) in [(Room::Office, 1), (Room::Corridor, 2), (Room::Toilet, 1)] {
            let level = crate::scene::load(&root.join(room.asset()), &root, &mut assets).unwrap();
            let mut door = DoorHighlight::prepare(&mut assets, &level, room);
            assert_eq!(door.panels.len(), count, "{room:?}");
            if room == Room::Corridor {
                // The plaque sits above the leaf, and both belong to the same portal.
                let plaque = &door.panels[1];
                let transform = plaque.transform;
                let center = transform.w_axis.truncate();
                let forward = transform.z_axis.truncate().normalize();
                let ray = crate::picking::Ray {
                    origin: center + forward,
                    direction: -forward,
                };
                let (index, _) = ray.level(&assets, &level).expect("WC plaque surface");
                assert!(level.groups["ToiletEntrance"].contains(&index));
            }
            let mut objects = Vec::new();
            door.append(&mut objects);
            assert!(objects.is_empty());
            door.update(true, 0.06);
            door.append(&mut objects);
            assert!(
                objects
                    .iter()
                    .all(|object| (object.opacity - 0.5).abs() < 1e-6)
            );
            door.update(true, 0.06);
            objects.clear();
            door.append(&mut objects);
            assert_eq!(objects.len(), count);
            assert!(objects.iter().all(|object| object.opacity == 1.0));
            door.update(false, 0.18);
            objects.clear();
            door.append(&mut objects);
            assert!(objects.is_empty());
        }
    }
}
