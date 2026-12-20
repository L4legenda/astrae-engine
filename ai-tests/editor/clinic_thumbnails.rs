#[test]
#[ignore = "requires the local Clinic of Desires project assets"]
fn clinic_thumbnails_use_materials() {
    let root = PathBuf::from(
        std::env::var_os("ASTRAE_CLINIC_ASSETS")
            .expect("set ASTRAE_CLINIC_ASSETS to the asset directory"),
    );
    let mut assets = Assets::default();
    for name in [
        "levels/doctor_office.scene",
        "levels/clinic_corridor.scene",
        "levels/clinic_toilet.scene",
    ] {
        let start = std::time::Instant::now();
        let image = thumbnail_with_assets(&root, Path::new(name), Kind::Scene, &mut assets)
            .unwrap_or_else(|| panic!("{name}: thumbnail"));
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
        let out = std::env::temp_dir().join(format!(
            "astrae-thumb-{}.png",
            Path::new(name).file_stem().unwrap().to_string_lossy()
        ));
        let raw: Vec<u8> = image
            .pixels()
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        image::RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, raw)
            .unwrap()
            .save(&out)
            .unwrap();
        eprintln!("saved {}", out.display());
        assert!(
            cool > 100,
            "{name}: textured thumbnail has teal/green surfaces"
        );
        assert!(varied > 1000, "{name}: thumbnail is not a flat clay colour");
    }
    // Textured and skinned model cards use the same material-aware path.
    for name in [
        "models/pill_box/pill_box.glb",
        "scenes/desk_handbook.glb",
        "scenes/character/body.glb",
    ] {
        let start = std::time::Instant::now();
        let image = thumbnail_with_assets(&root, Path::new(name), Kind::Model, &mut assets)
            .unwrap_or_else(|| panic!("{name}: model thumbnail"));
        eprintln!("{name}: {:?}", start.elapsed());
        let out = std::env::temp_dir().join(format!(
            "astrae-thumb-model-{}.png",
            Path::new(name).file_stem().unwrap().to_string_lossy()
        ));
        let raw: Vec<u8> = image
            .pixels()
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        image::RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, raw)
            .unwrap()
            .save(&out)
            .unwrap();
        eprintln!("saved {}", out.display());
    }
}

#[test]
#[ignore = "requires the local Clinic of Desires project assets"]
fn browser_thumbnail_worker_delivers_textured_scenes() {
    let root = PathBuf::from(
        std::env::var_os("ASTRAE_CLINIC_ASSETS")
            .expect("set ASTRAE_CLINIC_ASSETS to the asset directory"),
    );
    let ctx = egui::Context::default();
    let mut thumbnails = Thumbnails::default();
    for name in [
        "levels/doctor_office.scene",
        "levels/clinic_corridor.scene",
        "levels/clinic_toilet.scene",
    ] {
        let start = std::time::Instant::now();
        let deadline = start + std::time::Duration::from_secs(15);
        loop {
            thumbnails.update(&ctx, 0);
            if thumbnails
                .image(&ctx, &root, Path::new(name), Kind::Scene,None)
                .is_some()
            {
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
