#[test]
fn external_project_thumbnails_use_materials() {
    let fixture = crate::checks::external_project::fixture();
    let root = fixture.root;
    let mut cache = PreviewCache::default();
    for name in &fixture.cases.scenes {
        let start = std::time::Instant::now();
        let image = cache
            .render(&root, Path::new(name), Kind::Scene, None, None)
            .unwrap_or_else(|error| panic!("{name}: thumbnail · {error:#}"));
        eprintln!("{name}: {:?}", start.elapsed());
        assert_eq!(image.resolution(), [WIDTH, HEIGHT]);
        let (mut cool, mut varied) = (0usize, 0usize);
        for pixel in image.pixels() {
            let [r, g, b, _] = pixel.to_array();
            if g as i32 > r as i32 + 12 {
                cool += 1;
            }
            if r.abs_diff(120) > 15 || g.abs_diff(100) > 20 || b.abs_diff(120) > 20 {
                varied += 1;
            }
        }
        eprintln!("{name}: cool={cool} varied={varied}");
        save_fixture_thumbnail(&image, name, "");
        assert!(
            cool >= fixture.cases.min_cool_pixels,
            "{name}: expected at least {} cool pixels, got {cool}",
            fixture.cases.min_cool_pixels
        );
        assert!(varied > 1000, "{name}: thumbnail is not a flat clay colour");
    }
    // Textured model cards use the same material-aware path.
    for name in &fixture.cases.models {
        let start = std::time::Instant::now();
        let image = cache
            .render(&root, Path::new(name), Kind::Model, None, None)
            .unwrap_or_else(|error| panic!("{name}: model thumbnail · {error:#}"));
        eprintln!("{name}: {:?}", start.elapsed());
        save_fixture_thumbnail(&image, name, "model-");
    }
}

#[test]
#[ignore = "requires a graphics device"]
fn scene_card_renders_an_authored_camera() {
    use astrae_render::platform_instance;
    let fixture = crate::checks::external_project::fixture();
    let name =
        std::env::var("ASTRAE_TEST_SCENE").unwrap_or_else(|_| fixture.cases.scenes[0].clone());
    let path = resolve_asset(&fixture.root, Path::new(&name)).unwrap();
    let doc = Document::open(&path, &fixture.root).unwrap();
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let mut scene = PreviewScene::default();
    let image = scene
        .thumbnail(&gpu, &fixture.root, &doc, [356, 222])
        .unwrap();
    assert_eq!(image.resolution(), [356, 222]);
    save_fixture_thumbnail(&image, &name, "camera-");
    if let Some(path) = std::env::var_os("ASTRAE_PREVIEW_OUT") {
        let large = scene
            .thumbnail(&gpu, &fixture.root, &doc, [1600, 1000])
            .unwrap();
        let raw = large.pixels().iter().flat_map(|p| p.to_array()).collect();
        image::RgbaImage::from_raw(1600, 1000, raw)
            .unwrap()
            .save(path)
            .unwrap();
    }
}

#[test]
fn external_project_thumbnail_worker_delivers_textured_scenes() {
    let fixture = crate::checks::external_project::fixture();
    let root = fixture.root;
    let ctx = egui::Context::default();
    let mut thumbnails = Thumbnails::default();
    for name in &fixture.cases.scenes {
        let start = std::time::Instant::now();
        let deadline = start + std::time::Duration::from_secs(15);
        loop {
            // The editor limits texture uploads per frame. Advance egui's
            // frame counter while polling, including projects with many scenes.
            let mut ready = false;
            crate::checks::ui_frame(&ctx, Default::default(), |_| {
                thumbnails.update(&ctx, 0);
                ready = thumbnails
                    .image(&ctx, &root, Path::new(name), Kind::Scene, None)
                    .is_some();
            });
            if ready {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{name}: worker did not deliver a thumbnail"
            );
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        eprintln!("{name}: worker thumbnail in {:?}", start.elapsed());
    }
}

fn save_fixture_thumbnail(image: &egui::ColorImage, name: &str, prefix: &str) {
    let Some(dir) = std::env::var_os("ASTRAE_BROWSER_PREVIEW_DIR") else {
        return;
    };
    let base = Path::new(name).file_stem().unwrap().to_string_lossy();
    let out = Path::new(&dir).join(format!("astrae-thumb-{prefix}{base}.png"));
    let raw = image
        .pixels()
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect();
    let [width, height] = image.resolution();
    image::RgbaImage::from_raw(width as u32, height as u32, raw)
        .unwrap()
        .save(out)
        .unwrap();
}
