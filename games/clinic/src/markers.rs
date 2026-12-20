//! Destination marker shown on the floor while the doctor walks to the
//! clicked point. The original uses baked hologram clips; here the marker is
//! drawn as a screen-space overlay projected from the destination world point.

use egui::{Color32, Pos2, Stroke};
use glam::{Mat4, Vec2, Vec3};

const MINT: Color32 = Color32::from_rgb(128, 242, 205);

/// Project a world-space destination to screen pixels. Returns `None` behind
/// the camera or far outside the viewport.
pub fn project(view_projection: Mat4, world: Vec3, width: f32, height: f32) -> Option<Vec2> {
    let clip = view_projection * world.extend(1.0);
    if clip.w <= 0.01 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if ndc.x.abs() > 1.25 || ndc.y.abs() > 1.25 {
        return None;
    }
    Some(Vec2::new(
        (ndc.x * 0.5 + 0.5) * width,
        (0.5 - ndc.y * 0.5) * height,
    ))
}

pub fn draw(ctx: &egui::Context, view_projection: Mat4, destination: Vec2, time: f32) {
    let screen = ctx.content_rect();
    let scale = (screen.width() / 1920.0).min(screen.height() / 1080.0);
    if scale <= 0.0 {
        return;
    }
    let world = Vec3::new(destination.x, 0.04, destination.y);
    let Some(point) = project(view_projection, world, screen.width(), screen.height()) else {
        return;
    };
    let center = Pos2::new(point.x, point.y);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("destination_marker"),
    ));
    // Expanding safe-zone rings.
    for ring in 0..3 {
        let phase = (time * 0.7 + ring as f32 / 3.0).fract();
        let radius = (20.0 + 44.0 * phase) * scale;
        let alpha = ((1.0 - phase) * (1.0 - phase) * 190.0) as u8;
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(
                1.8 * scale,
                Color32::from_rgba_unmultiplied(MINT.r(), MINT.g(), MINT.b(), alpha),
            ),
        );
    }
    painter.circle_stroke(
        center,
        42.0 * scale,
        Stroke::new(
            1.2 * scale,
            Color32::from_rgba_unmultiplied(MINT.r(), MINT.g(), MINT.b(), 90),
        ),
    );
    // Two chevrons drifting down towards the point.
    for index in 0..2 {
        let phase = (time * 1.1 + index as f32 * 0.5).fract();
        let y = center.y - (74.0 - 26.0 * phase) * scale;
        let half = 14.0 * scale;
        let height = 9.0 * scale;
        let alpha = ((1.0 - phase) * 235.0) as u8;
        let color = Color32::from_rgba_unmultiplied(MINT.r(), MINT.g(), MINT.b(), alpha);
        let left = Pos2::new(center.x - half, y);
        let tip = Pos2::new(center.x, y + height);
        let right = Pos2::new(center.x + half, y);
        painter.line_segment([left, tip], Stroke::new(3.0 * scale, color));
        painter.line_segment([tip, right], Stroke::new(3.0 * scale, color));
    }
    painter.circle_filled(center, 3.4 * scale, MINT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_projects_to_the_screen_center_when_ahead() {
        let eye = Vec3::new(0.0, 2.0, 6.0);
        let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        let projection = Mat4::perspective_rh(60.0f32.to_radians(), 16.0 / 9.0, 0.05, 100.0);
        let point = project(projection * view, Vec3::ZERO, 1280.0, 720.0)
            .expect("origin is in front of the camera");
        assert!((point.x - 640.0).abs() < 1.0);
        assert!((point.y - 360.0).abs() < 1.0);
    }
}
