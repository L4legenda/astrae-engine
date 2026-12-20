use super::*;
use egui::{Context, Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2, vec2};
use std::time::{Duration, Instant};

fn settle(p: &mut Picker) {
    let start = Instant::now();
    while p.loading.is_some() {
        p.poll();
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn example(kind: FormKind) -> (tempfile::TempDir, Picker) {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "Полярная ночь/assets",
        "Орбита/assets",
        "Музыка",
        "Концепты",
        "Архив",
        "Острова/assets",
        "Текстуры",
    ] {
        fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    fs::write(dir.path().join("Орбита").join(FILE_NAME), "{}").unwrap();
    fs::write(dir.path().join("memo.txt"), "memo").unwrap();
    let mut p = Picker::new(kind, "", dir.path(), &Recents::default());
    settle(&mut p);
    (dir, p)
}

#[test]
fn browsing_filters_files_and_preserves_the_project() {
    let (dir, mut p) = example(FormKind::Open);
    assert_eq!(p.dir.entries.len(), 7);
    assert!(p.dir.entries[..3].iter().all(|e| e.kind == Kind::Project));
    assert!(p.choice().is_none());
    let project = dir.path().join("Полярная ночь");
    p.load(project.clone(), false, false);
    settle(&mut p);
    assert_eq!(p.choice(), Some(project.clone()));
    assert!(!project.join(FILE_NAME).exists());
    assert!(!project.join("AGENTS.md").exists());
    p.load(p.history.last().unwrap().clone(), true, false);
    settle(&mut p);
    assert!(p.history.is_empty());
    assert_eq!(p.dir.path, dir.path());
    let file = dir.path().join("Орбита").join(FILE_NAME);
    p.load(file.clone(), false, false);
    settle(&mut p);
    assert_eq!(p.choice(), Some(file));
}

#[test]
fn create_only_makes_a_single_new_folder_and_failed_navigation_is_recoverable() {
    let (dir, mut p) = example(FormKind::Create);
    p.creating = Some("../bad".into());
    p.create_folder();
    assert!(p.error.is_some() && p.loading.is_none());
    p.creating = Some("Архив".into());
    p.create_folder();
    settle(&mut p);
    assert!(p.error.is_some());
    assert_eq!(p.creating.as_deref(), Some("Архив"));
    assert_eq!(p.dir.path, dir.path());
    p.creating = Some("Сцены".into());
    p.create_folder();
    settle(&mut p);
    let path = dir.path().join("Сцены");
    assert!(path.is_dir());
    assert_eq!(p.choice(), Some(path.clone()));
    p.load(dir.path().join("memo.txt"), false, false);
    settle(&mut p);
    assert!(p.error.is_some() && p.choice().is_none());
    assert_eq!(p.dir.path, path);
    p.load(dir.path().join("Орбита"), false, false);
    settle(&mut p);
    assert!(p.dir.entries.iter().all(|e| e.kind == Kind::Folder));
    assert!(p.error.is_none());
}

fn render_frame(
    ctx: &Context,
    p: &mut Picker,
    size: Vec2,
    scale: f32,
    events: Vec<Event>,
) -> (egui::FullOutput, Outcome) {
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(scale);
    let mut result = Outcome::Pending;
    let out = ctx.run_ui(input, |ui| {
        result = p.show(ui.ctx());
    });
    (out, result)
}

fn frame(
    ctx: &Context,
    p: &mut Picker,
    size: Vec2,
    scale: f32,
    events: Vec<Event>,
) -> (egui::FullOutput, Outcome) {
    let (mut out, outcome) = render_frame(ctx, p, size, scale, events);
    out.textures_delta.clear();
    (out, outcome)
}

#[test]
fn keyboard_opens_filtered_folder_and_escape_cancels() {
    let (dir, mut p) = example(FormKind::Open);
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let size = vec2(740., 510.);
    let key = |key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    p.query = "орБИТ".into();
    for _ in 0..5 {
        frame(&ctx, &mut p, size, 1., vec![]);
    }
    frame(&ctx, &mut p, size, 1., vec![key(Key::ArrowDown)]);
    assert_eq!(p.choice(), Some(dir.path().join("Орбита")));
    frame(&ctx, &mut p, size, 1., vec![key(Key::Enter)]);
    settle(&mut p);
    assert_eq!(p.choice(), Some(dir.path().join("Орбита").join(FILE_NAME)));
    assert!(matches!(
        frame(&ctx, &mut p, size, 1., vec![key(Key::Escape)]).1,
        Outcome::Cancel
    ));
}

#[test]
fn pointer_selects_a_project_and_confirms_its_folder() {
    let (dir, mut p) = example(FormKind::Open);
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let size = vec2(840., 525.);
    let click = |p: &mut Picker, name: &str| {
        for _ in 0..6 {
            frame(&ctx, p, size, 1., vec![]);
        }
        let out = frame(&ctx, p, size, 1., vec![]).0;
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {name}"));
        frame(&ctx, p, size, 1., vec![Event::PointerMoved(pos)]);
        let mut action = Outcome::Pending;
        for pressed in [true, false] {
            action = frame(
                &ctx,
                p,
                size,
                1.,
                vec![Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                }],
            )
            .1;
        }
        action
    };
    assert!(matches!(click(&mut p, "Орбита"), Outcome::Pending));
    let expected = dir.path().join("Орбита");
    assert_eq!(p.choice(), Some(expected.clone()));
    assert!(matches!(click(&mut p,"Выбрать"),Outcome::Choose(path) if path==expected));
}

#[test]
#[ignore = "requires a graphics device"]
fn picker_gpu() {
    use astrae_render::{Capture, Gpu, platform_instance};
    let (_dir, mut p) = example(FormKind::Open);
    // Use stable demo paths so a screenshot never includes the developer's home directory.
    p.dir.path = PathBuf::from(r"G:\Проекты");
    p.address = p.dir.path.display().to_string();
    p.places = vec![
        Place {
            icon: Icon::Box,
            title: "Проекты".into(),
            path: p.dir.path.clone(),
        },
        Place {
            icon: Icon::Person,
            title: "Личная папка".into(),
            path: "Home".into(),
        },
        Place {
            icon: Icon::Monitor,
            title: "Рабочий стол".into(),
            path: "Desktop".into(),
        },
        Place {
            icon: Icon::File,
            title: "Документы".into(),
            path: "Documents".into(),
        },
        Place {
            icon: Icon::Down,
            title: "Загрузки".into(),
            path: "Downloads".into(),
        },
        Place {
            icon: Icon::Monitor,
            title: "Диск C:".into(),
            path: "C:\\".into(),
        },
        Place {
            icon: Icon::Monitor,
            title: "Диск G:".into(),
            path: "G:\\".into(),
        },
    ];
    for e in &mut p.dir.entries {
        e.path = p.dir.path.join(&e.name);
    }
    p.selected = Some(0);
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    for (title, points, scale) in [
        ("picker", vec2(1000., 660.), 1.),
        ("compact", vec2(620., 435.), 1.5),
        ("narrow", vec2(448., 410.), 1.),
    ] {
        let ctx = Context::default();
        crate::theme::style(&ctx);
        let mut renderer = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
        crate::effects::install_buttons(&mut renderer, &gpu.device, format, false);
        let mut jobs = Vec::new();
        for _ in 0..24 {
            let (out, _) = render_frame(&ctx, &mut p, points, scale, vec![]);
            let _ = crate::effects::upload_textures(&mut renderer, &gpu, out.textures_delta);
            jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
        }
        let size = [(points.x * scale) as u32, (points.y * scale) as u32];
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: scale,
        };
        let target = Capture::new(&gpu, size[0], size[1]);
        let mut encoder = gpu.encoder();
        let buffers =
            renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            renderer.render(&mut pass, &jobs, &screen);
        }
        target.copy(&mut encoder);
        gpu.queue
            .submit(buffers.into_iter().chain([encoder.finish()]));
        let pixels = target.rgba(&gpu).unwrap();
        assert!(
            pixels
                .chunks_exact(4)
                .filter(|p| p[0] > 165 && p[1] > 100)
                .count()
                > 300
        );
        if let Some(out) = std::env::var_os("ASTRAE_BROWSER_PREVIEW_DIR") {
            image::save_buffer(
                PathBuf::from(out).join(format!("{title}.png")),
                &pixels,
                size[0],
                size[1],
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
}
