//! Shared sRGB colour plane and inspector controls for linear scene colours.
use egui::{
    Color32, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
    ecolor::{
        Hsva, gamma_from_linear, gamma_u8_from_linear_f32, linear_f32_from_gamma_u8,
        linear_from_gamma,
    },
    style::NumericColorSpace,
    vec2,
};

use super::{menu, number};
use crate::theme::{EDGE, FOCUS};

fn display(c: Hsva) -> Color32 {
    let [r, g, b] = c.to_rgb().map(|v| (v * 255.).round() as u8);
    Color32::from_rgb(r, g, b)
}

pub fn spectrum(ui: &mut Ui, c: &mut Hsva, height: f32) -> bool {
    let mut changed = false;
    let (bounds, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let plane = bounds.with_max_x(bounds.right() - 26.);
    let strip = bounds.with_min_x(bounds.right() - 18.);
    for (i, rect) in [plane, strip].into_iter().enumerate() {
        let r = ui.interact(
            rect,
            ui.scope_id().with(("spectrum", i)),
            Sense::click_and_drag(),
        );
        let label = if i == 0 {
            "Насыщенность и яркость"
        } else {
            "Цветовой тон"
        };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, r.enabled(), label));
        if r.is_pointer_button_down_on()
            && let Some(p) = r.interact_pointer_pos()
        {
            let t = ((p - rect.min) / rect.size()).clamp(Vec2::ZERO, Vec2::splat(1.));
            if i == 0 {
                c.s = t.x;
                c.v = 1. - t.y;
            } else {
                c.h = 1. - t.y;
            }
            changed = true;
        }
    }
    // Interpolate a small grid instead of uploading the whole 220px plane on drag.
    let mut mesh = egui::Mesh::default();
    for j in 0..=16 {
        for i in 0..=16 {
            let (x, y) = (i as f32 / 16., j as f32 / 16.);
            let color = display(Hsva::new(c.h, x, 1. - y, 1.));
            mesh.colored_vertex(plane.lerp_inside(vec2(x, y)), color);
            if i < 16 && j < 16 {
                let k = 17 * j + i;
                mesh.add_triangle(k, k + 1, k + 17);
                mesh.add_triangle(k + 1, k + 18, k + 17);
            }
        }
    }
    for j in 0..=6 {
        let y = j as f32 / 6.;
        let color = display(Hsva::new(1. - y, 1., 1., 1.));
        let k = mesh.vertices.len() as u32;
        mesh.colored_vertex(strip.lerp_inside(vec2(0., y)), color);
        mesh.colored_vertex(strip.lerp_inside(vec2(1., y)), color);
        if j < 6 {
            mesh.add_triangle(k, k + 1, k + 2);
            mesh.add_triangle(k + 1, k + 3, k + 2);
        }
    }
    ui.painter().add(mesh);
    let marker = plane.lerp_inside(vec2(c.s, 1. - c.v));
    ui.painter_at(plane)
        .circle_stroke(marker, 5.5, Stroke::new(2.0_f32, Color32::BLACK));
    ui.painter_at(plane)
        .circle_stroke(marker, 4., Stroke::new(1.0_f32, Color32::WHITE));
    ui.painter().rect(
        Rect::from_center_size(strip.lerp_inside(vec2(0.5, 1. - c.h)), vec2(24., 5.)),
        1.,
        Color32::WHITE,
        Stroke::new(1.0_f32, Color32::BLACK),
        StrokeKind::Inside,
    );
    changed
}

/// Scene RGB is linear. Editing a single byte should not quantize the other channels.
pub fn edit_color(ui: &mut Ui, value: &mut [f32; 3]) {
    let (rect, swatch) = ui.allocate_exact_size(ui.spacing().interact_size, Sense::click());
    swatch.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, swatch.enabled(), "Цвет"));
    let [r, g, b] = value.map(gamma_u8_from_linear_f32);
    ui.painter().rect(
        rect,
        4.,
        Color32::from_rgb(r, g, b),
        Stroke::new(
            1.0_f32,
            if swatch.hovered() || swatch.has_focus() {
                FOCUS
            } else {
                EDGE
            },
        ),
        StrokeKind::Inside,
    );
    menu::popup(&swatch)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(270.);
            let mut space = ui.style().visuals.numeric_color_space;
            ui.horizontal(|ui| {
                let linear = space == NumericColorSpace::Linear;
                if ui
                    .button(if linear {
                        "Линейный · 0–1"
                    } else {
                        "sRGB · 0–255"
                    })
                    .on_hover_text("Сменить формат значений RGB")
                    .clicked()
                {
                    space = if linear {
                        NumericColorSpace::GammaByte
                    } else {
                        NumericColorSpace::Linear
                    };
                    ui.ctx()
                        .all_styles_mut(|s| s.visuals.numeric_color_space = space);
                }
                if ui.button("Копировать RGB").clicked() {
                    ui.ctx().copy_text(if linear {
                        let [r, g, b] = *value;
                        format!("{r:.03}, {g:.03}, {b:.03}")
                    } else {
                        format!("{r}, {g}, {b}")
                    });
                }
            });
            ui.horizontal(|ui| {
                let width = (ui.available_width() - ui.spacing().item_spacing.x * 2.) / 3.;
                for (v, prefix) in value.iter_mut().zip(["R ", "G ", "B "]) {
                    match space {
                        NumericColorSpace::GammaByte => {
                            let original = gamma_u8_from_linear_f32(*v);
                            let mut byte = original;
                            let field = number::value(&mut byte, 0..=255, 1., |d| {
                                d.prefix(prefix).max_decimals(0)
                            });
                            ui.add_sized([width, 25.], field);
                            if byte != original {
                                *v = linear_f32_from_gamma_u8(byte);
                            }
                        }
                        NumericColorSpace::Linear => {
                            let field = number::value(v, 0.0..=1., 0.003, |d| {
                                d.prefix(prefix).fixed_decimals(3)
                            });
                            ui.add_sized([width, 25.], field);
                        }
                    }
                }
            });
            // Keep the chosen hue while saturation is zero, including at black.
            let id = swatch.id.with("spectrum");
            let mut hsv = ui
                .data(|d| d.get_temp::<([f32; 3], Hsva)>(id))
                .filter(|(rgb, _)| rgb == value)
                .map_or_else(|| Hsva::from_rgb(value.map(gamma_from_linear)), |(_, c)| c);
            let height = (ui.ctx().content_rect().height() - 110.).clamp(80., 196.);
            if spectrum(ui, &mut hsv, height) {
                *value = hsv.to_rgb().map(linear_from_gamma);
            }
            ui.data_mut(|d| d.insert_temp(id, (*value, hsv)));
        });
}
