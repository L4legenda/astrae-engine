//! Playback buttons and seek bar shared by the music and animation panels.
use crate::{
    mcp::inspect,
    theme::{self, DISABLED_TEXT, EDGE, FOCUS, HOVER, TEXT, WELL},
};
use egui::{
    Color32, Painter, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, pos2,
    vec2,
};

pub enum Control {
    Previous,
    Next,
    Play,
    Pause,
    Repeat,
    Sound,
    Mute,
}

impl Control {
    pub fn button(
        self,
        ui: &mut Ui,
        rect: Rect,
        id: &str,
        hint: &str,
        enabled: bool,
        active: bool,
    ) -> bool {
        use Control::*;
        let r = hit(ui, rect, id, hint, enabled).on_hover_text(hint);
        let p = ui.painter_at(rect);
        let c = rect.center();
        let hover = enabled && r.hovered();
        let main = matches!(self, Play | Pause);
        if main {
            let fill = if !enabled {
                EDGE
            } else if hover {
                Color32::from_rgb(254, 222, 166)
            } else {
                FOCUS
            };
            p.circle_filled(c, rect.width() * 0.48, fill);
        } else if hover || active {
            p.rect_filled(rect, 6., if hover { HOVER } else { theme::ACTIVE });
        }
        let fg = if !enabled {
            DISABLED_TEXT
        } else if main {
            WELL
        } else if active {
            FOCUS
        } else if hover {
            Color32::WHITE
        } else {
            TEXT
        };
        let stroke = Stroke::new(1.65_f32, fg);
        let polygon = |points: &[(f32, f32)]| {
            p.add(Shape::convex_polygon(
                points.iter().map(|&(x, y)| c + vec2(x, y)).collect(),
                fg,
                Stroke::NONE,
            ));
        };
        match self {
            Play => polygon(&[(-4.5, -7.5), (8., 0.), (-4.5, 7.5)]),
            Pause => {
                for dx in [-4., 4.] {
                    p.rect_filled(
                        Rect::from_center_size(c + vec2(dx, 0.), vec2(4., 14.)),
                        1.,
                        fg,
                    );
                }
            }
            Previous | Next => {
                let d = if matches!(self, Previous) { -1. } else { 1. };
                polygon(&[(-d * 5.7, -6.), (d * 4., 0.), (-d * 5.7, 6.)]);
                p.vline(
                    c.x + d * 5.5,
                    c.y - 6. ..=c.y + 6.,
                    Stroke::new(2.0_f32, fg),
                );
            }
            Repeat => {
                for d in [1., -1.] {
                    let points = [(-8., -0.3), (-8., -3.), (-6., -5.), (6., -5.)];
                    p.add(Shape::line(
                        points.map(|(x, y)| c + vec2(x * d, y * d)).to_vec(),
                        stroke,
                    ));
                    polygon(&[(4. * d, -8.5 * d), (8.5 * d, -5. * d), (4. * d, -1.5 * d)]);
                }
            }
            Sound | Mute => {
                polygon(&[
                    (-8., -3.),
                    (-5., -3.),
                    (-0.7, -7.),
                    (-0.7, 7.),
                    (-5., 3.),
                    (-8., 3.),
                ]);
                if matches!(self, Mute) {
                    for d in [-3., 3.] {
                        p.line_segment([c + vec2(3., d), c + vec2(9., -d)], stroke);
                    }
                } else {
                    for radius in [5., 9.] {
                        p.add(Shape::line(
                            (0..=8)
                                .map(|i| {
                                    let a = (i as f32 - 4.) * 0.188;
                                    c + vec2(a.cos() * radius - 1., a.sin() * radius)
                                })
                                .collect(),
                            stroke,
                        ));
                    }
                }
            }
        }
        focus(ui, &r);
        enabled && r.clicked()
    }
}

pub fn line(p: &Painter, r: Rect, value: f32, accent: Color32) {
    let x = r.left() + r.width() * value;
    p.rect_filled(
        Rect::from_center_size(r.center(), vec2(r.width(), 4.)),
        2.,
        Color32::from_rgb(58, 59, 69),
    );
    p.rect_filled(
        Rect::from_center_size(
            pos2((r.left() + x) * 0.5, r.center().y),
            vec2(x - r.left(), 4.),
        ),
        2.,
        accent,
    );
    p.circle_filled(pos2(x, r.center().y), 4.8, accent);
}

pub fn focus(ui: &Ui, r: &Response) {
    if theme::keyboard_focused(ui, r) {
        ui.painter().rect_stroke(
            r.rect.shrink(1.),
            5.,
            Stroke::new(1.5_f32, FOCUS),
            StrokeKind::Inside,
        );
    }
}

pub fn hit(ui: &mut Ui, rect: Rect, id: &str, hint: &str, enabled: bool) -> Response {
    let r = ui.interact(
        rect,
        ui.scope_id().with(id),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled && ui.is_enabled(), hint));
    if enabled {
        inspect::response(ui, id, "button", &r);
    }
    if enabled {
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        r
    }
}

/// A hit area larger than the visible line. Arrow keys give keyboard control
/// even when only the compressed transport is visible.
pub fn slider(
    ui: &mut Ui,
    rect: Rect,
    id: &str,
    hint: &str,
    value: f32,
    step: f32,
) -> (Response, Option<f32>) {
    let r = ui
        .interact(rect, ui.scope_id().with(id), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    r.widget_info(|| WidgetInfo::slider(ui.is_enabled(), value as f64, hint));
    inspect::response(ui, id, "slider", &r);
    let mut next = None;
    if (r.clicked() || r.dragged() || r.is_pointer_button_down_on())
        && let Some(p) = r.interact_pointer_pos()
    {
        next = Some(((p.x - rect.left()) / rect.width().max(1.)).clamp(0., 1.));
    }
    if r.has_focus() {
        ui.input_mut(|i| {
            for (key, x) in [
                (egui::Key::ArrowLeft, value - step),
                (egui::Key::ArrowRight, value + step),
                (egui::Key::Home, 0.),
                (egui::Key::End, 1.),
            ] {
                if i.consume_key(egui::Modifiers::NONE, key) {
                    next = Some(x.clamp(0., 1.));
                }
            }
        });
    }
    (r, next)
}
