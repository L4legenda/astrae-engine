use super::*;
use egui::{Context, Event, FullOutput, Pos2, RawInput, Rect, Vec2};

struct TestPanel {
    ctx: Context,
    controls: Controls,
    history: History,
    size: Vec2,
    scale: f32,
    layout: DebugLayout,
    custom: bool,
}

impl TestPanel {
    fn new(size: [f32; 2], scale: f32) -> Self {
        let ctx = Context::default();
        panel::style(&ctx);
        let mut history = History::default();
        for i in 0..120 {
            history.push(if i == 82 {
                30.
            } else {
                16. + (i % 7) as f32 * 0.2
            });
        }
        Self {
            ctx,
            controls: Controls {
                open: true,
                ..Default::default()
            },
            history,
            size: Vec2::from(size),
            scale,
            layout: DebugLayout::Full,
            custom: false,
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size / self.scale)),
            events,
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(self.scale);
        self.ctx.run_ui(raw, |ui| {
            panel::show(
                ui.ctx(),
                &mut self.controls,
                &mut self.history,
                [self.size.x as u32, self.size.y as u32],
                "GPU · Vulkan",
                self.layout,
                &mut |ui| {
                    ui.checkbox(&mut self.custom, "Показать коллизии");
                },
            );
        })
    }

    fn center(&mut self, caption: &str) -> Pos2 {
        for _ in 0..2 {
            self.frame(vec![]).drop_without_applying_deltas();
        }
        let frame = self.frame(vec![]);
        let pos = frame
            .shapes
            .iter()
            .find_map(|s| {
                if let egui::Shape::Text(t) = &s.shape
                    && t.galley.text() == caption
                {
                    let center = t.pos + t.galley.size() * 0.5;
                    assert!(s.clip_rect.contains(center), "clipped {caption}");
                    return Some(center);
                }
                None
            })
            .unwrap_or_else(|| panic!("missing {caption}"));
        frame.drop_without_applying_deltas();
        pos
    }

    fn click(&mut self, caption: &str) {
        let pos = self.center(caption);
        self.frame(vec![Event::PointerMoved(pos)])
            .drop_without_applying_deltas();
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }])
            .drop_without_applying_deltas();
        }
    }
}

#[test]
fn labels_and_counters_have_glyphs_without_project_fonts() {
    // Also run with just `-p astrae-platform --features debug-menu`. A full
    // workspace build can pick up egui's font feature from the editor.
    let mut panel = TestPanel::new([800., 600.], 1.);
    panel.frame(vec![]).drop_without_applying_deltas();
    panel.ctx.fonts_mut(|fonts| {
        assert!(fonts.has_glyphs(&egui::FontId::proportional(14.), "ОтладкаЁ"));
        assert!(fonts.has_glyphs(&egui::FontId::monospace(21.), "0123456789.FPS"));
    });
}

#[test]
fn compact_layout_only_shows_controls_for_the_current_screen() {
    let mut menu = TestPanel::new([640., 720.], 2.);
    menu.layout = DebugLayout::Compact { playback: false };
    menu.frame(vec![]).drop_without_applying_deltas();
    let frame = menu.frame(vec![]);
    let labels: Vec<_> = frame
        .shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Text(t) = &s.shape else {
                return None;
            };
            Some(t.galley.text())
        })
        .collect();
    assert!(labels.contains(&"Отладка"));
    assert!(labels.contains(&"Показать коллизии"));
    let fps = labels
        .iter()
        .find(|s| s.ends_with(" FPS"))
        .unwrap()
        .to_string();
    for hidden in [
        "Система",
        "Игра",
        "P95, мс",
        "Пауза",
        "Шаг",
        "Сбросить замеры",
    ] {
        assert!(!labels.contains(&hidden), "unexpected {hidden}");
    }
    frame.drop_without_applying_deltas();
    menu.click(&fps);
    assert!(menu.controls.pinned);
    menu.layout = DebugLayout::Compact { playback: true };
    menu.click("Показать коллизии");
    assert!(menu.custom);
    menu.click("0.5×");
    assert_eq!(menu.controls.tick(), Tick::Run(0.5));
    menu.click("Пауза");
    assert_eq!(menu.controls.tick(), Tick::Pause);
    menu.click("Шаг");
    assert_eq!(menu.controls.tick(), Tick::Step);
    assert_eq!(menu.controls.tick(), Tick::Pause);
    menu.click("Продолжить");
    assert_eq!(menu.controls.tick(), Tick::Run(0.5));
    // A scene can return to the main menu while slowed down.
    menu.layout = DebugLayout::Compact { playback: false };
    menu.click("1×");
    assert_eq!(menu.controls.tick(), Tick::Run(1.));
    menu.layout = DebugLayout::Compact { playback: true };
    menu.click("Пауза");
    menu.click("×");
    assert!(!menu.controls.open);
    assert!(menu.controls.pinned);
    assert_eq!(menu.controls.tick(), Tick::Run(1.));
    menu.center(&fps);
    let hud = menu.frame(vec![]);
    let labels = hud.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) => Some(t.galley.text()),
        _ => None,
    });
    assert!(labels.eq([fps.as_str()]));
    hud.drop_without_applying_deltas();
}

#[test]
fn compact_playback_keeps_project_controls_in_place_on_pause() {
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let mut panel = TestPanel::new([1080., 720.], scale);
        panel.layout = DebugLayout::Compact { playback: true };
        let before = panel.center("Показать коллизии");
        panel.click("Пауза");
        let resume = panel.center("Продолжить");
        let step = panel.center("Шаг");
        assert!((resume.y - step.y).abs() < 1., "wrapped at {scale}");
        assert!(
            before.distance(panel.center("Показать коллизии")) < 1.,
            "shift at {scale}"
        );
    }
}

#[test]
fn mouse_controls_work_at_high_dpi_and_hud_does_not_run_game_widgets() {
    let mut panel = TestPanel::new([1440., 1080.], 2.);
    panel.click("Показать коллизии");
    assert!(panel.custom);
    panel.click("Система");
    assert!(panel.controls.system);
    panel.click("Игра");
    assert!(!panel.controls.system);
    panel.click("Пауза");
    assert_eq!(panel.controls.tick(), Tick::Pause);
    panel.click("Шаг");
    assert_eq!(panel.controls.tick(), Tick::Step);
    assert_eq!(panel.controls.tick(), Tick::Pause);
    panel.click("Продолжить");
    panel.click("0.5×");
    assert_eq!(panel.controls.tick(), Tick::Run(0.5));
    panel.click("FPS поверх игры");
    panel.click("Закрыть");
    assert!(!panel.controls.open && panel.controls.pinned);
    let mut history = History::default();
    history.push(20.);
    panel
        .ctx
        .run_ui(RawInput::default(), |ui| {
            panel::show(
                ui.ctx(),
                &mut panel.controls,
                &mut history,
                [640, 480],
                "",
                DebugLayout::Full,
                &mut |_| panic!("hidden widgets"),
            );
        })
        .drop_without_applying_deltas();
}

#[test]
fn panel_grows_when_scene_tools_replace_a_short_menu() {
    let mut menu = TestPanel::new([1575., 1004.], 1.5);
    for _ in 0..3 {
        menu.frame(Vec::new()).drop_without_applying_deltas();
    }
    let mut visible = false;
    for _ in 0..3 {
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, menu.size / menu.scale)),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(menu.scale);
        menu.ctx
            .run_ui(raw, |ui| {
                panel::show(
                    ui.ctx(),
                    &mut menu.controls,
                    &mut menu.history,
                    [1575, 1004],
                    "GPU",
                    DebugLayout::Full,
                    &mut |ui| {
                        ui.add_space(160.);
                        let row = ui.button("Инструменты сцены");
                        visible = ui.clip_rect().contains_rect(row.rect);
                    },
                );
            })
            .drop_without_applying_deltas();
    }
    assert!(visible);
}

#[test]
fn close_stays_accessible_on_a_short_narrow_window() {
    let mut menu = TestPanel::new([320., 230.], 1.);
    menu.click("Закрыть");
    assert!(!menu.controls.open);

    let mut compact = TestPanel::new([480., 560.], 2.);
    compact.layout = DebugLayout::Compact { playback: true };
    compact.click("2×");
    assert_eq!(compact.controls.tick(), Tick::Run(2.));
    compact.click("Пауза");
    compact.click("Шаг");
    assert_eq!(compact.controls.tick(), Tick::Step);
    compact.click("×");
    assert!(!compact.controls.open);
}

#[test]
#[ignore = "requires a graphics device"]
fn overlay_preserves_the_underlying_render_target() -> anyhow::Result<()> {
    use astrae_render::{Capture, Gpu, platform_instance};
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false))?;
    let mut panel = TestPanel::new([800., 600.], 1.);
    let mut renderer = egui_wgpu::Renderer::new(&gpu.device, Capture::FORMAT, Default::default());
    let capture = Capture::new(&gpu, 800, 600);
    for _ in 0..3 {
        let mut encoder = gpu.encoder();
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &capture.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.07,
                        g: 0.1,
                        b: 0.14,
                        a: 1.,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        gpu.queue.submit([encoder.finish()]);
        let output = panel.frame(vec![]);
        layer::render(&panel.ctx, &mut renderer, &gpu, &capture.view, output);
    }
    let mut encoder = gpu.encoder();
    capture.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let pixels = capture.rgba(&gpu)?;
    let bg = &pixels[pixels.len() - 4..];
    assert!(bg[0] > 50 && bg[2] > bg[0]);
    assert!(pixels.chunks_exact(4).filter(|px| *px != bg).count() > 50_000);
    if let Some(dir) = std::env::var_os("ASTRAE_DEBUG_MENU_TEST_DIR") {
        std::fs::write(std::path::Path::new(&dir).join("menu-800x600.rgba"), pixels)?;
    }
    Ok(())
}

#[test]
fn only_development_launches_enable_the_menu() {
    assert!(enabled(true, None));
    assert!(enabled(false, Some("1")));
    assert!(!enabled(false, None));
    assert!(!enabled(false, Some("0")));
}

#[test]
fn games_can_reserve_escape_for_widgets_without_closing_the_menu() {
    let escape = Key::Named(NamedKey::Escape);
    let mut menu = DebugMenu::default();
    assert!(!menu.controls.escape_closes(&escape));
    menu.controls.open = true;
    assert!(menu.controls.escape_closes(&escape));
    assert!(menu.controls.close_hint().contains("Esc"));

    let mut menu = menu.with_escape_for_widgets();
    assert!(!menu.controls.escape_closes(&escape));
    assert!(!menu.controls.close_hint().contains("Esc"));
    assert!(!toggle_key(
        KeyCode::Escape.into(),
        &escape,
        ModifiersState::empty(),
        false,
    ));
    menu.controls.close();
    menu.controls.open = true;
    assert!(!menu.controls.escape_closes(&escape));
}

#[test]
fn toggle_accepts_russian_english_and_physical_keys() {
    for s in ["ё", "Ё", "`", "~"] {
        assert!(toggle_key(
            KeyCode::IntlBackslash.into(),
            &Key::Character(s.into()),
            ModifiersState::SHIFT,
            false
        ));
    }
    assert!(toggle_key(
        KeyCode::Backquote.into(),
        &Key::Dead(None),
        ModifiersState::empty(),
        false
    ));
    assert!(!toggle_key(
        KeyCode::KeyT.into(),
        &Key::Character("t".into()),
        ModifiersState::empty(),
        false
    ));
    let key = Key::Character("ё".into());
    assert!(!toggle_key(
        KeyCode::Backquote.into(),
        &key,
        ModifiersState::empty(),
        true
    ));
    for modifier in [
        ModifiersState::ALT,
        ModifiersState::SUPER,
        ModifiersState::CONTROL,
    ] {
        assert!(!toggle_key(
            KeyCode::Backquote.into(),
            &key,
            modifier,
            false
        ));
    }
}

#[test]
fn single_step_does_not_unpause_or_accumulate_time() {
    let mut c = Controls {
        open: true,
        paused: true,
        step: true,
        speed: 1,
        ..Default::default()
    };
    assert_eq!(c.tick().seconds(2.), Some(1. / 60.));
    assert_eq!(c.tick().seconds(1.), None);
    c.close();
    assert_eq!(c.tick().seconds(1.), Some(0.25));
}

#[test]
fn samples_wrap_and_measure_elapsed_time_instead_of_averaging_fps() {
    let mut h = History::default();
    for v in [0., -1., f32::NAN, f32::INFINITY] {
        h.push(v);
    }
    assert!(h.summary().is_none());
    h.push(5.);
    h.push(15.);
    assert_eq!(h.summary().unwrap().fps, 100.);
    for i in 1..=120 {
        h.push(i as f32);
    }
    assert!(h.samples().eq((1..=120).map(|i| i as f32)));
    assert_eq!(h.summary().unwrap().p95, 114.);
}
