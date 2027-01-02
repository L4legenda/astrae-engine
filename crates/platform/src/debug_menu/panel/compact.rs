//! Lightweight controls for players that put their own tools first.
use super::{Controls, GOLD, History, MINT, MUTED, SPEEDS};
use egui::{
    Align, Atom, Button, Color32, Layout, RichText, Role, Shape, Stroke, Ui, WidgetInfo, vec2,
};

pub(super) fn header(ui: &mut Ui, controls: &mut Controls, history: &mut History) {
    ui.horizontal(|ui| {
        let narrow = ui.available_width() < 206.;
        if controls.paused {
            ui.label(RichText::new("На паузе").strong().size(16.).color(GOLD));
        } else {
            ui.label(RichText::new("Отладка").strong().size(16.));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().button_padding = vec2(5., 2.);
            ui.spacing_mut().item_spacing.x = 4.;
            let close = ui
                .add_sized(
                    [26., 26.],
                    Button::new(RichText::new("×").size(20.)).frame_when_inactive(false),
                )
                .on_hover_text(controls.close_hint());
            close.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Закрыть"));
            if close.clicked() {
                controls.close();
            }

            let pinned = controls.pinned;
            let summary = history.summary();
            let fps = summary.map_or_else(|| "—".into(), |s| format!("{:.0}", s.fps));
            let text = RichText::new(if narrow { fps } else { format!("{fps} FPS") })
                .monospace()
                .color(if pinned { GOLD } else { MINT });
            let button = Button::selectable(pinned, (text, pin(pinned)));
            let response = ui.add(button);
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, pinned, "FPS поверх игры")
            });
            if response.clicked() {
                controls.pinned = !pinned;
            }
            response.on_hover_ui(|ui| {
                ui.label(if pinned {
                    "Убрать счётчик после закрытия"
                } else {
                    "Закрепить FPS поверх игры"
                });
                if let Some(s) = summary {
                    ui.weak(format!("{:.0} FPS · {:.1} мс на кадр", s.fps, s.average));
                }
            });
        });
    });
}

fn pin(pinned: bool) -> Atom<'static> {
    Atom::paint(vec2(12., 14.), move |ui, args| {
        let p = args.rect.center();
        let color = if pinned { GOLD } else { MUTED };
        let stroke = Stroke::new(1.3, color);
        let points = [
            (-2., -5.),
            (2., -5.),
            (2., -1.),
            (4., 1.),
            (-4., 1.),
            (-2., -1.),
        ]
        .map(|(x, y)| p + vec2(x, y));
        if pinned {
            ui.painter()
                .rect_filled(egui::Rect::from_two_pos(points[0], points[2]), 0., color);
            ui.painter().add(Shape::convex_polygon(
                points[2..].to_vec(),
                color,
                Stroke::NONE,
            ));
        }
        ui.painter()
            .line_segment([p + vec2(-3., -5.), p + vec2(3., -5.)], stroke);
        ui.painter()
            .add(Shape::closed_line(points.to_vec(), stroke));
        ui.painter()
            .line_segment([p + vec2(0., 1.), p + vec2(0., 5.)], stroke);
    })
}

fn transport_icon(paused: bool, color: Color32) -> Atom<'static> {
    Atom::paint(vec2(11., 12.), move |ui, args| {
        let p = args.rect.center();
        if paused {
            ui.painter().add(Shape::convex_polygon(
                vec![p + vec2(-4., -5.), p + vec2(5., 0.), p + vec2(-4., 5.)],
                color,
                Stroke::NONE,
            ));
        } else {
            for x in [-2.5, 2.5] {
                ui.painter()
                    .line_segment([p + vec2(x, -5.), p + vec2(x, 5.)], Stroke::new(2.5, color));
            }
        }
    })
}

pub(super) fn playback(ui: &mut Ui, controls: &mut Controls) {
    ui.scope(|ui| {
        let width = ui.available_width();
        ui.spacing_mut().button_padding = vec2(6., 5.);
        ui.spacing_mut().item_spacing.x = 4.;
        let paused = controls.paused;
        let narrow = width < 222.;
        // Reserve exactly one row for time controls at normal widths. Fractional
        // display scales round button widths independently in a wrapped layout.
        if narrow {
            toggle_pause(ui, controls, width);
        }
        ui.horizontal(|ui| {
            if !narrow {
                let fraction = if paused { 0.56 } else { 0.36 };
                toggle_pause(ui, controls, width * fraction);
            }
            if paused {
                if ui
                    .add_sized([ui.available_width(), 29.], Button::new("Шаг"))
                    .on_hover_text("Продвинуть симуляцию на 1/60 с")
                    .clicked()
                {
                    controls.step = true;
                }
            } else {
                let cell = (ui.available_width() - 2. * ui.spacing().item_spacing.x) / 3.;
                for i in [2, 0, 3] {
                    let speed = Button::selectable(controls.speed == i, SPEEDS[i].1);
                    if ui
                        .add_sized([cell, 29.], speed)
                        .on_hover_text(if i == 0 {
                            "Обычная скорость"
                        } else {
                            "Скорость игры"
                        })
                        .clicked()
                    {
                        controls.speed = i;
                    }
                }
            }
        });
    });
}

fn toggle_pause(ui: &mut Ui, controls: &mut Controls, width: f32) {
    let paused = controls.paused;
    let caption = if paused {
        "Продолжить"
    } else {
        "Пауза"
    };
    let button = Button::new((transport_icon(paused, GOLD), caption));
    if ui
        .add_sized([width, 29.], button)
        .on_hover_text("При закрытии панели пауза снимается")
        .clicked()
    {
        controls.paused = !paused;
        controls.step = false;
    }
}
