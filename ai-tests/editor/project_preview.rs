#[test]
#[ignore = "requires a graphics device"]
fn external_project_renders_textured_materials_in_the_editor() {
    let fixture = crate::checks::external_project::fixture();
    let root = fixture.root;
    let name =
        std::env::var("ASTRAE_TEST_SCENE").unwrap_or_else(|_| fixture.cases.scenes[0].clone());
    let level = astrae_assets::authoring::resolve_asset(&root, std::path::Path::new(&name))
        .expect("fixture scene");
    let document = astrae_assets::authoring::Document::open(&level, &root).expect("level");
    let mut scene = PreviewScene::default();
    scene.sync(&document, &root, false).expect("preview scene");
    assert!(scene.materials_main.active(), "level loaded PBR primitives");
    if fixture.cases.require_probe {
        assert!(
            scene
                .legacy_lighting
                .as_ref()
                .and_then(|l| l.probe.as_ref())
                .is_some_and(|p| p.is_file()),
            "project probe was not resolved"
        );
    }
    assert!(
        scene.imported_models().any(|model| {
            scene.assets.model(model).nodes.iter().any(|node| {
                node.primitives
                    .iter()
                    .any(|part| to_texture_count(&scene.assets, part.material) > 0)
            })
        }),
        "imported materials carry textures"
    );

    let gpu = gpu();
    let mut ui = egui_wgpu::Renderer::new(&gpu.device, FORMAT, Default::default());
    let size = [960u32, 600u32];
    let mut target = PreviewTarget::new(&gpu, &mut ui, size);
    let capture = Capture::new(&gpu, size[0], size[1]);
    let rect = Rect::from_min_size(pos2(0., 0.), egui::vec2(size[0] as f32, size[1] as f32));
    let camera = CameraView::from_camera(document.camera, 3.0);
    let settings = ViewSettings {
        camera,
        aspect: aspect(rect),
        shading: EditorShading::Lit,
        grid: true,
    };
    let mut encoder = gpu.encoder();
    target
        .encode(
            &gpu,
            &mut encoder,
            &scene.assets,
            &scene.frame,
            &scene.lighting,
            scene.revision,
            &mut scene.materials_main,
            scene.legacy_lighting.as_ref(),
            &capture.view,
            settings,
        )
        .expect("encode preview");
    capture.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let rgba = capture.rgba(&gpu).expect("readback");
    let image = image::RgbaImage::from_raw(size[0], size[1], rgba).expect("image");
    if let Some(out) = std::env::var_os("ASTRAE_PREVIEW_OUT") {
        image
            .save(std::path::PathBuf::from(out))
            .expect("save preview");
    }
    // The render must not be a single flat clay/background colour.
    let mut min = [255u8; 3];
    let mut max = [0u8; 3];
    let mut sum = [0u64; 3];
    for pixel in image.pixels() {
        for channel in 0..3 {
            min[channel] = min[channel].min(pixel[channel]);
            max[channel] = max[channel].max(pixel[channel]);
            sum[channel] += u64::from(pixel[channel]);
        }
    }
    let count = (size[0] * size[1]) as u64;
    let mean = sum.map(|value| value / count);
    eprintln!("mean={mean:?} min={min:?} max={max:?}");
    assert!(mean.iter().any(|value| (60..=200).contains(value)));
    assert!(max.iter().any(|value| *value > 150));
    assert!(min.iter().any(|value| *value < 120));
}

fn to_texture_count(
    assets: &astrae_assets::Assets,
    id: astrae_assets::model::PbrMaterialId,
) -> usize {
    let material = assets.pbr_material(id);
    [
        material.base_color_texture,
        material.metallic_roughness_texture,
        material.emissive_texture,
        material.normal_texture,
    ]
    .into_iter()
    .flatten()
    .count()
}
