use super::project;
use crate::{
    editor::{Dialog, Editor},
    files::{self, pair},
};
use astrae_assets::registry;
use std::{fs, path::Path};

#[path = "browser_import.rs"]
mod conversion;

#[test]
fn image_tabs_are_read_only_and_do_not_change_the_scene() {
    let (dir, root) = project();
    image::RgbaImage::new(90, 30)
        .save(root.join("alpha.png"))
        .unwrap();
    fs::write(root.join("icon.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="25"><circle cx="10" cy="10" r="8" fill="red"/></svg>"#).unwrap();
    let mut editor = Editor::new(dir.path(), "astrae".into()).unwrap();
    let scene = editor.tab().document.clone();
    editor.open("alpha.png".into()).unwrap();
    assert!(editor.active_scene().is_none());
    assert!(editor.is_file_open(Path::new("alpha.png")));
    assert!(!editor.tab().dirty());
    assert!(editor.save(1, "unsafe.scene".into()).is_err());
    let alpha = crate::images::decode(&root.join("alpha.png"), [30, 15]).unwrap();
    assert_eq!(alpha.source_size(), egui::vec2(90., 30.));
    assert_eq!(alpha.resolution(), [30, 10]);
    assert!(alpha.pixels().iter().all(|pixel| pixel.a() == 0));
    editor.browse_image("icon.svg".into()).unwrap();
    let vector = crate::images::decode(&root.join("icon.svg"), [128, 128]).unwrap();
    assert_eq!(vector.source_size(), egui::vec2(50., 25.));
    assert!(vector.pixels().iter().any(|pixel| pixel.r() == 255));
    assert_eq!(editor.tabs.len(), 2);
    assert_eq!(editor.tab().source_path(), Some(Path::new("icon.svg")));
    editor.close(1);
    assert!(editor.active_scene().is_some());
    assert!(editor.tab().document == scene);
}

#[test]
fn background_scan_finds_external_moves_and_environment_titles_without_dirtying_a_scene() {
    let (_dir, root, mut editor) = with_pair();
    let src = Path::new("models/crate.glb");
    let dest = Path::new("models/Ящик.glb");
    let env = Path::new("models/scene-123.env.json");
    editor.add_model(src.into(), glam::Vec3::Z).unwrap();
    editor.save(0, "test.scene".into()).unwrap();
    editor.browser.visible = true;
    editor.browser.selected = Some(src.into());
    fs::rename(root.join(src), root.join(dest)).unwrap();
    fs::rename(
        root.join(src.with_extension("editdata")),
        root.join(dest.with_extension("editdata")),
    )
    .unwrap();
    fs::write(
        root.join(env),
        r#"{"version":1,"name":"Ночная мастерская"}"#,
    )
    .unwrap();
    let wake = egui::Context::default();
    let start = std::time::Instant::now();
    while editor.browser.describe(env).is_none() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(8),
            "{}",
            editor.status
        );
        editor.poll_browser(&wake);
        std::thread::yield_now();
    }
    assert_eq!(
        editor.browser.describe(env).unwrap().name,
        "Ночная мастерская"
    );
    assert_eq!(editor.browser.selected.as_deref(), Some(dest));
    assert_eq!(editor.tab().document.nodes[0].mesh.as_deref(), Some(dest));
    assert!(!editor.tab().dirty());
    assert!(editor.browser.entries.iter().any(|e| e.path == dest));
}

#[test]
fn refresh_handles_missing_folders_and_explicit_relink_without_losing_transforms() {
    let (_dir, root, mut editor) = with_pair();
    let model = Path::new("models/crate.glb");
    editor.add_model(model.into(), glam::Vec3::X).unwrap();
    editor.save(0, "original.scene".into()).unwrap();
    editor.browser.enter("models".into());
    editor.browser.query = "crate".into();
    let index = registry::index(&root).unwrap();
    let uid = index.uid("models/crate.glb").unwrap().to_string();
    fs::rename(root.join("models"), root.parent().unwrap().join("external")).unwrap();
    editor.refresh().unwrap();
    assert!(editor.browser.folder.as_os_str().is_empty());
    assert!(editor.browser.query.is_empty());
    assert!(editor.browser.missing.iter().any(|(id, _)| id == &uid));
    let new = Path::new("replacement.glb");
    let mut bytes = fs::read(root.parent().unwrap().join("external/crate.glb")).unwrap();
    let end = bytes.len() - 1;
    bytes[end] ^= 1;
    fs::write(root.join(new), bytes).unwrap();
    editor.refresh().unwrap();
    assert!(editor.relink(&uid, Path::new("original.scene")).is_err());
    editor.relink(&uid, new).unwrap();
    assert_eq!(
        registry::index(&root)
            .unwrap()
            .resolve("models/crate.glb", Some(&uid)),
        "replacement.glb"
    );
    assert_eq!(editor.tab().document.nodes[0].mesh.as_deref(), Some(new));
    assert_eq!(
        editor.tab().document.nodes[0].transform.translation,
        [1., 0., 0.]
    );
    assert!(!editor.tab().dirty());
}

#[test]
fn all_primitives_roundtrip_through_the_native_loader_and_bevy_sidecar() {
    use files::model::primitives::{Settings, Shape};
    let (_dir, root, _editor) = with_pair();
    let _lock = files::transfer::Lock::idle(&root).unwrap();
    for shape in Shape::ALL {
        let model = Settings {
            shape,
            ..Default::default()
        }
        .build(shape.label())
        .unwrap();
        let part = &model.parts[0];
        for tri in part.indices.chunks_exact(3) {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|id| part.vertices[id as usize]);
            let cross = (b.point - a.point).cross(c.point - a.point);
            assert!(cross.dot(a.normal + b.normal + c.normal) > 0., "{shape:?}");
        }
        let file = model
            .publish(&root, Path::new(&format!("{}.glb", shape.label())), false)
            .unwrap();
        let (game, edit) = pair::read(&root.join(&file)).unwrap().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&edit).unwrap();
        let header = u32::from_le_bytes(game[12..16].try_into().unwrap()) as usize;
        let gltf: serde_json::Value = serde_json::from_slice(&game[20..20 + header]).unwrap();
        assert_eq!(json["document"], gltf);
        assert_eq!(
            json["shared"][0]["len"].as_u64().unwrap() as usize,
            game.len() - header - 28
        );
        let mut assets = astrae_assets::Assets::default();
        assets
            .load_mesh_preview(&root.join(file))
            .unwrap_or_else(|e| panic!("{shape:?} {e}"));
    }
}

#[test]
fn creation_writes_only_inside_the_context_folder_and_preserves_tabs() {
    use crate::editor::creation::Kind;
    let (_temp, root, mut editor) = with_pair();
    let scene = editor.tab().document.clone();
    let folder = Path::new("models");
    for (kind, name) in [
        (Kind::Image, "Сетка.png"),
        (Kind::Scene, "Площадка.scene"),
        (Kind::Fog, "Утро.fog"),
        (Kind::Primitive, "Куб.glb"),
    ] {
        editor.browser.enter("".into());
        editor.request_creation(folder.to_owned(), kind);
        let Some(Dialog::Create(mut form)) = editor.dialog.take() else {
            panic!()
        };
        form.name = "../exit".into();
        assert!(editor.create_resource(&form).is_err());
        form.name = "CON".into();
        assert!(editor.create_resource(&form).is_err());
        form.name = name.into();
        if kind == Kind::Image {
            form.width = 8192;
            form.height = 8192;
            assert!(editor.create_resource(&form).is_err());
            form.width = 345;
            form.height = 123;
        }
        editor.create_resource(&form).unwrap();
        assert!(editor.create_resource(&form).is_err());
        assert!(!root.join(name).exists());
        assert_eq!(editor.tabs.len(), 1);
        assert!(editor.tab().document == scene);
        assert_eq!(
            editor.browser.selected.as_deref(),
            Some(folder.join(name).as_path())
        );
    }
    let dir = root.join(folder);
    let image = image::open(dir.join("Сетка.png")).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (345, 123));
    assert_eq!(image.get_pixel(10, 10)[3], 0);
    let fog: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("Утро.fog")).unwrap()).unwrap();
    assert_eq!(fog["size"], serde_json::json!([10., 2., 10.]));
    let scene = astrae_assets::authoring::native::read_source(&dir.join("Площадка.scene")).unwrap();
    assert_eq!(scene.name, "Площадка");
    assert!(pair::read(&dir.join("Куб.glb")).unwrap().is_some());
    editor.create_folder_in(folder, Path::new("Декор")).unwrap();
    assert!(dir.join("Декор").is_dir());
    for character in [false, true] {
        editor.browser.enter("".into());
        editor
            .create_story_in(folder.to_owned(), character)
            .unwrap();
        let tab = editor.stories.current().unwrap();
        assert_eq!(tab.path.parent(), Some(folder));
        assert!(root.join(&tab.path).is_file());
    }
}

#[test]
fn image_references_are_portable_editor_only_snapshots() {
    use astrae_assets::{Assets, authoring::Document};
    use files::model::reference::Reference;
    let (dir, root) = project();
    let source = Path::new("план.png");
    image::RgbaImage::from_pixel(24, 12, image::Rgba([190, 23, 50, 120]))
        .save(root.join(source))
        .unwrap();
    let mut editor = Editor::new(dir.path(), "astrae".into()).unwrap();
    let first = Reference::prepare(&root, source).unwrap();
    let mut assets = Assets::default();
    let mesh = first.preview(&mut assets).unwrap();
    assert!(!root.join(astrae_assets::files::IMAGE_REFERENCES).exists());
    let material = assets.model(assets.scene_model(mesh).unwrap()).nodes[0].primitives[0].material;
    let pbr = assets.pbr_material(material);
    assert!(pbr.unlit && pbr.double_sided && pbr.base_color_texture.is_some());
    assert_eq!(pbr.alpha_mode, astrae_assets::model::AlphaMode::Blend);
    editor.add_reference(first, glam::Vec3::X).unwrap();
    let path = editor.tab().document.nodes[0].mesh.clone().unwrap();
    assert!(astrae_assets::files::is_image_reference(&path));
    let other = Reference::prepare(&root, source).unwrap();
    assert_eq!(other.publish(&root).unwrap(), path);
    assert!(!files::scan(&root).unwrap().iter().any(|e| e.path == path));
    editor.save(0, "ref.scene".into()).unwrap();
    fs::remove_file(root.join(source)).unwrap();
    let scene = Document::open(&root.join("ref.scene"), &root).unwrap();
    assert_eq!(scene.nodes[0].mesh.as_ref(), Some(&path));
    assert!(
        scene
            .load(&root, &mut Assets::default())
            .unwrap()
            .objects
            .is_empty()
    );
    assert!(Assets::default().load_scene_mesh(&root.join(path)).is_ok());
}

#[test]
fn quitting_another_editor_preserves_the_owners_undo_stack() {
    let (dir, root, mut editor) = with_pair();
    let other = Editor::new(dir.path(), "astrae".into()).unwrap();
    let ctx = egui::Context::default();
    let model = Path::new("models/crate.glb");
    editor.request_delete_file(model).unwrap();
    finish(&mut editor, &ctx);
    assert!(!root.join(model).exists());
    drop(other);
    editor.restore_last_deleted_file(&ctx).unwrap();
    editor.wait_for_trash_update(&ctx);
    assert!(pair::read(&root.join(model)).unwrap().is_some());
}

#[test]
fn interrupted_pair_publication_resumes_only_if_names_still_match() {
    let (_temp, root, _editor) = with_pair();
    let model = Path::new("models/crate.glb");
    let state = root.join(".astrae-engine");
    let id = uuid::Uuid::new_v4().to_string();
    let pending = state.join(format!("pair-{id}"));
    fs::create_dir(&pending).unwrap();
    let side = root.join(model.with_extension("editdata"));
    fs::hard_link(root.join(model), pending.join("model.glb")).unwrap();
    fs::rename(&side, pending.join("model.editdata")).unwrap();
    fs::write(
        state.join("pending-model.json"),
        serde_json::to_vec(&serde_json::json!({"relative":model,"slot":id})).unwrap(),
    )
    .unwrap();
    fs::write(&side, b"newer external file").unwrap();
    let lock = files::transfer::Lock::acquire(&root).unwrap();
    assert!(lock.recover().is_err());
    assert_eq!(fs::read(&side).unwrap(), b"newer external file");
    assert!(pair::pending(&root));
    fs::remove_file(&side).unwrap();
    lock.recover().unwrap();
    assert!(!pair::pending(&root));
    assert!(pair::read(&root.join(model)).unwrap().is_some());
}

fn with_pair() -> (tempfile::TempDir, std::path::PathBuf, Editor) {
    let (dir, root) = project();
    let game = fs::read(root.join("models/crate.glb")).unwrap();
    let json_len = u32::from_le_bytes(game[12..16].try_into().unwrap()) as usize;
    let document = serde_json::from_slice(&game[20..20 + json_len]).unwrap();
    let edit = pair::encode(&game, document, game.len() - 28 - json_len, &[]).unwrap();
    fs::write(root.join("models/crate.editdata"), edit).unwrap();
    let editor = Editor::new(dir.path(), "astrae".into()).unwrap();
    (dir, root, editor)
}

fn finish(editor: &mut Editor, ctx: &egui::Context) {
    for time in [0., 0., 0., 1.] {
        editor.advance_browser_deletion(time, ctx);
    }
    editor.wait_for_trash_update(ctx);
}

#[test]
fn used_pair_has_one_confirmation_and_one_undo_even_with_an_identical_copy() {
    let (_d, root, mut editor) = with_pair();
    let model = Path::new("models/crate.glb");
    let side = model.with_extension("editdata");
    let bytes = fs::read(root.join(&side)).unwrap();
    let uid = registry::index(&root)
        .unwrap()
        .uid("models/crate.glb")
        .unwrap()
        .to_owned();
    editor.duplicate_file(model).unwrap();
    editor.add_model(model.into(), glam::Vec3::X).unwrap();
    editor.save(0, "room.scene".into()).unwrap();
    editor.create();
    editor.add_model(model.into(), glam::Vec3::Y).unwrap();
    editor.request_delete_file(model).unwrap();
    let Some(Dialog::DeleteFile(check, true)) = editor.dialog.take() else {
        panic!()
    };
    assert_eq!(check.references.len(), 2);
    assert!(check.references["room.scene"]);
    assert!(check.edits.is_some());
    assert!(editor.deletion.pending.is_none());
    assert!(root.join(model).exists());
    editor.confirm_delete(*check).unwrap();
    let ctx = egui::Context::default();
    finish(&mut editor, &ctx);
    assert!(!root.join(model).exists());
    assert!(!root.join(&side).exists());
    assert_eq!(editor.tabs[0].document.nodes.len(), 1);
    assert_eq!(
        editor.tabs[0].document.nodes[0].transform.translation,
        [1., 0., 0.]
    );
    for path in ["room.scene", "also.astrae.scene"] {
        editor.save(0, path.into()).unwrap();
        let saved = fs::read_to_string(root.join(path)).unwrap();
        assert!(!saved.contains(".astrae-engine/missing"), "{saved}");
        assert!(saved.contains("crate.glb"));
        assert!(saved.contains(&uid));
    }
    fs::write(root.join(&side), b"occupied").unwrap();
    assert!(editor.restore_last_deleted_file(&ctx).is_err());
    assert!(!root.join(model).exists());
    assert_eq!(fs::read(root.join(&side)).unwrap(), b"occupied");
    fs::remove_file(root.join(&side)).unwrap();
    let versions: Vec<_> = editor.tabs.iter().map(|tab| tab.draft_revision()).collect();
    editor.restore_last_deleted_file(&ctx).unwrap();
    editor.wait_for_trash_update(&ctx);
    assert!(
        editor
            .tabs
            .iter()
            .map(|tab| tab.draft_revision())
            .eq(versions)
    );
    assert_eq!(fs::read(root.join(side)).unwrap(), bytes);
    assert_eq!(
        registry::index(&root).unwrap().uid("models/crate.glb"),
        Some(uid.as_str())
    );
}

#[test]
fn trash_rechecks_documents_after_capture_and_preserves_damaged_edit_data() {
    let (_d, root, mut editor) = with_pair();
    let model = Path::new("models/crate.glb");
    editor.request_delete_file(model).unwrap();
    editor.add_model(model.into(), glam::Vec3::ZERO).unwrap();
    finish(&mut editor, &egui::Context::default());
    assert!(matches!(editor.dialog.take(), Some(Dialog::DeleteFile(..))));
    assert!(root.join(model).is_file());
    let side = root.join(model.with_extension("editdata"));
    let mut edit: serde_json::Value = serde_json::from_slice(&fs::read(&side).unwrap()).unwrap();
    edit["game_digest"] = serde_json::json!(vec![0; 32]);
    let bad = serde_json::to_vec(&edit).unwrap();
    fs::write(&side, &bad).unwrap();
    assert!(editor.request_delete_file(model).is_err());
    assert!(editor.duplicate_file(model).is_err());
    assert!(editor.move_file(model, Path::new("bad.glb")).is_err());
    editor.open_model(model.into()).unwrap();
    assert!(editor.status.contains(".editdata"));
    assert!(editor.tab().is_model);
    assert_eq!(fs::read(&side).unwrap(), bad);
    assert!(root.join(model).is_file());
}

#[test]
fn pair_rejects_overflowing_buffer_views_and_a_replaced_second_link() {
    let (_dir, root, _editor) = with_pair();
    let _guard = files::transfer::Lock::idle(&root).unwrap();
    let model = Path::new("models/crate.glb");
    let path = root.join(model);
    let side = path.with_extension("editdata");
    let edit = fs::read(&side).unwrap();
    let mut invalid: serde_json::Value = serde_json::from_slice(&edit).unwrap();
    invalid["document"]["bufferViews"][0]["byteOffset"] = u64::MAX.into();
    fs::write(&side, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert!(pair::read(&path).is_err());
    fs::write(&side, &edit).unwrap();
    let staged = root.join(".astrae-engine/backup.glb");
    fs::hard_link(&path, &staged).unwrap();
    fs::hard_link(&side, staged.with_extension("editdata")).unwrap();
    fs::remove_file(&side).unwrap();
    fs::write(&side, b"replacement").unwrap();
    assert!(pair::commit(&root, model, &staged, true).is_err());
    assert_eq!(fs::read(&side).unwrap(), b"replacement");
    assert_eq!(fs::read(&path).unwrap(), fs::read(&staged).unwrap());
    assert_eq!(fs::read(staged.with_extension("editdata")).unwrap(), edit);
    assert!(!pair::pending(&root));
}

#[test]
fn paired_duplicates_and_rename_reserve_both_names_and_roll_back() {
    let (_d, root, mut editor) = with_pair();
    let model = Path::new("models/crate.glb");
    let occupied = root.join("models/crate — копия.editdata");
    fs::write(&occupied, b"unrelated").unwrap();
    editor.duplicate_file(model).unwrap();
    let copy = editor.browser.selected.clone().unwrap();
    assert_eq!(copy, Path::new("models/crate — копия 2.glb"));
    assert!(pair::read(&root.join(copy)).unwrap().is_some());
    assert_eq!(fs::read(&occupied).unwrap(), b"unrelated");
    assert!(
        editor
            .move_file(model, Path::new("models/crate — копия.glb"))
            .is_err()
    );
    editor.add_model(model.into(), glam::Vec3::ZERO).unwrap();
    editor.save(0, "file.scene".into()).unwrap();
    let new = Path::new("renamed.glb");
    let failed =
        files::move_entry_using(&root, model, new, |_, _| anyhow::bail!("simulated failure"));
    assert!(failed.is_err());
    assert!(pair::read(&root.join(model)).unwrap().is_some());
    assert!(!root.join(new.with_extension("editdata")).exists());
    editor.move_file(model, new).unwrap();
    assert!(pair::read(&root.join(new)).unwrap().is_some());
    assert_eq!(editor.tab().document.nodes[0].mesh.as_deref(), Some(new));
    assert!(
        fs::read_to_string(root.join("file.scene"))
            .unwrap()
            .contains("renamed.glb")
    );
}
