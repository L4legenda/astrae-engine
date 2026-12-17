use std::path::{Path, PathBuf};

use anyhow::Result;
use astrae_assets::{Assets, authoring::resolve_asset};
use egui::{Color32, Painter, Rect, Stroke, Vec2};
use glam::{Mat4, Vec3};

use crate::{
    editor::Editor,
    navigation::{CameraView, Pointer, aspect, project},
    preview::PreviewScene,
};

use super::View;

pub(super) struct PlacementPreview {
    path: PathBuf,
    positions: Vec<Vec3>,
    indices: Vec<u32>,
    min: Vec3,
    max: Vec3,
}

impl PlacementPreview {
    fn load(root: &Path, path: PathBuf) -> Result<Self> {
        let mut assets = Assets::default();
        let id = assets.load_mesh(&resolve_asset(root, &path)?)?;
        let mesh = assets.mesh(id);
        let positions: Vec<_> = mesh
            .vertices
            .iter()
            .map(|vertex| Vec3::from(vertex.position))
            .collect();
        let (min, max) = positions.iter().copied().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(min, max), point| (min.min(point), max.max(point)),
        );
        Ok(Self {
            path,
            positions,
            indices: mesh.indices.clone(),
            min,
            max,
        })
    }

    fn anchor(&self) -> Vec3 {
        let center = (self.min + self.max) * 0.5;
        Vec3::new(center.x, self.min.y, center.z)
    }

    fn paint(
        &self,
        painter: &Painter,
        camera: CameraView,
        rect: Rect,
        contact: Vec3,
        position: Vec3,
    ) {
        let matrix = camera.matrix(aspect(rect));
        let projection = matrix * Mat4::from_translation(position);
        let color = Color32::from_rgba_unmultiplied(255, 188, 107, 58);
        // Keep the editor responsive when dragging very large source meshes.
        if self.indices.len() <= 24_000 {
            let vertices: Vec<_> = self
                .positions
                .iter()
                .map(|position| project(projection, rect, *position))
                .collect();
            let mut mesh = egui::Mesh::default();
            for triangle in self.indices.chunks_exact(3) {
                let [Some(a), Some(b), Some(c)] = [
                    vertices[triangle[0] as usize],
                    vertices[triangle[1] as usize],
                    vertices[triangle[2] as usize],
                ] else {
                    continue;
                };
                let u = b - a;
                let v = c - a;
                if u.x * v.y - u.y * v.x >= 0. {
                    continue;
                }
                let index = mesh.vertices.len() as u32;
                for point in [a, b, c] {
                    mesh.colored_vertex(point, color);
                }
                mesh.add_triangle(index, index + 1, index + 2);
            }
            painter.add(egui::Shape::mesh(mesh));
        }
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
}

impl View {
    pub(super) fn place_asset(
        &mut self,
        ui: &egui::Ui,
        editor: &mut Editor,
        scene: &PreviewScene,
        pointer: &Pointer,
        inside: bool,
        camera: CameraView,
    ) {
        let Some(path) = editor.dragged_model.as_ref() else {
            self.placement_preview = None;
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
        let hit = scene.surface_distance(origin, ray, 200.);
        let contact = placement_contact(origin, ray, hit, self.snap);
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
            match PlacementPreview::load(&editor.root, path.clone()) {
                Ok(preview) => self.placement_preview = Some(preview),
                Err(error) => {
                    editor.dragged_model = None;
                    editor.report(Err(error));
                    return;
                }
            }
        }
        let preview = self.placement_preview.as_ref().unwrap();
        let position = contact - preview.anchor();
        if !position.is_finite() {
            return;
        }
        preview.paint(
            &ui.painter_at(self.rect),
            camera,
            self.rect,
            contact,
            position,
        );
        if pointer.released[0]
            && let Some(path) = editor.dragged_model.take()
        {
            let result = editor.add_model(path, position);
            editor.report(result);
            self.placement_preview = None;
        }
    }
}

fn placement_contact(origin: Vec3, ray: Vec3, hit: Option<f32>, snap: bool) -> Vec3 {
    let floor = -origin.y / ray.y;
    let distance = hit
        .or_else(|| (0.0..=200.).contains(&floor).then_some(floor))
        .unwrap_or(5.);
    let point = origin + ray * distance;
    if snap {
        // Preserve the contact height so snapping cannot sink the base into a surface.
        Vec3::new(
            (point.x * 4.).round() * 0.25,
            point.y,
            (point.z * 4.).round() * 0.25,
        )
    } else {
        point
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_prefers_the_surface_and_snap_preserves_its_height() {
        let origin = Vec3::new(1.12, 10., -0.37);
        let surface = placement_contact(origin, -Vec3::Y, Some(2.5), true);
        assert_eq!(surface, Vec3::new(1., 7.5, -0.25));
        let floor = placement_contact(origin, -Vec3::Y, None, false);
        assert_eq!(floor, Vec3::new(origin.x, 0., origin.z));
    }
}
