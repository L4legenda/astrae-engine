use astrae_assets::Camera;
use egui::{Color32, Pos2, Rect, Stroke, TextureId, Vec2, pos2};
use glam::{Mat4, Vec3};

use crate::{
    components::button::Button,
    navigation::{ASPECT, CameraView, project},
    theme,
    transform::distance_segment,
};

pub(super) fn camera_card_rect(outer: Rect, drawer: Option<Rect>) -> Rect {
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

pub(super) fn paint_camera_card(
    ui: &mut egui::Ui,
    rect: Rect,
    image: Option<TextureId>,
    name: &str,
) -> bool {
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        9.,
        theme::PANEL,
        Stroke::new(1.0_f32, theme::EDGE),
        egui::StrokeKind::Inside,
    );
    crate::components::text::paint(
        ui,
        Rect::from_min_size(rect.min + egui::vec2(9., 6.), egui::vec2(288., 21.)),
        name,
        13.,
        theme::TEXT,
        crate::components::text::TextWrap::SingleLine,
    );
    let preview = Rect::from_min_size(rect.min + egui::vec2(9., 32.), egui::vec2(288., 162.));
    painter.rect_filled(preview, 0., Color32::BLACK);
    if let Some(image) = image {
        painter.image(image, preview, uv(), Color32::WHITE);
    }
    Button::overlay("Управление камерой")
        .show_at(
            ui,
            Rect::from_min_size(rect.min + egui::vec2(9., 201.), egui::vec2(288., 32.)),
            "pilot",
        )
        .clicked()
}

pub(super) fn uv() -> Rect {
    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))
}

pub(super) struct CameraMarker {
    origin: Pos2,
    corners: [Option<Pos2>; 4],
}

impl CameraMarker {
    pub(super) fn new(camera: Camera, matrix: Mat4, rect: Rect) -> Option<Self> {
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

    pub(super) fn segments(&self) -> impl Iterator<Item = [Pos2; 2]> + '_ {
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

    pub(super) fn bounds(&self) -> Rect {
        self.corners
            .into_iter()
            .flatten()
            .fold(
                Rect::from_two_pos(self.origin, self.origin),
                |rect, point| rect.union(Rect::from_two_pos(point, point)),
            )
            .expand(3.)
    }

    pub(super) fn hit(&self, point: Pos2) -> bool {
        self.origin.distance(point) <= 9.
            || self
                .segments()
                .any(|[a, b]| distance_segment(point, a, b) <= 7.)
    }

    pub(super) fn paint(&self, painter: &egui::Painter, selected: bool) {
        let color = if selected { theme::FOCUS } else { theme::MUTED };
        for segment in self.segments() {
            painter.line_segment(segment, Stroke::new(1.25_f32, color));
        }
    }
}
