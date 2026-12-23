use crate::{theme, view::View as SceneView};
use egui::{Event, Modifiers, PointerButton};
use std::{fs, path::PathBuf, time::Instant};

struct Harness {
    ctx: egui::Context,
    editor: Editor,
    studio: Studio,
    shell: crate::ui::Shell,
    view: SceneView,
    logo: egui::TextureHandle,
    dims: [u32; 2],
    workspace: Rect,
    dpi: f32,
    time: f64,
    updates: egui::TexturesDelta,
    _project: tempfile::TempDir,
}
fn pointer(p: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        // Input-only tests never submit the accumulated texture deltas.
        self.updates.clear();
    }
}

impl Harness {
    fn new(width: u32, height: u32, edit: bool) -> Self {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join("assets");
        fs::create_dir_all(root.join("models")).unwrap();
        fs::write(
            root.join("models/crate.glb"),
            include_bytes!("../../../assets/crate.glb"),
        )
        .unwrap();
        let pixels = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba(
                if x < width / 9 || x > width * 8 / 9 || y < height / 16 || y > height * 15 / 16 {
                    [0; 4]
                } else if y < height / 2 {
                    [71, 188, 163, 255]
                } else {
                    [71, 188, 163, 175]
                },
            )
        });
        pixels.save(root.join("b-transparent.png")).unwrap();
        let mut editor = Editor::new(project.path(), project.path().join("player")).unwrap();
        editor.project = "Astrae Editor".into();
        let ctx = egui::Context::default();
        theme::style(&ctx);
        editor.poll_images(&ctx);
        editor.open_image("b-transparent.png".into(), edit).unwrap();
        let logo = ctx.load_texture(
            "Astrae",
            egui::ColorImage::from_rgba_unmultiplied([48, 48], theme::LOGO),
            egui::TextureOptions::LINEAR,
        );
        let mut h = Self {
            _project: project,
            ctx,
            editor,
            shell: Default::default(),
            studio: Default::default(),
            view: Default::default(),
            logo,
            dims: [1280, 900],
            workspace: Rect::NOTHING,
            dpi: 1.,
            time: 0.,
            updates: Default::default(),
        };
        h.ready();
        h
    }
    fn ready(&mut self) {
        let until = Instant::now() + Duration::from_secs(15);
        while self.editor.images.current().is_some_and(|t| t.busy()) {
            self.editor.poll_images(&self.ctx);
            assert!(
                Instant::now() < until,
                "timed out while loading or saving {:?}",
                self.editor.status
            );
            std::thread::yield_now();
        }
        if let Some(tab) = self.editor.images.current() {
            assert!(tab.error.is_none(), "{:?}", tab.error);
        }
    }
    fn id(&self) -> u64 {
        self.editor.images.active.unwrap()
    }
    fn page(&mut self) -> &mut Page {
        let id = self.id();
        self.studio.pages.get_mut(&id).unwrap()
    }
    fn book(&mut self) -> &mut Book {
        self.editor
            .images
            .current_mut()
            .unwrap()
            .book
            .as_mut()
            .unwrap()
    }
    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 1. / 60.;
        let [w, h] = self.dims;
        let modifiers = events
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::Key { modifiers, .. }
                | Event::PointerButton { modifiers, .. }
                | Event::MouseWheel { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let mut input = egui::RawInput {
            time: Some(self.time),
            focused: !events.contains(&Event::WindowFocused(false)),
            events: std::iter::once(Event::ModifiersChanged(modifiers))
                .chain(events)
                .collect(),
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(w as f32, h as f32) / self.dpi,
            )),
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(self.dpi);
        self.editor.poll_images(&self.ctx);
        let mut frame = self.ctx.run_ui(input, |ui| {
            theme::track_focus(&self.ctx);
            self.studio.begin_frame(&self.ctx, &mut self.editor);
            if self.editor.dialog.is_none() && !self.studio.modal(&self.editor) {
                crate::ui::shortcuts(
                    &self.ctx,
                    &mut self.editor,
                    &mut self.view,
                    &Default::default(),
                );
            }
            egui::Panel::top("chrome")
                .exact_size(52.)
                .frame(theme::chrome(CHROME).inner_margin(egui::Margin::symmetric(12, 4)))
                .show_separator_line(false)
                .show(ui, |ui| {
                    crate::components::panel::PanelBackground::chrome()
                        .stars(crate::effects::StarPanel::Header)
                        .paint(ui, ui.max_rect().expand2(egui::vec2(13., 5.)));
                    let rect = ui.clip_rect();
                    theme::horizon(
                        ui.painter(),
                        Rect::from_min_size(
                            rect.left_bottom() - vec2(0., 1.),
                            vec2(rect.width(), 1.),
                        ),
                    );
                    crate::ui::title_bar::title_contents(
                        ui,
                        &mut self.editor,
                        &mut self.view,
                        self.logo.id(),
                        false,
                    );
                });
            egui::Panel::bottom("status")
                .exact_size(theme::FOOT)
                .frame(egui::Frame::NONE)
                .show_separator_line(false)
                .show(ui, |ui| {
                    crate::ui::footer::footer(
                        ui,
                        &mut self.editor,
                        &mut self.shell,
                        &Default::default(),
                    );
                });
            let drawer = self.shell.bottom_drawer(
                &self.ctx,
                ui.available_rect_before_wrap(),
                &mut self.editor,
                &self.view,
            );
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    self.workspace = ui.available_rect_before_wrap();
                    self.studio.show(ui, &mut self.editor, drawer);
                });
            crate::ui::dialogs::show(&self.ctx, &mut self.editor, &mut self.view);
        });
        self.updates
            .append(std::mem::take(&mut frame.textures_delta));
        frame
    }
    fn idle(&mut self) {
        for _ in 0..4 {
            self.frame(vec![]);
        }
    }
    fn click(&mut self, pt: Pos2) {
        self.frame(vec![Event::PointerMoved(pt)]);
        self.frame(vec![pointer(pt, true)]);
        self.frame(vec![pointer(pt, false)]);
    }
}
#[test]
fn captured_stroke_updates_the_document_once_and_survives_reopening() {
    let mut h = Harness::new(256, 256, true);
    h.idle();
    h.studio.tools.colors[0] = [1., 0., 0., 1.];
    let initial = h.book().live.revision;
    let center = pos2(543., 462.);
    h.frame(vec![pointer(pos2(300., 462.), true)]);
    h.frame(vec![
        Event::PointerMoved(center),
        Event::PointerMoved(center + vec2(30., 0.)),
    ]);
    h.frame(vec![pointer(center + vec2(50., 0.), false)]);
    let pixel = |doc: &PhotoDocument| {
        doc.composite_region(astrae_paint::geom::Rect::new(128, 128, 129, 129))
            .pixels
    };
    assert_eq!(pixel(&h.book().live), vec![255, 0, 0, 255]);
    h.book().live.undo();
    assert_eq!(h.book().live.revision, initial);
    h.book().live.redo();
    let id = h.id();
    h.editor.save_image(id, None).unwrap();
    h.ready();
    assert!(!h.book().dirty());
    let source = h.editor.root.join("b-transparent.png");
    assert_eq!(
        pixel(&Book::open(&source).unwrap().live),
        vec![255, 0, 0, 255]
    );
    assert_eq!(
        image::open(source)
            .unwrap()
            .to_rgba8()
            .get_pixel(128, 128)
            .0,
        [255, 0, 0, 255]
    );
}

#[test]
fn toolbar_rail_and_animation_controls_do_not_paint() {
    let mut h = Harness::new(256, 256, true);
    h.idle();
    let initial = h.book().live.revision;
    h.click(pos2(86., 322.));
    assert!(h.studio.tools.size() > 24.);
    h.click(pos2(86., 603.));
    assert!(h.studio.tools.opacity < 0.6);
    h.click(pos2(28., 287.));
    assert_eq!(h.studio.tools.tool, Tool::Eraser);
    h.click(pos2(201., 73.));
    assert!(h.page().animation.visible);
    h.idle();
    h.click(pos2(717., 696.));
    assert_eq!(h.book().count(), 2);
    assert_eq!(h.book().revision(0), initial);
    assert!(!h.book().live.can_undo());
}

#[test]
fn frame_controls_cannot_close_a_smart_object_while_editing_its_contents() {
    let mut h = Harness::new(64, 64, true);
    h.book().insert(true).unwrap();
    h.idle();
    h.click(pos2(201., 73.));
    h.book()
        .live
        .layer_command("layer.smartObjects.convertToSmartObject", json!({}))
        .unwrap();
    h.book()
        .live
        .layer_command("layer.smartObjects.editContents", json!({}))
        .unwrap();
    let child = h.book().live.document.id;
    h.idle();
    h.click(pos2(201., 73.));
    h.click(pos2(717., 696.));
    assert_eq!(h.book().live.document.id, child);
    assert_eq!(h.book().count(), 2);
    assert!(h.book().live.editing_smart());
    h.click(pos2(1132., 279.));
    assert!(!h.book().live.editing_smart());
    h.idle();
    h.click(pos2(717., 696.));
    assert_eq!(h.book().count(), 3);
}

#[test]
fn long_timeline_scrolls_to_selection_and_plays_across_the_loop() {
    let mut h = Harness::new(32, 32, true);
    for _ in 1..256 {
        h.book().insert(true).unwrap();
    }
    h.idle();
    h.click(pos2(201., 73.));
    assert!(h.page().animation.visible);
    for _ in 0..50 {
        h.frame(vec![]);
    }
    let visible = h.page().animation.visible_range();
    assert!(visible.len() < 12 && visible.contains(&255), "{visible:?}");
    h.click(pos2(344., 696.));
    assert!(h.page().animation.playing);
    let until = Instant::now() + Duration::from_secs(10);
    while h.book().current() != 0 {
        h.frame(vec![]);
        assert!(Instant::now() < until);
    }
    h.click(pos2(344., 696.));
    assert!(!h.page().animation.playing);
    for _ in 0..50 {
        h.frame(vec![]);
    }
    assert!(h.page().animation.visible_range().contains(&0));
    h.click(pos2(387., 758.));
    assert_eq!(h.book().current(), 1);
    h.click(pos2(201., 73.));
    assert!(h.page().animation.ready(0));
}

#[test]
fn a_layer_effect_can_be_previewed_cancelled_and_accepted_as_one_step() {
    let mut h = Harness::new(128, 128, true);
    h.idle();
    let original = h.book().live.revision;
    let open = |h: &mut Harness| {
        let id = h.id();
        let panel = &mut h.studio.pages.get_mut(&id).unwrap().panels;
        let doc = &mut h
            .editor
            .images
            .current_mut()
            .unwrap()
            .book
            .as_mut()
            .unwrap()
            .live;
        assert!(
            panel
                .open_command(doc, "layer.layerStyle.dropShadow")
                .is_none()
        );
        h.idle();
    };
    open(&mut h);
    assert_ne!(h.book().live.revision, original);
    h.frame(vec![Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert_eq!(h.book().live.revision, original);
    open(&mut h);
    h.frame(vec![Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert_eq!(h.book().live.active_layer().unwrap().effects.items.len(), 1);
    h.book().live.undo();
    assert_eq!(h.book().live.revision, original);
}

#[test]
fn glb_drop_is_a_transparent_editable_layer_with_undo_and_native_round_trip() {
    let mut h = Harness::new(192, 192, true);
    h.idle();
    let before = h.book().live.revision;
    h.editor.dragged_model = Some("models/crate.glb".into());
    let pt = pos2(543., 462.);
    h.frame(vec![Event::PointerMoved(pt), pointer(pt, false)]);
    h.editor.dragged_model = None;
    h.wait_for_model();
    let layer = h.book().live.active_layer().unwrap();
    let value = astrae_paint::ModelReference::read(layer).unwrap();
    assert_eq!(value.asset, "models/crate.glb");
    assert!(value.uid.is_some());
    let surface = layer.surface().unwrap();
    assert_eq!(surface.rgba(0, 0)[3], 0.);
    assert!(surface.rgba(96, 96)[3] > 0.9);
    h.frame(vec![pointer(pt, true)]);
    h.frame(vec![Event::PointerMoved(pt + vec2(15., 5.))]);
    h.frame(vec![pointer(pt + vec2(15., 5.), false)]);
    h.wait_for_model();
    let after = astrae_paint::ModelReference::read(h.book().live.active_layer().unwrap()).unwrap();
    assert_eq!(after.center, [value.center[0] + 15., value.center[1] + 5.]);
    h.editor.save_image(h.id(), None).unwrap();
    h.ready();
    let book = Book::open(&h.editor.root.join("b-transparent.png")).unwrap();
    assert_eq!(
        astrae_paint::ModelReference::read(book.live.active_layer().unwrap()).as_ref(),
        Some(&after)
    );
    h.book().live.undo();
    h.book().live.undo();
    assert_eq!(h.book().live.revision, before);
}
impl Harness {
    fn drag_reference(&mut self, from: Pos2, to: Pos2) {
        self.frame(vec![Event::PointerMoved(from), pointer(from, true)]);
        self.frame(vec![Event::PointerMoved(from.lerp(to, 0.5))]);
        let until = Instant::now() + Duration::from_secs(12);
        while self.page().pose.live.is_none() {
            self.frame(vec![]);
            assert!(
                Instant::now() < until,
                "no live 3D preview · {:?}",
                self.page().notice
            );
            std::thread::yield_now();
        }
        self.frame(vec![Event::PointerMoved(to)]);
    }
    #[track_caller]
    fn wait_for_model(&mut self) {
        let started = Instant::now();
        let until = started + Duration::from_secs(15);
        while self.page().pose.busy() || self.page().pose.pending() {
            self.frame(vec![]);
            std::thread::sleep(Duration::from_millis(2));
            assert!(
                Instant::now() < until,
                "3D layer still pending after {:?} for {:?}: {:?}",
                started.elapsed(),
                self.editor.images.current().unwrap().path,
                self.studio.pages[&self.id()].notice,
            );
        }
        assert!(self.page().notice.is_none(), "{:?}", self.page().notice);
        self.idle();
    }
}

fn image_renderer() -> impl FnMut(&mut Harness, &str, Vec<Event>) -> image::RgbaImage {
    use astrae_render::{Capture, Gpu, platform_instance};
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
    crate::effects::install_buttons(&mut renderer, &gpu.device, format, false);
    crate::effects::install_stars(&mut renderer, &gpu.device, format);
    crate::effects::ui_material::install(&mut renderer, &gpu.device, format);
    photo::install(&mut renderer, &gpu.device, format);
    let directory = std::env::var_os("ASTRAE_IMAGE_QA_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/image-qa"));
    fs::create_dir_all(&directory).unwrap();
    move |h: &mut Harness, name: &str, events: Vec<Event>| {
        let size = h.dims;
        let mut events = Some(events);
        let mut jobs = vec![];
        let deadline = Instant::now() + Duration::from_secs(10);
        for iteration in 0.. {
            let output = h.frame(events.take().unwrap_or_default());
            jobs = h.ctx.tessellate(output.shapes, output.pixels_per_point);
            if iteration >= 4 && !h.page().image.composing() {
                break;
            }
            assert!(Instant::now() < deadline, "waiting for {name}");
            std::thread::yield_now();
        }
        let retired =
            crate::effects::upload_textures(&mut renderer, &gpu, std::mem::take(&mut h.updates));
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: h.dpi,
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
        let image =
            image::RgbaImage::from_raw(size[0], size[1], target.rgba(&gpu).unwrap()).unwrap();
        for id in retired {
            renderer.free_texture(&id);
        }
        // GPU tests capture several full Retina frames. Skip adaptive PNG
        // filtering in debug builds without changing any of the sampled pixels.
        let mut png = Vec::new();
        image
            .write_with_encoder(PngEncoder::new_with_quality(
                &mut png,
                CompressionType::Fast,
                FilterType::Up,
            ))
            .unwrap();
        fs::write(directory.join(format!("{name}.png")), png).unwrap();
        image
    }
}

#[test]
#[ignore = "requires a graphics device"]
fn gpu_image_workspace() {
    let mut render = image_renderer();
    let mut h = Harness::new(300, 900, false);
    let root = h.editor.root.clone();
    fs::write(root.join("a-landscape.SVG"),r##"<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900">
        <rect width="1600" height="900" fill="#193544"/><circle cx="1160" cy="300" r="120" fill="#e8b76a"/>
        <path d="M0 860 420 250 1120 900H0ZM950 900 1460 410 1600 570V900" fill="#13444a"/>
        <path d="M0 900 710 510 1180 900" fill="#356e6c"/></svg>"##).unwrap();
    fs::write(root.join("c-broken.png"), b"broken").unwrap();
    fs::write(root.join("readme.txt"), b"cards").unwrap();
    h.editor.refresh().unwrap();
    h.editor.project = "Astrae Editor".into();
    h.editor.browser.visible = true;
    h.shell.drawer_progress = 1.;
    h.idle();
    let until = Instant::now() + Duration::from_secs(5);
    while !h
        .shell
        .drawer
        .preview_finished(std::path::Path::new("c-broken.png"))
    {
        h.frame(vec![]);
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
    render(&mut h, "00-gallery", vec![]);
    h.click(pos2(515., 612.));
    h.click(pos2(515., 612.));
    h.ready();
    assert_eq!(
        h.editor.images.current().unwrap().path,
        PathBuf::from("a-landscape.SVG")
    );
    assert!(!h.editor.images.current().unwrap().editing);
    h.editor.browser.visible = true;
    h.shell.drawer_progress = 1.;
    h.idle();
    h.time += 0.6; // Separate double clicks on successive openings of the drawer.
    h.click(pos2(701., 600.));
    h.click(pos2(701., 600.));
    h.ready();
    assert_eq!(
        h.editor.images.current().unwrap().path,
        PathBuf::from("b-transparent.png")
    );
    assert!(!h.editor.images.current().unwrap().editing);
    assert!(!root.join("b-transparent.png.pastrae").exists());
    h.editor.close_image(
        h.editor
            .images
            .tabs
            .iter()
            .find(|tab| tab.path.ends_with("a-landscape.SVG"))
            .unwrap()
            .id,
    );
    h.shell.drawer_progress = 0.;
    h.idle();
    let fit = render(&mut h, "01-view", vec![]);
    assert!(fit.get_pixel(640, 340).0[1] > 150, "canvas is missing");
    h.editor.browser.visible = true;
    h.shell.drawer_progress = 1.;
    h.idle();
    h.time += 0.6;
    h.click(pos2(775., 637.));
    h.ready();
    assert!(
        h.editor.images.current().unwrap().editing,
        "pencil should open directly in edit mode"
    );
    h.shell.drawer_progress = 0.;
    h.idle();
    h.book().live.add_layer();
    h.studio.tools.colors[0] = [1., 0., 0., 1.];
    let pt = pos2(543., 462.);
    let photo = render(
        &mut h,
        "02-edit",
        vec![
            Event::PointerMoved(pt),
            pointer(pt, true),
            pointer(pt, false),
        ],
    );
    assert!(photo.get_pixel(543, 462).0[0] > 210, "no brush on canvas");
    assert!(photo.get_pixel(1156, 161).0[1] > 150, "no live navigator");
    render(
        &mut h,
        "03-palette",
        vec![
            Event::PointerMoved(pos2(20., 795.)),
            pointer(pos2(20., 795.), true),
            pointer(pos2(20., 795.), false),
        ],
    );
    let key = |key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    render(&mut h, "04-layers", vec![key(Key::Escape)]);
    let id = h.id();
    h.book().live.select(0, false, false);
    let doc = &h
        .editor
        .images
        .current()
        .unwrap()
        .book
        .as_ref()
        .unwrap()
        .live;
    h.studio
        .pages
        .get_mut(&id)
        .unwrap()
        .panels
        .open_command(doc, "layer.layerStyle.dropShadow");
    render(&mut h, "05-shadow", vec![]);
    render(&mut h, "06-undo", vec![key(Key::Escape)]);
    h.book().insert(true).unwrap();
    h.page().animation.toggle();
    let until = Instant::now() + Duration::from_secs(10);
    while !h.page().animation.ready(2) {
        h.frame(vec![]);
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
    render(&mut h, "07-frames", vec![]);
    h.page().animation.toggle();
    let untouched = h.book().live.revision;
    h.key(Key::I, Modifiers::NONE);
    let pipette = render(
        &mut h,
        "20-pipette",
        vec![Event::PointerMoved(pos2(550., 263.))],
    );
    let [r, g, b, _] = pipette.get_pixel(578, 291).0;
    assert!(r < 90 && g > 172 && b > 150, "missing pipette swatch");
    assert_eq!(h.book().live.revision, untouched);
    h.book()
        .live
        .layer_command(
            "select.rect",
            json!({"x":100,"y":200,"width":110,"height":110}),
        )
        .unwrap();
    render(&mut h, "08-selection", vec![key(Key::M)]);
    h.dims = [1920, 1350];
    h.dpi = 1.5;
    render(&mut h, "09-dpi", vec![key(Key::B)]);
    h.dims = [1280, 900];
    h.dpi = 1.;
    h.click(pos2(312., 74.));
    render(&mut h, "10-brush", vec![]);
    h.frame(vec![key(Key::Escape)]);
    h.idle();
    image::RgbaImage::from_fn(480, 320, |x, y| {
        image::Rgba(if (100..340).contains(&x) && (70..250).contains(&y) {
            [55, 121, 217, 255]
        } else {
            [0; 4]
        })
    })
    .save(h.editor.root.join("layer-ux.png"))
    .unwrap();
    h.editor.open_image("layer-ux.png".into(), true).unwrap();
    h.ready();
    h.idle();
    h.studio.tools.choose(Tool::Transform);
    let id = h.id();
    let page = h.studio.pages.get_mut(&id).unwrap();
    let doc = &h.editor.images.get(id).unwrap().book.as_ref().unwrap().live;
    page.transform.start(doc, &mut page.notice);
    let before = doc.revision;
    let end = pt + vec2(93., 39.);
    h.frame(vec![Event::PointerMoved(pt), pointer(pt, true)]);
    h.frame(vec![Event::PointerMoved(end)]);
    let until = Instant::now() + Duration::from_secs(10);
    while h.page().transform.live(vec2(480., 320.)).is_none() {
        h.frame(vec![]);
        assert!(
            Instant::now() < until,
            "no live preview · {:?}",
            h.page().notice
        );
    }
    let projected = render(&mut h, "14-transform", vec![]);
    assert_eq!(h.book().live.revision, before);
    assert!(projected.get_pixel(445, 460).0[2] < 80);
    assert!(projected.get_pixel(692, 460).0[2] > 160);
    h.frame(vec![pointer(end, false)]);
    while h.editor.images.current().unwrap().pending {
        h.frame(vec![]);
        assert!(Instant::now() < until);
    }
    render(&mut h, "15-final", vec![key(Key::Enter)]);
    assert_ne!(h.book().live.revision, before);
    h.book().live.undo();
    assert_eq!(h.book().live.revision, before);
    h.studio.tools.choose(Tool::Brush);
    image::RgbaImage::from_pixel(512, 512, image::Rgba([245, 245, 245, 255]))
        .save(h.editor.root.join("box.png"))
        .unwrap();
    h.editor.open_image("box.png".into(), true).unwrap();
    h.ready();
    h.idle();
    h.editor.dragged_model = Some("models/crate.glb".into());
    h.frame(vec![Event::PointerMoved(pt), pointer(pt, false)]);
    h.editor.dragged_model = None;
    h.wait_for_model();
    let before = h.book().live.revision;
    let to = pt + vec2(82., -32.);
    h.drag_reference(pt, to);
    let moving = render(&mut h, "16-moving", vec![]);
    assert_eq!(h.book().live.revision, before);
    assert!(moving.get_pixel(715, 425).0[1] < 220);
    assert!(moving.get_pixel(417, 432).0[1] > 227);
    h.frame(vec![pointer(to, false)]);
    h.wait_for_model();
    let still = render(&mut h, "17-still", vec![]);
    assert_ne!(h.book().live.revision, before);
    compare_rasters(&moving, &still, 500..770, 320..550);
    let box_id = h.id();
    h.key(Key::Z, Modifiers::CTRL);
    assert_eq!(h.book().live.revision, before);
    h.key(Key::Z, Modifiers::CTRL);
    h.editor.close_image(box_id);
    assert!(h.editor.images.get(box_id).is_none());
    if let Some(model) = std::env::var_os("ASTRAE_IMAGE_QA_MODEL") {
        let name = "models/actor.glb";
        fs::copy(model, h.editor.root.join(name)).unwrap();
        image::RgbaImage::from_pixel(700, 700, image::Rgba([245, 245, 245, 255]))
            .save(h.editor.root.join("pose.png"))
            .unwrap();
        h.editor.open_image("pose.png".into(), true).unwrap();
        h.ready();
        h.idle();
        h.editor.dragged_model = Some(name.into());
        h.frame(vec![Event::PointerMoved(pt), pointer(pt, false)]);
        h.editor.dragged_model = None;
        h.wait_for_model();
        render(&mut h, "11-model", vec![]);
        render(&mut h, "12-rig", vec![key(Key::P)]);
        assert!(h.page().pose.posing, "test model should be rigged");
        h.click(pos2(383., 792.));
        h.wait_for_model();
        render(&mut h, "13-posed", vec![]);
        let (_, _, _, wrist) = h.pose_controls();
        let target = wrist + vec2(61., -76.);
        let idle = h.book().live.revision;
        h.drag_reference(wrist, target);
        let moving = render(&mut h, "18-ik", vec![]);
        assert_eq!(h.book().live.revision, idle);
        h.frame(vec![pointer(target, false)]);
        h.wait_for_model();
        let fixed = render(&mut h, "19-arm", vec![]);
        compare_rasters(&moving, &fixed, 440..670, 250..684);
        let posed = h.book().live.revision;
        assert_ne!(posed, idle);
        h.key(Key::Z, Modifiers::CTRL);
        assert_eq!(h.book().live.revision, idle);
        h.key(Key::Z, Modifiers::CTRL | Modifiers::SHIFT);
        assert_eq!(h.book().live.revision, posed);
        let reference =
            astrae_paint::ModelReference::read(h.book().live.active_layer().unwrap()).unwrap();
        assert!(!reference.joints.is_empty(), "preset did not affect pose");
        h.editor.save_image(h.id(), None).unwrap();
        h.ready();
        let book = Book::open(&h.editor.root.join("pose.png")).unwrap();
        assert_eq!(
            astrae_paint::ModelReference::read(book.live.active_layer().unwrap()).as_ref(),
            Some(&reference)
        );
    }
    if let Some(path) = std::env::var_os("ASTRAE_IMAGE_QA_EXAMPLE") {
        use astrae_assets::images::companion;
        let path = Path::new(&path);
        let name = path.file_name().unwrap();
        let mut demo = Harness::new(128, 128, false);
        demo.editor.images.tabs.clear();
        demo.editor.images.active = None;
        let target = demo.editor.root.join(name);
        fs::copy(path, &target).unwrap();
        fs::copy(companion(path), companion(&target)).unwrap();
        demo.editor.open_image(name.into(), true).unwrap();
        demo.ready();
        demo.studio.tools.choose(Tool::Move);
        demo.idle();
        demo.click(pos2(201., 73.));
        assert!(demo.page().animation.visible);
        let deadline = Instant::now() + Duration::from_secs(40);
        let n = demo.book().count();
        assert!(n > 1);
        while !demo.page().animation.ready(n.min(24)) {
            demo.frame(vec![]);
            assert!(Instant::now() < deadline, "preparing animation previews");
            std::thread::yield_now();
        }
        let first = render(&mut demo, "21-orbit", vec![Event::PointerGone]);
        let frame = demo.book().current();
        demo.click(pos2(344., 696.));
        assert!(demo.page().animation.playing);
        for _ in 0..16 {
            if demo.book().current() != frame {
                break;
            }
            demo.frame(vec![]);
        }
        assert_ne!(demo.book().current(), frame);
        let next = render(&mut demo, "22-playback", vec![Event::PointerGone]);
        assert_ne!(
            image::imageops::crop_imm(&first, 210, 180, 650, 465).to_image(),
            image::imageops::crop_imm(&next, 210, 180, 650, 465).to_image()
        );
        demo.click(pos2(344., 696.));
        assert!(!demo.page().animation.playing);
        assert!(!demo.book().dirty());
    }
}

impl Harness {
    fn wait_for_close(&mut self, id: u64) {
        let until = Instant::now() + Duration::from_secs(15);
        while self.editor.images.get(id).is_some() {
            self.frame(vec![]);
            assert!(
                Instant::now() < until,
                "did not close after save · {}",
                self.editor.status
            );
        }
    }
}

#[test]
fn save_and_close_while_adding_model_waits_for_pixels_even_if_tab_is_inactive() {
    let mut h = Harness::new(240, 240, true);
    h.idle();
    h.editor.dragged_model = Some("models/crate.glb".into());
    let pt = pos2(543., 462.);
    h.frame(vec![Event::PointerMoved(pt), pointer(pt, false)]);
    h.editor.dragged_model = None;
    let id = h.id();
    assert!(h.editor.images.get(id).unwrap().pending);
    h.editor.close_image(id);
    assert!(matches!(
        h.editor.dialog.take(),
        Some(crate::editor::Dialog::ConfirmClose { .. })
    ));
    h.editor
        .save_image(id, Some(crate::editor::CloseRequest::Tab(id)))
        .unwrap();
    h.editor.activate(0);
    h.wait_for_close(id);
    let book = Book::open(&h.editor.root.join("b-transparent.png")).unwrap();
    let layer = book.live.active_layer().unwrap();
    assert!(astrae_paint::ModelReference::read(layer).is_some());
    assert!(layer.surface().unwrap().rgba(120, 120)[3] > 0.9);
}

#[test]
fn save_uses_the_last_transform_in_flight_and_does_not_apply_twice() {
    let mut h = Harness::new(256, 256, true);
    h.idle();
    let id = h.id();
    h.studio.tools.choose(Tool::Transform);
    let doc = &h.editor.images.get(id).unwrap().book.as_ref().unwrap().live;
    let page = h.studio.pages.get_mut(&id).unwrap();
    page.transform.start(doc, &mut page.notice);
    assert!(page.transform.active(), "{:?}", page.notice);
    let start = pos2(543., 462.);
    let end = start + vec2(18., 0.);
    h.frame(vec![Event::PointerMoved(start), pointer(start, true)]);
    h.frame(vec![Event::PointerMoved(start + vec2(5., 0.))]);
    h.frame(vec![Event::PointerMoved(end), pointer(end, false)]);
    h.editor
        .save_image(id, Some(crate::editor::CloseRequest::Tab(id)))
        .unwrap();
    h.wait_for_close(id);
    let image = image::open(h.editor.root.join("b-transparent.png"))
        .unwrap()
        .to_rgba8();
    assert_eq!(image.get_pixel(39, 120)[3], 0);
    assert_eq!(image.get_pixel(47, 120)[3], 255);
}

impl Harness {
    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }
}

#[cfg(unix)]
#[test]
fn image_shortcuts_save_and_cook_only_changes_before_starting_the_scene() {
    use astrae_assets::images;
    use std::os::unix::fs::PermissionsExt;
    let mut h = Harness::new(32, 48, true);
    h.idle();
    let player = h._project.path().join("player");
    let seen = player.with_extension("args");
    fs::write(
        &player,
        r#"#!/bin/sh
set -eu
test "$1" = "--scene" && test -f "$2"
test "$3" = "--asset-root"
set -- "$4"/.astrae-engine/cooked/*.pastraeb
test "$#" -eq 2 && test -s "$1" && test -s "$2" || exit 1
printf 'ready' > "$0.args"
exec sleep 60
"#,
    )
    .unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o755)).unwrap();
    let source = h.editor.root.join("b-transparent.png");
    let second = h.editor.root.join("c.png");
    fs::copy(&source, &second).unwrap();
    Book::open(&second).unwrap();
    let launch = |h: &mut Harness, built: usize, reused: usize| {
        h.key(Key::F5, Modifiers::NONE);
        let until = Instant::now() + Duration::from_secs(10);
        while fs::read(&seen).unwrap_or_default() != b"ready" {
            h.frame(vec![]);
            assert!(
                h.editor.playing() && Instant::now() < until,
                "{}",
                h.editor.status
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            h.editor.status,
            format!("Собрано изображений · {built}   Без изменений · {reused}")
        );
        h.key(Key::F5, Modifiers::NONE);
        assert!(!h.editor.playing());
        fs::remove_file(&seen).unwrap();
    };
    launch(&mut h, 2, 0);
    launch(&mut h, 0, 2);
    h.book().live.fill(0, 0, [0., 1., 0., 1.]).unwrap();
    h.key(Key::F5, Modifiers::NONE);
    assert!(!h.editor.playing());
    assert!(h.editor.status.contains("Сохраните"), "{}", h.editor.status);
    h.key(Key::S, Modifiers::MAC_CMD | Modifiers::COMMAND);
    h.ready();
    assert!(!h.book().dirty());
    assert_eq!(
        image::open(&source).unwrap().to_rgba8().get_pixel(0, 0).0,
        [0, 255, 0, 255]
    );
    launch(&mut h, 1, 1);
    assert_eq!(
        images::playback(&source)
            .unwrap()
            .unwrap()
            .frame(0)
            .unwrap()
            .get_pixel(0, 0)
            .0,
        [0, 255, 0, 255]
    );
    h.book().insert(false).unwrap();
    h.key(Key::S, Modifiers::CTRL);
    h.ready();
    launch(&mut h, 1, 1);
    assert_eq!(
        images::playback(&source)
            .unwrap()
            .unwrap()
            .info()
            .frames
            .len(),
        2
    );
}

#[test]
fn gallery_uses_visible_search_then_the_source_folder_and_remembers_dpi_and_pan() {
    let mut h = Harness::new(320, 280, false);
    let path = h.editor.root.join("b-transparent.png");
    for name in ["a.png", "c-transparent.png", "d.png"] {
        fs::copy(&path, h.editor.root.join(name)).unwrap();
    }
    h.editor.refresh().unwrap();
    h.dims = [2560, 1800];
    h.dpi = 2.;
    h.idle();
    let first = h.id();
    let dims = vec2(320., 280.);
    let canvas = Rect::from_min_max(pos2(0., 52. + BAR), pos2(1280., 900. - theme::FOOT - INFO));
    let picture = |h: &mut Harness| h.page().view.picture(canvas, dims);
    assert_eq!(picture(&mut h).size(), dims / 2.);
    let anchor = picture(&mut h).center() + vec2(40., 28.);
    let before = canvas::point(picture(&mut h), dims, anchor);
    h.frame(vec![
        Event::PointerMoved(anchor),
        Event::MouseWheel {
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0., 1.),
            modifiers: Modifiers::NONE,
        },
    ]);
    let zoomed = picture(&mut h);
    assert_eq!(zoomed.size(), dims * 1.25 / 2.);
    assert!(canvas::point(zoomed, dims, anchor).distance(before) < 1.);
    h.key(Key::B, Modifiers::NONE);
    h.editor.browser.query = "transparent".into();
    h.key(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(h.id(), first, "search should exclude a.png");
    h.key(Key::ArrowRight, Modifiers::NONE);
    h.ready();
    assert_eq!(
        h.editor.images.current().unwrap().path,
        PathBuf::from("c-transparent.png")
    );
    h.editor.browser.enter("models".into());
    h.key(Key::ArrowLeft, Modifiers::NONE);
    h.ready();
    assert_eq!(h.id(), first);
    assert_eq!(picture(&mut h), zoomed);
    assert_eq!(h.page().view.backdrop, 1);
    h.frame(vec![Event::PointerGone]);
    h.key(Key::Equals, Modifiers::NONE);
    assert_eq!(picture(&mut h).width(), zoomed.width() * 1.25);
    h.key(Key::Num1, Modifiers::NONE);
    assert_eq!(picture(&mut h).size(), dims / 2.);
    h.key(Key::ArrowLeft, Modifiers::NONE);
    h.ready();
    assert_eq!(
        h.editor.images.current().unwrap().path,
        PathBuf::from("a.png")
    );
}

fn compare_rasters(
    a: &image::RgbaImage,
    b: &image::RgbaImage,
    x: std::ops::Range<u32>,
    y: std::ops::Range<u32>,
) {
    let mut error = 0u64;
    for j in y.clone() {
        for i in x.clone() {
            for c in 0..3 {
                error += a.get_pixel(i, j)[c].abs_diff(b.get_pixel(i, j)[c]) as u64;
            }
        }
    }
    let mean = error as f64 / (x.len() * y.len() * 3) as f64;
    assert!(
        mean < 6.,
        "mean preview error was {mean:.2} levels per channel"
    );
}

#[test]
fn slider_keyboard_and_pipette_do_not_paint_and_esc_restores_size() {
    let mut h = Harness::new(256, 256, true);
    h.idle();
    let start = h.book().live.revision;
    h.click(pos2(86., 322.));
    let size = h.studio.tools.size();
    h.key(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(h.studio.tools.size(), size - 1.);
    let pt = pos2(528., 400.);
    let previous = h.studio.tools.colors[0];
    let m = Modifiers::ALT;
    let alt = |down| Event::PointerButton {
        pos: pt,
        button: PointerButton::Primary,
        pressed: down,
        modifiers: m,
    };
    h.key(Key::I, Modifiers::NONE);
    h.frame(vec![Event::PointerMoved(pt)]);
    assert_eq!(h.studio.tools.colors[0], previous);
    h.key(Key::B, Modifiers::NONE);
    h.frame(vec![alt(true)]);
    h.frame(vec![alt(false)]);
    assert_eq!(h.studio.tools.tool, Tool::Brush);
    assert_eq!(
        h.studio.tools.colors[0].map(|c| (c * 255.).round() as u8),
        [71, 188, 163, 255]
    );
    let size = h.studio.tools.size();
    let shift = |pos| {
        vec![
            Event::PointerMoved(pos),
            Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Trackpad,
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::ZERO,
                modifiers: Modifiers::SHIFT,
            },
        ]
    };
    h.frame(shift(pt));
    h.frame(shift(pt + vec2(22., 0.)));
    assert!(h.studio.tools.size() > size);
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.studio.tools.size(), size);
    assert_eq!(h.book().live.revision, start);
    assert!(!h.book().live.can_undo());
}

#[test]
fn paint_across_workspace_boundaries_and_unfocused_release_keep_one_undo_step() {
    let mut h = Harness::new(128, 128, true);
    h.idle();
    let start = h.book().live.revision;
    h.studio.tools.colors[0] = [1., 0., 0., 1.];
    let a = pos2(190., 462.);
    let b = pos2(1110., 462.);
    h.frame(vec![Event::PointerMoved(a), pointer(a, true)]);
    h.frame(vec![Event::PointerMoved(pos2(543., 462.))]);
    h.frame(vec![Event::PointerMoved(b), Event::PointerGone]);
    h.frame(vec![pointer(b, false), Event::PointerGone]);
    let row = h
        .book()
        .live
        .composite_region(astrae_paint::geom::Rect::new(0, 63, 128, 64));
    assert!(
        row.pixels
            .chunks_exact(4)
            .all(|pixel| pixel[0] > 230 && pixel[1] < 25)
    );
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.book().live.revision, start);
    h.click(a);
    assert!(
        h.book().live.can_redo(),
        "a mark entirely outside the image should not clear redo"
    );
}

#[test]
fn gradient_acts_only_inside_the_selection_and_preview_is_reversible() {
    let mut h = Harness::new(256, 256, true);
    h.idle();
    h.key(Key::M, Modifiers::NONE);
    let a = pos2(475., 418.);
    let b = pos2(599., 517.);
    h.frame(vec![Event::PointerMoved(a), pointer(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    h.frame(vec![pointer(b, false)]);
    assert!(
        h.book().live.document.selection.is_some(),
        "{:?}",
        h.page().notice
    );
    let start = h.book().live.revision;
    let original = h.book().live.preview().pixels;
    h.key(Key::U, Modifiers::NONE);
    h.studio.tools.colors = [[1., 0., 0., 1.], [0., 0., 1., 1.]];
    let end = a + vec2(126., 0.);
    for cancel in [true, false] {
        h.frame(vec![Event::PointerMoved(a), pointer(a, true)]);
        h.frame(vec![Event::PointerMoved(end)]);
        assert_eq!(h.book().live.revision, start);
        if cancel {
            h.key(Key::Escape, Modifiers::NONE);
        }
        h.frame(vec![pointer(end, false)]);
        if cancel {
            assert_eq!(h.book().live.revision, start);
        }
    }
    let pixels = h.book().live.preview().pixels;
    let at = |x: usize, y: usize| 4 * (x + y * 256);
    assert_eq!(
        pixels[at(33, 137)..at(43, 137)],
        original[at(33, 137)..at(43, 137)]
    );
    assert!(
        pixels[at(77, 127)] > 190 && pixels[at(169, 127) + 2] > 190,
        "{:?}",
        h.page().notice
    );
    h.key(Key::Z, Modifiers::CTRL);
    assert_eq!(h.book().live.preview().pixels, original);
}

#[test]
fn rapid_gallery_navigation_drops_obsolete_decodes_and_only_evicts_viewers() {
    let mut h = Harness::new(128, 128, false);
    h.idle();
    h.key(Key::B, Modifiers::NONE);
    let first = h.id();
    let original = h.editor.root.join("b-transparent.png");
    for i in 0..10 {
        let file = PathBuf::from(format!("frame-{i}.png"));
        fs::copy(&original, h.editor.root.join(&file)).unwrap();
        h.editor.open_image(file, false).unwrap();
        if i == 0 {
            h.editor.poll_images(&h.ctx);
        }
    }
    h.ready();
    h.idle();
    assert_eq!(
        h.editor.images.current().unwrap().path,
        PathBuf::from("frame-9.png")
    );
    assert!(
        h.editor.images.tabs[1..10]
            .iter()
            .all(|t| t.needs_preview() && t.preview.is_none())
    );
    assert!(h.studio.pages[&first].image.gpu.is_some());
    h.editor.images.trim_gallery(0);
    h.idle();
    assert!(h.studio.pages[&first].image.gpu.is_none());
    // An evicted preview is not an outstanding transaction.
    h.editor
        .move_file(Path::new("b-transparent.png"), Path::new("moved.png"))
        .unwrap();
    assert_eq!(
        h.editor.images.get(first).unwrap().path,
        PathBuf::from("moved.png")
    );
    assert!(h.page().image.gpu.is_some());
    h.editor.image_mode(true);
    h.ready();
    h.idle();
    h.book().insert(false).unwrap();
    let edited = h.id();
    h.editor.activate_image(first);
    h.ready();
    h.editor.images.trim_gallery(0);
    h.idle();
    assert_eq!(h.page().view.backdrop, 1);
    assert!(h.page().image.gpu.is_some());
    assert!(h.studio.pages[&edited].image.gpu.is_some());
    h.editor.activate_image(edited);
    assert_eq!(h.book().count(), 2);
    assert!(h.book().dirty());
}

#[test]
fn vector_preview_renders_at_the_requested_size_and_keeps_straight_alpha() {
    let project = tempfile::tempdir().unwrap();
    let path = project.path().join("huge.svg");
    fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="50000"><rect width="50000" height="50000" fill="#ff0000" opacity=".5"/></svg>"##).unwrap();
    let image = crate::editor::images::decode_rgba(&path, [256, 256]).unwrap();
    assert_eq!(image.source_size, vec2(100000., 50000.));
    assert_eq!([image.pixels.width, image.pixels.height], [256, 128]);
    let row = image.pixels.pixels;
    assert_eq!(&row[4..7], &[255, 0, 0]);
    assert!((127..=128).contains(&row[7]));
    assert_eq!(&row[800..804], &[0; 4]);
}

#[test]
fn creation_import_and_dirty_close_respect_pairs_and_name_collisions() {
    use crate::editor::{CloseRequest, Dialog};
    use astrae_assets::images::companion;

    let mut h = Harness::new(24, 24, false);
    let wait_for = |h: &mut Harness, card: &str| {
        let until = Instant::now() + Duration::from_secs(8);
        while !h
            .editor
            .browser
            .entries
            .iter()
            .any(|e| e.path == Path::new(card))
        {
            h.editor.poll_images(&h.ctx);
            assert!(Instant::now() < until, "{} · {card}", h.editor.status);
            std::thread::yield_now();
        }
        h.ready();
    };
    h.editor
        .request_creation(PathBuf::new(), crate::editor::creation::Kind::Image);
    let Some(Dialog::Create(mut spec)) = h.editor.dialog.take() else {
        panic!("no image dialog")
    };
    assert_eq!((spec.width, spec.height), (1024, 1024));
    spec.name = "../outside".into();
    assert!(h.editor.create_resource(&spec).is_err());
    spec.name = "Кадр".into();
    spec.width = 48;
    spec.height = 32;
    spec.transparent = false;
    h.editor.create_resource(&spec).unwrap();
    assert!(!companion(&h.editor.root.join("Кадр.png")).exists());
    h.editor.open_image("Кадр.png".into(), true).unwrap();
    wait_for(&mut h, "Кадр.png");
    let original = h.editor.root.join("Кадр.png");
    assert!(companion(&original).is_file());
    assert!(h.editor.images.current().unwrap().editing);
    assert_eq!(
        image::open(&original).unwrap().to_rgba8().get_pixel(0, 0).0,
        [255; 4]
    );
    let imported = tempfile::tempdir().unwrap();
    let name = imported.path().join("Кадр.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 64, 0, 255]))
        .save(&name)
        .unwrap();
    let mut file = Book::open(&name).unwrap();
    file.insert(true).unwrap();
    let output = file.snapshot().unwrap().prepare(&name).unwrap();
    fs::write(companion(&name), output.layers).unwrap();
    h.editor
        .import_pictures(PathBuf::new(), vec![companion(&name), name]);
    wait_for(&mut h, "Кадр (2).png");
    let copy = h.editor.root.join("Кадр (2).png");
    assert_eq!(Book::open(&copy).unwrap().count(), 2);
    assert_eq!(Book::open(&original).unwrap().count(), 1);
    assert!(
        !h.editor
            .browser
            .entries
            .iter()
            .any(|e| e.path.extension().is_some_and(|ext| ext == "pastrae"))
    );
    let id = h.id();
    h.book().live.fill(0, 0, [0., 0., 1., 1.]).unwrap();
    h.editor.close_image(id);
    let Some(Dialog::ConfirmClose {
        request: CloseRequest::Tab(tab),
        ..
    }) = h.editor.dialog.take()
    else {
        panic!("no confirmation")
    };
    assert_eq!(tab, id);
    h.editor.cancel_close();
    assert!(h.editor.images.get(id).unwrap().dirty());
    h.editor.close_image(id);
    let Some(Dialog::ConfirmClose { request, .. }) = h.editor.dialog.take() else {
        panic!("no second confirmation")
    };
    h.editor.save_image(id, Some(request)).unwrap();
    h.wait_for_close(id);
    assert_eq!(
        image::open(original).unwrap().to_rgba8().get_pixel(0, 0).0,
        [0, 0, 255, 255]
    );
}

#[test]
fn save_conflict_recovers_a_new_pair_without_overwriting_either_file() {
    use crate::editor::{CloseRequest, Dialog};
    use astrae_assets::images::companion;

    for replace_archive in [false, true] {
        let mut h = Harness::new(48, 48, true);
        let id = h.id();
        h.book()
            .live
            .layer_command("layer.layerMask.revealAll", json!({}))
            .unwrap();
        h.book().insert(true).unwrap();
        h.book().set_fps(18);
        h.book().live.add_layer();
        let path = h.editor.root.join("b-transparent.png");
        let archive = companion(&path);
        fs::write(
            if replace_archive { &archive } else { &path },
            b"external change",
        )
        .unwrap();
        let before = [fs::read(&path).unwrap(), fs::read(&archive).unwrap()];
        h.editor
            .save_image(id, Some(CloseRequest::Tab(id)))
            .unwrap();
        h.ready();
        h.idle();
        assert!(matches!(h.editor.dialog, Some(Dialog::ImageCopy(_))));
        h.key(Key::Escape, Modifiers::NONE);
        assert!(h.editor.dialog.is_none());
        assert!(h.book().dirty());
        assert!(h.editor.save_image_copy(id, "../outside").is_err());
        assert!(h.editor.save_image_copy(id, "b-transparent").is_err());
        let taken = companion(&h.editor.root.join("taken.png"));
        fs::write(&taken, b"another document").unwrap();
        assert!(h.editor.save_image_copy(id, "taken").is_err());
        assert_eq!(fs::read(&taken).unwrap(), b"another document");

        h.editor.save_image(id, None).unwrap();
        h.ready();
        h.idle();
        h.key(Key::Enter, Modifiers::NONE);
        h.ready();
        assert!(h.editor.dialog.is_none(), "{}", h.editor.status);
        assert_eq!(h.id(), id);
        let copy = h.editor.images.current().unwrap().path.clone();
        assert_eq!(copy, Path::new("b-transparent — копия.png"));
        let reopened = Book::open(&h.editor.root.join(&copy)).unwrap();
        assert_eq!(
            (reopened.count(), reopened.current(), reopened.fps()),
            (2, 1, 18)
        );
        assert!(reopened.frame(0).layers[0].mask.is_some());
        assert_eq!(reopened.frame(1).layers.len(), 2);
        assert!(!h.book().dirty());
        h.book().set_fps(24);
        h.editor.save_image(id, None).unwrap();
        h.ready();
        assert_eq!(Book::open(&h.editor.root.join(&copy)).unwrap().fps(), 24);
        assert_eq!(
            [fs::read(path).unwrap(), fs::read(archive).unwrap()],
            before
        );
    }
}

#[test]
fn selection_toolbar_flips_only_selected_pixels_and_supports_undo() {
    let mut h = Harness::new(128, 128, true);
    h.idle();
    h.key(Key::M, Modifiers::NONE);
    h.book()
        .live
        .layer_command("select.rect", json!({"x":0,"y":24,"width":40,"height":80}))
        .unwrap();
    let at = |h: &mut Harness, x: usize, y: usize| {
        let data = h.book().live.preview();
        let i = (y * 128 + x) * 4;
        data.pixels[i..i + 4].to_vec()
    };
    let top = at(&mut h, 37, 25);
    let bottom = at(&mut h, 37, 102);
    assert_ne!(top, bottom);
    assert_eq!(at(&mut h, 2, 25), vec![0; 4]);
    h.idle();
    h.click(pos2(769., 76.));
    assert_eq!(at(&mut h, 2, 25), top, "{:?}", h.page().notice);
    assert_eq!(at(&mut h, 2, 23), vec![0; 4]);
    assert_eq!(at(&mut h, 50, 25), top);
    h.click(pos2(800., 76.));
    assert_eq!(at(&mut h, 2, 25), bottom);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(at(&mut h, 2, 25), top);
    h.key(Key::Z, Modifiers::CTRL);
    assert_eq!(at(&mut h, 2, 25), vec![0; 4]);
    h.click(pos2(637., 76.));
    assert!(h.book().live.document.selection.is_none());
    h.click(pos2(590., 76.));
    assert!(h.book().live.document.selection.is_some());
}

impl Harness {
    fn picture(&mut self) -> Rect {
        let tab = self.editor.images.current().unwrap();
        let dims = tab.dimensions;
        let mut canvas = self.workspace_layout().canvas;
        if self.page().animation.visible {
            canvas.max.y = timeline::panel(canvas).top() - 4.;
        }
        self.page().view.picture(canvas, dims)
    }
}

fn scroll(delta: Vec2) -> Event {
    wheel_from(egui::MouseWheelSource::Trackpad, delta)
}

fn wheel_from(source: egui::MouseWheelSource, delta: Vec2) -> Event {
    Event::MouseWheel {
        phase: egui::TouchPhase::Move,
        source,
        unit: egui::MouseWheelUnit::Point,
        delta,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn trackpad_scroll_pans_both_axes_and_pinch_zooms_around_the_pointer() {
    for edit in [false, true] {
        let mut h = Harness::new(384, 240, edit);
        for scale in [1, 2] {
            h.dpi = scale as f32;
            h.dims = [1280 * scale, 900 * scale];
            h.idle();
            h.key(Key::F, Modifiers::NONE);
            let start = h.picture();
            let pt = start.center() + vec2(17., 3.);
            h.frame(vec![
                Event::PointerMoved(pt),
                scroll(vec2(-24., 10.)),
                scroll(vec2(4., 6.)),
            ]);
            assert_eq!(h.picture(), start.translate(vec2(-20., 16.)));
            h.frame(vec![wheel_from(
                egui::MouseWheelSource::Momentum,
                vec2(12., 0.),
            )]);
            let panned = h.picture();
            assert_eq!(panned, start.translate(vec2(-8., 16.)));
            h.idle();
            assert_eq!(h.picture(), panned);
            h.frame(vec![Event::Zoom(1.5)]);
            let zoom = h.picture();
            assert_eq!(zoom.size(), panned.size() * 1.5);
            let dims = vec2(384., 240.);
            assert!(canvas::point(zoom, dims, pt).distance(canvas::point(panned, dims, pt)) <= 1.);
            h.frame(vec![wheel_from(
                egui::MouseWheelSource::Unknown,
                vec2(0., -32.),
            )]);
            let shifted = zoom.translate(vec2(0., -32.));
            assert_eq!(h.picture(), shifted);
            h.frame(vec![
                Event::PointerMoved(pos2(570., 60.)),
                scroll(vec2(22., 0.)),
                Event::Zoom(2.),
            ]);
            assert_eq!(h.picture(), shifted);
            if edit {
                h.frame(vec![
                    Event::PointerMoved(pos2(1120., 320.)),
                    scroll(vec2(0., 18.)),
                ]);
                assert_eq!(h.picture(), shifted);
                assert!(!h.book().dirty());
            }
            h.frame(vec![
                Event::PointerMoved(pt),
                wheel_from(egui::MouseWheelSource::Wheel, vec2(0., 100.)),
            ]);
            assert_eq!(h.picture().size(), shifted.size() * 1.25);
        }
    }
}

const FRONT: Pos2 = pos2(20., 794.);
const REAR: Pos2 = pos2(34., 808.);

impl Harness {
    fn begin_swatch(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        let out = self.frame(vec![pointer(pos, true)]);
        assert!(
            self.page().input.color_drop.active(),
            "the press should start the ring"
        );
        assert_eq!(
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            Duration::ZERO
        );
    }

    fn lift(&mut self, pos: Pos2) {
        self.begin_swatch(pos);
        self.time += 0.13;
        let out = self.frame(vec![]);
        assert_eq!(
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
            Duration::ZERO
        );
        self.time += 0.14;
        self.frame(vec![]);
        assert!(self.page().input.color_drop.active());
        assert!(!self.studio.tools.modal());
    }
}

#[test]
fn swatches_distinguish_short_click_from_hold_and_drop_to_one_connected_region() {
    let mut h = Harness::new(96, 64, true);
    let mut source = image::RgbaImage::from_pixel(96, 64, image::Rgba([255u8; 4]));
    for y in 0..64 {
        source.put_pixel(48, y, image::Rgba([0, 0, 0, 255]));
    }
    source.save(h.editor.root.join("two.png")).unwrap();
    h.editor.open_image("two.png".into(), true).unwrap();
    h.ready();
    h.idle();
    h.frame(vec![Event::PointerMoved(FRONT)]);
    h.time += 0.5;
    h.frame(vec![]);
    assert!(!h.page().input.dragging());
    assert!(!h.studio.tools.modal());
    h.click(FRONT);
    assert!(h.studio.tools.modal());
    h.key(Key::Escape, Modifiers::NONE);
    h.idle();
    assert!(!h.studio.tools.modal());
    // Preserve a quick tap even if the press and release share a frame.
    h.frame(vec![Event::PointerMoved(REAR)]);
    h.frame(vec![pointer(REAR, true), pointer(REAR, false)]);
    assert!(h.studio.tools.modal());
    h.key(Key::Escape, Modifiers::NONE);
    h.idle();
    let original = h.book().live.revision;
    let inks = [[1., 0., 0., 1.], [0., 0., 1., 1.]];
    h.studio.tools.colors = inks;
    for (index, swatch) in [FRONT, REAR].into_iter().enumerate() {
        let density = index as u32 + 1;
        h.dpi = density as f32;
        h.dims = [1280 * density, 900 * density];
        h.idle();
        h.key(Key::F, Modifiers::NONE);
        let center = h.picture().center();
        h.frame(vec![Event::PointerMoved(center), Event::Zoom(3.5)]);
        h.frame(vec![scroll(vec2(32., -20.))]);
        let spot = canvas::position(h.picture(), vec2(96., 64.), pos2(21.5, 30.5));
        h.lift(swatch);
        h.frame(vec![Event::PointerMoved(spot)]);
        assert_eq!(h.book().live.revision, original);
        // Motion over the other half after releasing must not change the seed.
        let other = canvas::position(h.picture(), vec2(96., 64.), pos2(80., 30.5));
        h.frame(vec![pointer(spot, false), Event::PointerMoved(other)]);
        assert!(!h.studio.tools.modal());
        let image = h.book().live.preview();
        let pixel = |x: usize| &image.pixels[(30 * 96 + x) * 4..(30 * 96 + x + 1) * 4];
        assert_eq!(pixel(10), inks[index].map(|v| (v * 255.) as u8));
        assert_eq!(pixel(80), [255; 4]);
        assert_eq!(h.studio.tools.colors, inks);
        h.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(h.book().live.revision, original);
        assert_eq!(h.book().live.preview().pixels, source.as_raw().as_slice());
    }
}

#[test]
fn cancelled_color_drops_never_open_the_picker_or_leave_a_brush_mark() {
    let mut h = Harness::new(960, 680, true);
    h.idle();
    let spot = pos2(490., 344.);
    let original = h.book().live.revision;
    #[derive(Debug)]
    enum Cancel {
        Release,
        Escape,
        Blur,
        RightClick,
        Leave,
    }
    h.page().animation.visible = true;
    h.idle();
    for (dest, action) in [
        (FRONT, Cancel::Release),
        (pos2(1100., 342.), Cancel::Release), // inspector
        (pos2(85., 461.), Cancel::Release),   // brush size slider
        (pos2(500., 720.), Cancel::Release),  // timeline
        (spot, Cancel::Escape),
        (spot, Cancel::Blur),
        (FRONT, Cancel::Blur),
        (spot, Cancel::RightClick),
        (spot, Cancel::Leave),
    ] {
        h.lift(FRONT);
        h.frame(vec![Event::PointerMoved(dest)]);
        match action {
            Cancel::Escape => h.key(Key::Escape, Modifiers::NONE),
            Cancel::Blur => {
                h.frame(vec![Event::WindowFocused(false)]);
            }
            Cancel::RightClick => {
                let right = |pressed| Event::PointerButton {
                    pos: spot,
                    button: PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                h.frame(vec![right(true)]);
                h.frame(vec![right(false)]);
            }
            Cancel::Leave => {
                h.frame(vec![Event::PointerGone]);
            }
            Cancel::Release => {}
        }
        if dest == FRONT {
            h.frame(vec![pointer(dest, false)]);
        } else {
            h.frame(vec![pointer(dest, false), Event::PointerMoved(spot)]);
        }
        h.idle();
        assert_eq!(h.book().live.revision, original, "{action:?} at {dest:?}");
        assert!(!h.studio.tools.modal(), "{action:?} at {dest:?}");
        assert!(!h.page().input.dragging(), "{action:?} at {dest:?}");
    }
    h.page().animation.visible = false;
    // A fast drag can still be cancelled by moving back off the canvas.
    h.begin_swatch(FRONT);
    h.frame(vec![Event::PointerMoved(spot)]);
    h.frame(vec![Event::PointerMoved(FRONT), pointer(FRONT, false)]);
    assert_eq!(h.book().live.revision, original);
    assert!(!h.studio.tools.modal());
    assert!(!h.book().live.can_undo());
    h.book().live.visibility(0);
    let hidden = h.book().live.revision;
    h.lift(FRONT);
    h.frame(vec![Event::PointerMoved(spot), pointer(spot, false)]);
    assert_eq!(h.book().live.revision, hidden);
    assert!(
        h.page()
            .notice
            .as_deref()
            .is_some_and(|s| s.contains("видимый"))
    );
    h.book().live.undo();
    h.lift(FRONT);
    h.book().live.add_layer();
    let changed = h.book().live.revision;
    h.frame(vec![Event::PointerMoved(spot), pointer(spot, false)]);
    assert_eq!(h.book().live.revision, changed);
    h.click(FRONT);
    assert!(h.studio.tools.modal());
}

#[test]
fn immediate_swatch_drags_fill_once_even_when_events_are_coalesced() {
    let mut h = Harness::new(640, 440, true);
    h.idle();
    let spot = pos2(480., 348.);
    let original = h.book().live.revision;
    h.studio.tools.colors = [[1., 0., 0., 1.], [0., 0., 1., 1.]];
    for (index, swatch) in [FRONT, REAR].into_iter().enumerate() {
        for frames in 1..=3 {
            h.frame(vec![Event::PointerMoved(swatch)]);
            let events = vec![
                pointer(swatch, true),
                Event::PointerMoved(spot),
                pointer(spot, false),
            ];
            match frames {
                1 => {
                    h.frame(events);
                }
                2 => {
                    h.frame(events[..1].to_vec());
                    h.frame(events[1..].to_vec());
                }
                _ => {
                    for event in events {
                        h.frame(vec![event]);
                    }
                }
            }
            h.idle();
            assert!(!h.studio.tools.modal());
            assert!(!h.page().input.dragging());
            assert_ne!(
                h.book().live.revision,
                original,
                "swatch {index}, {frames} frames"
            );
            let image = h.book().live.preview();
            let sample = |y: usize| &image.pixels[(y * 640 + 320) * 4..(y * 640 + 321) * 4];
            assert_eq!(
                sample(110),
                h.studio.tools.colors[index].map(|v| (v * 255.) as u8)
            );
            assert_eq!(sample(330), [71, 188, 163, 175]);
            h.key(Key::Z, Modifiers::COMMAND);
            assert_eq!(h.book().live.revision, original);
        }
    }
}

#[test]
fn switching_image_tabs_cancels_a_carried_color_even_if_we_switch_back() {
    let mut h = Harness::new(384, 240, true);
    h.idle();
    let first = h.id();
    let dest = h.picture().center();
    fs::copy(
        h.editor.root.join("b-transparent.png"),
        h.editor.root.join("other.png"),
    )
    .unwrap();
    h.lift(FRONT);
    h.frame(vec![Event::PointerMoved(dest)]);
    h.editor.open_image("other.png".into(), true).unwrap();
    h.ready();
    h.idle();
    assert!(!h.page().input.dragging());
    assert!(!h.book().dirty());
    assert!(!h.studio.pages[&first].input.dragging());
    h.editor.activate_image(first);
    h.idle();
    h.frame(vec![pointer(dest, false)]);
    assert!(!h.studio.tools.modal());
    assert!(!h.book().dirty());
    assert!(!h.book().live.can_undo());
}

#[test]
#[ignore = "requires a graphics device"]
fn gpu_color_drop_draws_the_hold_ring_bead_target_and_fill_wave() {
    let mut render = image_renderer();
    let mut h = Harness::new(384, 240, true);
    h.studio.tools.colors[0] = [0.92, 0.14, 0.09, 1.];
    let spot = pos2(450., 373.);
    for dpi in [1, 2] {
        h.dims = [1280 * dpi, 900 * dpi];
        h.dpi = dpi as f32;
        h.idle();
        h.key(Key::F, Modifiers::NONE);
        let center = h.picture().center();
        h.frame(vec![
            Event::PointerMoved(center),
            Event::Zoom(2. * dpi as f32),
        ]);
        h.frame(vec![scroll(vec2(32., -20.))]);
        let sample = |image: &image::RgbaImage, pos: Pos2| {
            let p = pos.to_vec2() * dpi as f32;
            image.get_pixel(p.x as u32, p.y as u32).0
        };
        let start = h.book().live.revision;
        h.begin_swatch(FRONT);
        h.time += 0.08;
        let ring = render(&mut h, &format!("23-hold-{dpi}x"), vec![]);
        let active = sample(&ring, FRONT + vec2(19., 0.));
        let pending = sample(&ring, FRONT - vec2(19., 0.));
        assert!(
            active[0] > 140 && active[0] > pending[0].saturating_add(45),
            "hold progress missing at {dpi}x, {active:?} / {pending:?}"
        );
        h.time += 0.15;
        h.frame(vec![]);
        h.frame(vec![Event::PointerMoved(spot)]);
        h.time += 0.2;
        let carried = render(&mut h, &format!("24-carry-{dpi}x"), vec![]);
        let bead = sample(&carried, spot + vec2(19., -25.));
        assert!(
            bead[0] > 190 && bead[1] < 100 && bead[2] < 90,
            "missing color {bead:?}"
        );
        let target = sample(&carried, spot + vec2(5., 0.));
        assert!(
            target[0] > 150 && target[2] > 150,
            "missing target {target:?}"
        );
        assert_eq!(h.book().live.revision, start);
        h.frame(vec![pointer(spot, false)]);
        let filled = render(
            &mut h,
            &format!("25-splash-{dpi}x"),
            vec![Event::PointerGone],
        );
        let fill = sample(&filled, spot + vec2(80., 0.));
        let wave = sample(&filled, spot + vec2(25., 0.));
        assert!(fill[0] > 190 && fill[1] < 100, "fill is missing {fill:?}");
        assert!(
            wave[1] > fill[1].saturating_add(50),
            "wave is missing {wave:?} / {fill:?}"
        );
        h.key(Key::Z, Modifiers::CTRL);
        assert_eq!(h.book().live.revision, start);

        h.lift(FRONT);
        h.frame(vec![Event::PointerMoved(spot)]);
        h.time += 0.2;
        h.frame(vec![]);
        h.key(Key::Escape, Modifiers::NONE);
        let returning = render(&mut h, &format!("26-return-{dpi}x"), vec![]);
        // Six frames at 60 Hz into the quarter-second return animation.
        let at = (spot + vec2(19., -25.)).lerp(FRONT, 1. - 0.6_f32.powi(3));
        let moving = sample(&returning, at);
        assert!(
            moving[0] > 160 && moving[1] < 100,
            "return is missing {moving:?} at {dpi}x"
        );
        h.frame(vec![pointer(spot, false)]);
        assert_eq!(h.book().live.revision, start);
        assert!(!h.studio.tools.modal());
    }
}

#[test]
fn painting_uses_the_panned_picture_even_when_both_events_arrive_together() {
    let mut h = Harness::new(120, 100, true);
    h.idle();
    h.studio.tools.choose(Tool::Pencil);
    h.studio.tools.set_size(1.);
    h.studio.tools.colors[0] = [1., 0., 0., 1.];
    let point = h.picture().min + vec2(60.5, 30.5);
    h.frame(vec![
        Event::PointerMoved(point),
        scroll(vec2(35., -5.)),
        pointer(point, true),
        pointer(point, false),
    ]);
    let image = h.book().live.preview();
    let pixel = |x: usize, y: usize| &image.pixels[(y * 120 + x) * 4..(y * 120 + x + 1) * 4];
    let red_pixels: Vec<_> = image
        .pixels
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, p)| p[0] > 200)
        .map(|(i, _)| (i % 120, i / 120))
        .collect();
    assert_eq!(
        red_pixels,
        vec![(25, 35)],
        "point {point:?} in {:?}, notice {:?}",
        h.picture(),
        h.page().notice
    );
    assert_eq!(pixel(25, 35), [255, 0, 0, 255]);
    assert_eq!(pixel(60, 30), [71, 188, 163, 255]);
}

include!("images_ux.rs");
