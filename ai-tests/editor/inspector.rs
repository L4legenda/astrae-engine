use super::*;
use crate::editor::Editor;
use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Shape};

#[test]
fn one_scrub_is_one_undo_even_after_many_live_updates() {
    let (project, _) = crate::checks::project();
    let mut editor = Editor::new(project.path(), "player".into()).unwrap();
    editor.create();
    let tab = editor.tab();
    tab.selection.replace(Some(Target::Camera));
    tab.document.camera.fov_degrees = 58.5;
    let original = tab.document.clone();
    let initial = tab.undo_len();
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut time = 0.;
    let mut frame = |tab: &mut Tab, events| {
        time += 1. / 60.;
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(340., 240.))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| edit_properties(ui, tab, "обзор", &[]),
        );
        out.textures_delta.clear();
        out
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let out = frame(tab, vec![]);
    let at = out
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(t) if t.galley.text().starts_with("58") => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            _ => None,
        })
        .unwrap();
    for x in [60., -30.] {
        frame(tab, vec![Event::PointerMoved(at)]);
        frame(tab, vec![button(at, true)]);
        for i in 1..=10 {
            let revision = tab.draft_revision();
            frame(
                tab,
                vec![Event::PointerMoved(at + vec2(x * i as f32 / 10., 0.))],
            );
            if i >= 4 {
                assert_ne!(revision, tab.draft_revision());
            }
        }
        frame(tab, vec![button(at + vec2(x, 0.), false)]);
    }
    assert_eq!(tab.undo_len(), initial + 2);
    assert_eq!(tab.document.camera.fov_degrees, 64.5);
    tab.undo();
    assert_eq!(tab.document.camera.fov_degrees, 70.5);
    tab.undo();
    assert_eq!(tab.document, original);
    tab.redo();
    assert_eq!(tab.document.camera.fov_degrees, 70.5);
}

#[test]
#[ignore = "requires a graphics device"]
fn gpu_inspector_layouts_and_surface_preview() {
    use crate::{
        preview::{Preview, PreviewScene},
        sidebar::Sidebar,
        view::View,
    };
    use astrae_assets::materials::{Material3d, MaterialSlots, MaterialStack};
    use astrae_render::{Capture, Gpu, platform_instance};
    let (project, _) = crate::checks::project();
    let mut editor = Editor::new(project.path(), "player".into()).unwrap();
    editor
        .add_model("models/crate.glb".into(), Vec3::ZERO)
        .unwrap();
    let tab = editor.tab();
    let mesh = tab.document.nodes[0].id;
    tab.document.nodes[0].name = "Медный корпус".into();
    let mat = Material3d {
        name: "Медь".into(),
        albedo: [0.94, 0.44, 0.23],
        metallic: 1.,
        roughness: 0.22,
        ..Default::default()
    };
    tab.document.nodes[0].material = Some(Box::new(MaterialSlots {
        all: Some(MaterialStack {
            file: None,
            base: mat,
            passes: vec![],
        }),
        ..Default::default()
    }));
    let mut light = Node::new(100, "Свет витрины".into(), None);
    light.light = Some(SceneLight::new(LightKind::Spot));
    tab.document.nodes.push(light);
    let before = tab.document.clone();
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let format = Capture::FORMAT;
    let mut renderer = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
    crate::effects::install_buttons(&mut renderer, &gpu.device, format, false);
    crate::effects::install_stars(&mut renderer, &gpu.device, format);
    crate::effects::ui_material::install(&mut renderer, &gpu.device, format);
    let mut preview = Preview::new(&gpu, &mut renderer);
    let mut scene = PreviewScene::default();
    scene.sync(&before, &editor.root, false).unwrap();
    let mut view = View::default();
    let mut sidebar = Sidebar::default();
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mesh = Target::Node(mesh);
    let mut time = 0.;
    let mut seen = Vec::new();
    for (name, selection, page, w, h, dpi, query) in [
        ("object", mesh, 0, 310, 675, 1., ""),
        ("material", mesh, 1, 310, 745, 1., ""),
        ("narrow", mesh, 1, 274, 358, 1., ""),
        ("large", mesh, 1, 430, 780, 1.5, ""),
        ("light", Target::Node(100), 0, 298, 825, 1., ""),
        ("camera", Target::Camera, 0, 310, 616, 1., ""),
        ("environment", Target::Environment, 0, 310, 565, 1., ""),
        ("query", mesh, 1, 310, 550, 1., "roughness"),
    ] {
        editor.tab().selection.replace(Some(selection));
        sidebar.inspector_page = page;
        sidebar.query = query.into();
        sidebar.search_open = !query.is_empty();
        sidebar.sync_materials(&editor, &scene);
        let size = [(w as f32 * dpi) as u32, (h as f32 * dpi) as u32];
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32));
        let mut shapes = Vec::new();
        for _ in 0..4 {
            time += 1. / 30.;
            let mut input = RawInput {
                time: Some(time),
                screen_rect: Some(rect),
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(dpi);
            let output = ctx.run_ui(input, |ui| {
                preview.begin_material(&ctx);
                sidebar.inspector(ui, &mut editor, &mut view, rect);
            });
            let retired =
                crate::effects::upload_textures(&mut renderer, &gpu, output.textures_delta);
            for id in retired {
                renderer.free_texture(&id);
            }
            shapes = output.shapes;
        }
        for item in &shapes {
            if let Shape::Text(t) = &item.shape
                && t.pos.y >= 0.
                && t.pos.y < rect.height()
            {
                let label = t.galley.text();
                assert!(!label.contains("ID clash"), "{name} · {label}");
                seen.push(label.to_string());
            }
        }
        let jobs = ctx.tessellate(shapes, dpi);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: dpi,
        };
        let capture = Capture::new(&gpu, size[0], size[1]);
        let mut encoder = gpu.encoder();
        preview
            .encode_material(&gpu, &mut encoder, &scene, &editor.root, &ctx)
            .unwrap();
        let buffers =
            renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &capture.view,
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
        capture.copy(&mut encoder);
        gpu.queue
            .submit(buffers.into_iter().chain([encoder.finish()]));
        let image =
            image::RgbaImage::from_raw(size[0], size[1], capture.rgba(&gpu).unwrap()).unwrap();
        if let Some(folder) = std::env::var_os("ASTRAE_INSPECTOR_QA") {
            let folder = std::path::PathBuf::from(folder);
            std::fs::create_dir_all(&folder).unwrap();
            image.save(folder.join(format!("{name}.png"))).unwrap();
        }
        if name == "material" {
            assert!(
                image
                    .pixels()
                    .filter(|p| p.0[0] > 120 && p.0[0] > p.0[2].saturating_add(40))
                    .count()
                    > 400
            );
        }
        assert_eq!(
            editor.tab().document,
            before,
            "{name} changed the scene without input"
        );
    }
    for field in [
        "Материал",
        "Положение, м",
        "Шероховатость",
        "Источник света",
        "Окружение",
        "Объектив",
    ] {
        assert!(seen.iter().any(|s| s == field), "{field} not found");
    }
}

#[test]
fn shared_pass_updates_every_slot_and_unique_copies_stay_separate() {
    use astrae_assets::materials::{MaterialSlots, MaterialStack};
    let mut scene = Document::new("Links".into());
    let shared = Material3d {
        link: Some("link".into()),
        ..Default::default()
    };
    let mut node = Node::new(1, "A".into(), None);
    node.material = Some(Box::new(MaterialSlots {
        all: Some(MaterialStack {
            file: None,
            base: shared.clone(),
            passes: vec![shared.clone()],
        }),
        overlay: Some(MaterialStack {
            file: None,
            base: shared,
            passes: vec![Material3d::default()],
        }),
        ..Default::default()
    }));
    let mut other = node.clone();
    other.id = 2;
    scene.nodes = vec![node.clone(), other];
    node.material.as_mut().unwrap().all.as_mut().unwrap().passes[0].metallic = 0.7;
    material::update_links(&mut scene, 0, &mut node);
    scene.nodes[0] = node;
    for n in &scene.nodes {
        for material in n.material.as_ref().unwrap().iter() {
            assert_eq!(
                material.metallic,
                if material.link.is_some() { 0.7 } else { 0. }
            );
        }
    }
}

#[test]
fn material_preset_is_portable_unique_and_tracks_moved_textures() {
    use crate::files;
    use astrae_assets::materials::{Map, MaterialStack};
    use std::{fs, path::Path};
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let before = Path::new("цвет.png");
    let after = Path::new("холст.png");
    fs::write(root.join(before), b"image").unwrap();
    let mut stack = MaterialStack::default();
    stack.base.name = "Сталь / 1".into();
    stack.base.link = Some("local".into());
    stack.base.metallic = 1.;
    stack.passes.push(Material3d {
        roughness: 0.24,
        ..Default::default()
    });
    stack.passes[0].maps.insert(
        Map::Albedo,
        TextureSource::File {
            path: "цвет.png".into(),
            uid: None,
        },
    );
    let first = files::material::save(root, Path::new(""), stack.clone()).unwrap();
    stack.base.metallic = 0.4;
    let second = files::material::save(root, Path::new(""), stack).unwrap();
    assert_ne!(first, second);
    assert_eq!(
        files::material::read(root, &first).unwrap().base.metallic,
        1.
    );
    assert_eq!(
        files::operations::references(root, before).unwrap().len(),
        2
    );
    files::move_entry(root, before, after).unwrap();
    let loaded = files::material::read(root, &second).unwrap();
    assert_eq!(loaded.base.metallic, 0.4);
    assert!(loaded.base.link.is_none());
    assert_eq!(loaded.passes[0].roughness, 0.24);
    assert_eq!(loaded.references().next(), Some(("холст.png", None)));
    fs::write(
        root.join(&second),
        br#"{"version":1,"material":{"base":{"opacity":4}}}"#,
    )
    .unwrap();
    assert!(files::material::read(root, &second).is_err());
    assert!(files::material::read(root, Path::new("../outside.material3d")).is_err());
}

#[test]
fn a_material_scrub_creates_one_override_and_undo_restores_import() {
    let (project, _) = crate::checks::project();
    let mut editor = Editor::new(project.path(), "player".into()).unwrap();
    editor
        .add_model("models/crate.glb".into(), Vec3::ZERO)
        .unwrap();
    let tab = editor.tab();
    tab.selection
        .replace(Some(Target::Node(tab.document.nodes[0].id)));
    let before = tab.document.clone();
    let initial = tab.undo_len();
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut time = 0.;
    let source = [Material3d {
        roughness: 0.47,
        ..Default::default()
    }];
    let mut frame = |tab: &mut Tab, events| {
        time += 1. / 60.;
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(308., 760.))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                show_properties(
                    ui,
                    tab,
                    "roughness",
                    &mut InspectorAssets {
                        entries: &[],
                        textures: &mut Default::default(),
                        library: &mut Default::default(),
                        published: false,
                        root: project.path(),
                        save: None,
                    },
                    true,
                    &source,
                )
            },
        );
        out.textures_delta.clear();
        out
    };
    let output = frame(tab, vec![]);
    assert_eq!(tab.document, before);
    let at = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(t) if t.galley.text().contains("0.47") => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            _ => None,
        })
        .unwrap();
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(tab, vec![Event::PointerMoved(at)]);
    frame(tab, vec![button(at, true)]);
    for i in 1..=10 {
        frame(tab, vec![Event::PointerMoved(at + vec2(i as f32 * 3., 0.))]);
    }
    frame(tab, vec![button(at + vec2(30., 0.), false)]);
    assert_eq!(tab.undo_len(), initial + 1);
    assert!(
        tab.document.nodes[0]
            .material
            .as_ref()
            .unwrap()
            .all
            .as_ref()
            .unwrap()
            .base
            .roughness
            > 0.47
    );
    tab.undo();
    assert_eq!(tab.document, before);
    tab.redo();
    assert!(tab.document.nodes[0].material.is_some());
}

#[test]
fn model_preview_opens_in_a_new_editable_scene_without_overwriting_the_source() {
    let (project, _) = crate::checks::project();
    let mut editor = Editor::new(project.path(), "player".into()).unwrap();
    let path = std::path::PathBuf::from("models/crate.glb");
    let bytes = std::fs::read(editor.root.join(&path)).unwrap();
    editor.open_model(path.clone()).unwrap();
    let preview = editor.active;
    let original = editor.tab().document.clone();
    editor.scene_from_model_preview().unwrap();
    assert_ne!(editor.active, preview);
    assert!(has_materials(editor.tab()));
    assert_eq!(editor.tab().document, original);
    assert!(editor.tab().path.is_none());
    assert!(editor.tabs[preview].is_model);
    assert_eq!(editor.tabs[preview].path.as_deref(), Some(path.as_path()));
    assert_eq!(std::fs::read(editor.root.join(path)).unwrap(), bytes);
}

#[test]
fn published_material_keeps_drafts_local_and_protects_a_newer_file() {
    use crate::files::material as files;
    use astrae_assets::materials::{MaterialFile, MaterialStack, ProjectMaterial};
    use std::path::Path;
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut original = MaterialStack::default();
    original.base.name = "Эмаль".into();
    let relative = files::save(root, Path::new(""), original.clone()).unwrap();
    let mut link = MaterialFile::new(&relative).unwrap();
    let source = ProjectMaterial::read(root, &link).unwrap();
    link.edited_from = Some(source.revision);
    let mut draft = source.material;
    draft.file = Some(link.clone());
    draft.base.roughness = 0.26;
    assert_eq!(files::read(root, &relative).unwrap(), original);
    let mut competing = draft.clone();
    competing.base.name = "Из другого окна".into();
    let live = files::publish(root, &draft).unwrap();
    assert!(live.follows_file());
    assert_eq!(live.file.as_ref().unwrap().path, "Эмаль.material3d");
    assert!(files::publish(root, &competing).is_err());
    let saved = files::read(root, &relative).unwrap();
    assert_eq!(saved.base.roughness, 0.26);
    assert_eq!(saved.base.name, "Эмаль");
    assert!(saved.file.is_none());
    assert!(ProjectMaterial::encode(live).is_err());
}

#[test]
fn scene_parameters_scrub_undo_and_survive_save() {
    use astrae_assets::authoring::native;
    use bevy_scene_format::{Entity, Scene};
    use serde_json::json;
    let (project, assets) = crate::checks::project();
    let mut scene = Scene::new("Parameters");
    scene.entities.push(Entity::new("object"));
    let gradient = json!({"start":[0.,0.,1.],"middle":[0.,1.,0.],"end":[1.,0.,0.],"midpoint":0.5});
    scene
        .settings
        .insert("effect".into(), json!({"time": 4.5, "gradient":gradient}));
    scene.settings.insert(
        "astrae.inspector.v1".into(),
        json!({
            "object": {"title":"Parameters","setting":"effect","gradient":gradient,"fields":[
                {"target":"time","label":"Time","min":0.1,"max":30,"default":4.5,"step":0.1},
                {"target":"scale_xz","label":"Width","min":0.1,"max":3,"default":1,"step":0.01}
            ]}
        }),
    );
    let path = assets.join("object.scene");
    std::fs::write(&path, serde_json::to_vec(&scene).unwrap()).unwrap();
    let mut editor = Editor::new(project.path(), "player".into()).unwrap();
    editor.open("object.scene".into()).unwrap();
    let tab = editor.tab();
    let id = tab.document.nodes[0].id;
    tab.selection.replace(Some(Target::Node(id)));
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let frame = |tab: &mut Tab, events| {
        ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(340., 510.))),
                events,
                ..Default::default()
            },
            |ui| edit_properties(ui, tab, "parameters", &[]),
        )
    };
    let scrub = |tab: &mut Tab, label: &str| {
        let out = frame(tab, vec![]);
        let at = out
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(egui::pos2(200., t.pos.y + t.galley.rect.center().y))
                }
                _ => None,
            })
            .unwrap();
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(tab, vec![Event::PointerMoved(at)]);
        frame(tab, vec![button(at, true)]);
        let end = at + vec2(20., 0.);
        frame(tab, vec![Event::PointerMoved(at + vec2(10., 0.))]);
        frame(tab, vec![Event::PointerMoved(end)]);
        frame(tab, vec![button(end, false)]);
    };
    assert!(!tab.dirty());
    let current = |tab: &Tab| tab.document.native.as_ref().unwrap().gradient(id).unwrap();
    let original = current(tab);
    scrub(tab, "Переход, %");
    let adjusted = current(tab);
    assert!(adjusted.midpoint > original.midpoint);
    assert!(tab.dirty());
    tab.undo();
    assert_eq!(current(tab), original);
    assert!(!tab.dirty());
    scrub(tab, "Time");
    assert!(tab.dirty());
    tab.undo();
    assert!(!tab.dirty());
    tab.redo();
    assert!(tab.dirty());
    scrub(tab, "Width");
    scrub(tab, "Переход, %");
    let edited = current(tab);
    assert!(edited.midpoint > original.midpoint);
    let expected = transform::scale(&tab.document.nodes[0]);
    assert!(expected.x > 1. && expected.z == expected.x && expected.y == 1.);
    let duration = tab
        .document
        .native
        .as_ref()
        .unwrap()
        .setting("effect")
        .unwrap()["time"]
        .as_f64()
        .unwrap();
    assert!(duration > 4.5);
    editor.save(editor.active, "object.scene".into()).unwrap();
    assert!(!editor.tab().dirty());
    let reopened = native::open(&path, &assets).unwrap();
    assert_eq!(transform::scale(&reopened.nodes[0]), expected);
    assert_eq!(
        reopened
            .native
            .as_ref()
            .unwrap()
            .gradient(reopened.nodes[0].id),
        Some(edited)
    );
    assert_eq!(
        reopened.native.unwrap().setting("effect").unwrap()["time"],
        duration
    );
}
