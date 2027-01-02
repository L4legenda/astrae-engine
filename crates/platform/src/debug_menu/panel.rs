mod compact;

use super::{Controls, DebugLayout, History, SPEEDS, stats::SAMPLES};
use egui::{
    Align, Color32, Context, Frame, Layout, RichText, Sense, Shape, Stroke, Ui, pos2, vec2,
};

const INK: Color32 = Color32::from_rgb(241, 238, 230);
const MUTED: Color32 = Color32::from_rgb(172, 174, 188);
const GOLD: Color32 = Color32::from_rgb(232, 195, 137);
const MINT: Color32 = Color32::from_rgb(121, 205, 172);
const LINE: Color32 = Color32::from_rgb(54, 54, 63);
const SURFACE: Color32 = Color32::from_rgb(17, 18, 23);
const WELL: Color32 = Color32::from_rgb(10, 12, 15);

pub(super) fn style(ctx: &Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.global_style_mut(|s| {
        s.animation_time = 0.08;
        s.spacing.item_spacing = vec2(7., 7.);
        s.spacing.interact_size.y = 26.;
        s.spacing.button_padding = vec2(9., 5.);
        let v = &mut s.visuals;
        v.override_text_color = Some(INK);
        v.selection.bg_fill = Color32::from_rgb(79, 63, 40);
        v.selection.stroke = Stroke::new(1., GOLD);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 39, 47);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(57, 51, 42);
        v.widgets.hovered.bg_stroke = Stroke::new(1., GOLD);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1., LINE);
    });
}

fn frame() -> Frame {
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1., LINE))
        .inner_margin(13)
        .corner_radius(10)
}

pub(super) fn show(
    ctx: &Context,
    controls: &mut Controls,
    history: &mut History,
    size: [u32; 2],
    adapter: &str,
    layout: DebugLayout,
    game_ui: &mut impl FnMut(&mut Ui),
) {
    let screen = ctx.content_rect();
    if !controls.open {
        let speed = if controls.speed == 0 {
            ""
        } else {
            SPEEDS[controls.speed].1
        };
        let summary = if controls.pinned {
            history.summary()
        } else {
            None
        };
        let caption = match summary {
            Some(s) if matches!(layout, DebugLayout::Compact { .. }) => {
                format!("{:.0} FPS  {speed}", s.fps)
            }
            Some(s) => format!("{:.0} FPS    {:.1} мс   {speed}", s.fps, s.average),
            None => speed.to_owned(),
        };
        if !caption.is_empty() {
            egui::Area::new(egui::Id::unique("astrae_debug_hud"))
                .fixed_pos(screen.min + vec2(10., 10.))
                .interactable(false)
                .show(ctx, |ui| {
                    frame().inner_margin(7).show(ui, |ui| {
                        ui.label(RichText::new(caption.trim()).monospace().color(MINT));
                    });
                });
        }
        return;
    }

    let max_width = match layout {
        DebugLayout::Full => 360.,
        DebugLayout::Compact { .. } => 252.,
    };
    let width = (screen.width() - 54.).clamp(165., max_width);
    egui::Area::new(egui::Id::unique("astrae_debug"))
        .accessible_name("Отладка Astrae")
        .movable(true)
        .constrain_to(screen)
        .fade_in(false)
        .default_pos(screen.min + vec2(14., 14.))
        .show(ctx, |ui| {
            // The project section can grow when a scene replaces the main menu.
            // Use the viewport, not the previous content height, as its limit.
            ui.set_max_size(vec2(width + 28., (screen.height() - 28.).max(100.)));
            frame().show(ui, |ui| {
                ui.set_width(width);
                if let DebugLayout::Compact { .. } = layout {
                    compact::header(ui, controls, history);
                } else {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Отладка").strong().size(18.));
                        if width >= 245. {
                            let (label, color) = if controls.paused {
                                ("На паузе", GOLD)
                            } else {
                                ("Запущено", MINT)
                            };
                            ui.label(RichText::new(label).size(12.).color(color));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button("Закрыть")
                                .on_hover_text(controls.close_hint())
                                .clicked()
                            {
                                controls.close();
                            }
                        });
                    });
                    ui.separator();
                }
                egui::ScrollArea::vertical()
                    .max_height(ui.available_height().max(50.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        // Reserve space for the scroll bar on short windows.
                        ui.set_width(ui.available_width());
                        if let DebugLayout::Compact { playback } = layout {
                            if playback || controls.paused || controls.speed != 0 {
                                compact::playback(ui, controls);
                            }
                            ui.separator();
                            ui.push_id("project", |ui| game_ui(ui));
                            return;
                        }
                        metrics(ui, history);
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut controls.pinned, "FPS поверх игры")
                                .on_hover_text("Оставить FPS и время кадра после закрытия меню");
                            if ui.button("Сбросить замеры").clicked() {
                                *history = History::default();
                            }
                        });
                        ui.separator();
                        simulation(ui, controls);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut controls.system, false, "Игра");
                            ui.selectable_value(&mut controls.system, true, "Система");
                        });
                        if controls.system {
                            ui.label(RichText::new("Видеокарта и графический API").color(MUTED));
                            ui.label(adapter);
                            ui.label(format!("Окно   {} × {} пикс.", size[0], size[1]));
                            ui.label(format!(
                                "Масштаб интерфейса   {:.0} %",
                                ctx.pixels_per_point() * 100.
                            ));
                            ui.label(format!("Кадров в выборке   {}", history.samples().count()));
                        } else {
                            ui.push_id("project", |ui| game_ui(ui));
                        }
                    });
            });
        });
}

fn simulation(ui: &mut Ui, controls: &mut Controls) {
    ui.horizontal_wrapped(|ui| {
        let label = if controls.paused {
            "Продолжить"
        } else {
            "Пауза"
        };
        if ui
            .button(RichText::new(label).color(GOLD))
            .on_hover_text("Закрытие меню возобновит симуляцию")
            .clicked()
        {
            controls.paused = !controls.paused;
            controls.step = false;
        }
        if ui
            .add_enabled(controls.paused, egui::Button::new("Шаг"))
            .on_hover_text("Один такт симуляции (1/60 с)")
            .clicked()
        {
            controls.step = true;
        }
        if ui
            .button("Вернуть 1×")
            .on_hover_text("Снять паузу и вернуть скорость 1×")
            .clicked()
        {
            controls.paused = false;
            controls.step = false;
            controls.speed = 0;
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Скорость").color(MUTED));
        for i in [1, 2, 0, 3] {
            ui.selectable_value(&mut controls.speed, i, SPEEDS[i].1);
        }
    });
}

fn metrics(ui: &mut Ui, history: &mut History) {
    let data = history.summary();
    let narrow = ui.available_width() < 258.;
    let captions = if narrow {
        ["FPS", "мс", "P95"]
    } else {
        ["FPS", "Кадр, мс", "P95, мс"]
    };
    ui.columns(3, |columns| {
        for (i, col) in columns.iter_mut().enumerate() {
            let value = data.map_or_else(
                || "—".to_owned(),
                |m| match i {
                    0 => format!("{:.0}", m.fps),
                    1 => format!("{:.1}", m.average),
                    _ => format!("{:.1}", m.p95),
                },
            );
            col.spacing_mut().item_spacing.y = 0.;
            col.label(RichText::new(captions[i]).size(12.).color(MUTED))
                .on_hover_text(
                    [
                        "Кадров в секунду за последние 120 кадров",
                        "Среднее время между кадрами",
                        "95 % кадров заняли не больше этого времени",
                    ][i],
                );
            col.label(
                RichText::new(value)
                    .monospace()
                    .size(if narrow { 16. } else { 21. })
                    .color(if i == 0 { MINT } else { INK }),
            );
        }
    });
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 5., WELL);
    let bounds = rect.shrink(4.);
    let max_ms = history.samples().fold(33.333_f32, f32::max);
    let y = |ms: f32| bounds.bottom() - bounds.height() * (ms / max_ms);
    let guide = y(1000. / 60.);
    p.hline(bounds.x_range(), guide, Stroke::new(1., LINE));
    let samples: Vec<_> = history.samples().collect();
    let dx = bounds.width() / (SAMPLES - 1) as f32;
    let points = samples
        .iter()
        .enumerate()
        .map(|(i, &ms)| pos2(bounds.right() - (samples.len() - 1 - i) as f32 * dx, y(ms)))
        .collect();
    p.add(Shape::line(points, Stroke::new(1.5, MINT)));
    if let Some(pos) = response.hover_pos() {
        let behind = ((bounds.right() - pos.x) / dx).round() as usize;
        if let Some(ms) = samples.iter().rev().nth(behind) {
            p.circle_filled(pos2(bounds.right() - behind as f32 * dx, y(*ms)), 3., GOLD);
            response.on_hover_text(format!(
                "{ms:.2} мс · {:.0} FPS\nОриентир — 16,7 мс (60 FPS)",
                1000. / ms
            ));
        }
    }
}
