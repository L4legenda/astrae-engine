use super::project;
use crate::documents::{Content, DocumentKind};
use crate::editor::{
    Editor,
    narrative::dataset::{Edit, Mode},
};
use astrae_assets::dataset::{Dataset, Field, Kind};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[path = "../../../docs/examples/abilities.rs"]
mod abilities;

#[test]
fn dataset_example_abilities_and_icons_work_in_a_second_project() {
    let (_dir, root) = project();
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/assets");
    fs::create_dir(root.join("abilities")).unwrap();
    for file in [
        "abilities.dataset",
        "abilities/dash.png",
        "abilities/shield.png",
        "abilities/sight.png",
    ] {
        fs::copy(sample.join(file), root.join(file)).unwrap();
    }
    let abilities = abilities::load(&root).unwrap();
    let dash = &abilities["dash"];
    assert_eq!(dash.name, "Грозовой рывок");
    assert_eq!((dash.damage, dash.cost, dash.cooldown), (32, 12, 3.5));
    assert!(!dash.passive && abilities["sight"].passive);
    assert_eq!(abilities["shield"].damage, 0);
    for ability in abilities.values() {
        assert!(!ability.description.is_empty());
        let icon =
            astrae_assets::authoring::resolve_asset(&root, Path::new(&ability.icon)).unwrap();
        assert!(astrae_assets::images::load(&icon).is_ok());
    }
}

#[test]
fn dataset_record_history_schema_save_and_external_edits() {
    let (dir, root) = project();
    let mut editor = Editor::new(dir.path(), "player".into()).unwrap();
    editor
        .create_story_in("models".into(), DocumentKind::Dataset)
        .unwrap();
    let tab = editor.stories.current_mut().unwrap();
    let (path, id) = (tab.path.clone(), tab.id);
    assert!(path.ends_with("Новый набор данных.dataset"));
    tab.data_edit(Edit::Abilities);
    let Content::Dataset(data) = &mut tab.content else {
        panic!()
    };
    data.title = "Способности".into();
    data.records[0].id = "shield".into();
    data.records[0].set("name", json!("Щит"));
    data.records[0].set("damage", json!(15));
    data.records[0].set("cooldown", json!(0.75));
    tab.data_edit(Edit::Duplicate);
    tab.data_edit(Edit::Move(0));
    tab.data_edit(Edit::ReplaceField(
        Some(3),
        Field::new("power", "Сила", Kind::Integer),
    ));
    tab.data_edit(Edit::RemoveField(3));
    tab.history(false);
    let Content::Dataset(data) = &tab.content else {
        panic!()
    };
    assert_eq!(data.records[1].id, "shield");
    assert_eq!(data.records[0].values["power"], json!(15));
    assert_eq!(
        data.record("shield").unwrap().values["cooldown"],
        json!(0.75)
    );
    assert!(!data.records[1].values.contains_key("damage"));
    editor.save_story(id).unwrap();
    assert!(
        root.join(&path).is_file(),
        "editing a title must keep the path"
    );
    editor.close_story(id);
    editor.open(path.clone()).unwrap();
    editor.open(path.clone()).unwrap();
    assert_eq!(editor.stories.tabs.len(), 1);
    let tab = editor.stories.current_mut().unwrap();
    assert!(!tab.dirty());
    let id = tab.id;
    tab.data_edit(Edit::Remove);
    assert!(tab.dirty());
    tab.history(false);
    assert!(!tab.dirty());
    tab.history(true);
    assert!(tab.dirty());
    fs::write(root.join(&path), b"external").unwrap();
    assert!(editor.save_story(id).is_err());
    assert_eq!(fs::read(root.join(&path)).unwrap(), b"external");
}

#[test]
fn dataset_asset_moves_preserve_literal_text_and_invalid_ids_cannot_overwrite() {
    let (dir, root) = project();
    let source = Path::new("models/icon.png");
    let target = Path::new("models/renamed.png");
    image::RgbaImage::new(4, 4).save(root.join(source)).unwrap();
    let mut editor = Editor::new(dir.path(), "player".into()).unwrap();
    editor
        .create_story_in("".into(), DocumentKind::Dataset)
        .unwrap();
    let tab = editor.stories.current_mut().unwrap();
    let (path, id) = (tab.path.clone(), tab.id);
    tab.data_edit(Edit::Add);
    tab.data_edit(Edit::Asset(1, "models/icon.png".into()));
    let Content::Dataset(data) = &mut tab.content else {
        panic!()
    };
    data.records[0].set("description", json!("models/icon.png"));
    editor.save_story(id).unwrap();
    editor.move_file(source, target).unwrap();
    let saved = Dataset::read(&root, &path).unwrap();
    assert_eq!(saved.records[0].text("image"), Some("models/renamed.png"));
    assert_eq!(
        saved.records[0].text("description"),
        Some("models/icon.png")
    );
    let tab = editor.stories.current_mut().unwrap();
    tab.data_edit(Edit::Duplicate);
    let Content::Dataset(data) = &mut tab.content else {
        panic!()
    };
    data.records[1].id = data.records[0].id.clone();
    assert!(editor.save_story(id).is_err());
    assert_eq!(Dataset::read(&root, &path).unwrap(), saved);
}

#[test]
#[ignore = "requires a graphics device"]
fn dataset_gpu_preview() {
    use astrae_render::{Capture, Gpu, platform_instance};
    let (dir, root) = project();
    let source = std::env::var_os("ASTRAE_TEST_PROJECT").map(|p| PathBuf::from(p).join("assets"));
    let path = std::env::var_os("ASTRAE_TEST_DATASET").map(PathBuf::from);
    if let (Some(source), Some(path)) = (&source, &path) {
        let mut data = Dataset::read(source, path).unwrap();
        data.visit_assets_mut(|p, _| {
            let file = root.join(&*p);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::copy(source.join(&*p), file).unwrap();
        });
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::copy(source.join(path), root.join(path)).unwrap();
    }
    let mut editor = Editor::new(dir.path(), "player".into()).unwrap();
    let ctx = egui::Context::default();
    crate::theme::style(&ctx);
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
    crate::effects::install_buttons(&mut renderer, &gpu.device, format, false);
    let mut capture = |editor: &mut Editor, name: &str, mode: Mode, size: [u32; 2], scale: f32| {
        editor.stories.current_mut().unwrap().data.mode = mode;
        let mut jobs = Vec::new();
        let mut updates = egui::TexturesDelta::default();
        for n in 0..20 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(size[0] as f32, size[1] as f32) / scale,
                )),
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(scale);
            let output = ctx.run_ui(input, |ui| {
                egui::Panel::top("tools")
                    .frame(egui::Frame::NONE)
                    .show_separator_line(false)
                    .exact_size(50.)
                    .show(ui, |ui| {
                        crate::ui::story_toolbar(ui, ui.max_rect().top(), editor)
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| crate::ui::story_canvas(ui, editor));
            });
            updates.append(output.textures_delta);
            jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
            if n < 18 {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
        let retired = crate::effects::upload_textures(&mut renderer, &gpu, updates);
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
        for id in retired {
            renderer.free_texture(&id);
        }
        let pixels = target.rgba(&gpu).unwrap();
        assert!(pixels.chunks_exact(4).filter(|p| p[0] > 150).count() > 300);
        if let Some(out) = std::env::var_os("ASTRAE_DATASET_PREVIEW_DIR") {
            fs::create_dir_all(&out).unwrap();
            image::save_buffer(
                PathBuf::from(out).join(format!("{name}.png")),
                &pixels,
                size[0],
                size[1],
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    };
    if let Some(path) = path {
        editor.open(path).unwrap();
        capture(&mut editor, "dataset", Mode::Record, [1360, 760], 1.);
        capture(&mut editor, "compact", Mode::Record, [1110, 630], 1.5);
        capture(&mut editor, "card", Mode::Preview, [1280, 720], 1.);
        capture(&mut editor, "fields", Mode::Fields, [920, 610], 1.);
        assert!(!editor.stories.current().unwrap().dirty());
    }
    editor
        .create_story_in("".into(), DocumentKind::Dataset)
        .unwrap();
    capture(&mut editor, "empty", Mode::Record, [740, 418], 1.);
    editor
        .stories
        .current_mut()
        .unwrap()
        .data_edit(Edit::Abilities);
    capture(&mut editor, "abilities", Mode::Record, [1240, 740], 1.);
}

#[test]
fn dataset_changing_asset_to_image_clears_invalid_path_and_uid() {
    let (dir, root) = project();
    let mut editor = Editor::new(dir.path(), "player".into()).unwrap();
    editor
        .create_story_in("".into(), DocumentKind::Dataset)
        .unwrap();
    let tab = editor.stories.current_mut().unwrap();
    let (id, path) = (tab.id, tab.path.clone());
    tab.data_edit(Edit::Add);
    tab.data_edit(Edit::ReplaceField(
        Some(1),
        Field::new("image", "Asset", Kind::Asset),
    ));
    let Content::Dataset(data) = &mut tab.content else {
        panic!()
    };
    data.records[0].set("image", json!("models/model.glb"));
    data.records[0]
        .uids
        .insert("image".into(), uuid::Uuid::new_v4().to_string());
    assert!(data.validate().is_ok());
    tab.data_edit(Edit::ReplaceField(
        Some(1),
        Field::new("image", "Image", Kind::Image),
    ));
    let Content::Dataset(data) = &tab.content else {
        panic!()
    };
    assert_eq!(data.records[0].text("image"), Some(""));
    assert!(!data.records[0].uids.contains_key("image"));
    assert!(data.validate().is_ok());
    editor.save_story(id).unwrap();
    assert!(Dataset::read(&root, &path).is_ok());
}
