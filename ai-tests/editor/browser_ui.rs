//! Frame-level regression tests for the drawer, shortcuts and viewer.
use super::{dialogs, image_viewer::Viewer, shortcuts::shortcuts};
use crate::{
    browser_ui::Drawer,
    editor::{Dialog, Editor, creation::Kind},
    files::model::primitives::Shape,
    view::View,
};
use egui::{Context, Event, FullOutput, Key, Modifiers, Pos2, RawInput, Rect, Vec2, pos2, vec2};
use std::{fs, path::Path, time::Duration};

#[path = "translation_ui.rs"]
mod translation_ui;

struct Rig {
    ctx: Context,
    drawer: Drawer,
    image: Viewer,
    model: View,
    scene_toolbar: bool,
    editor: Editor,
    view: View,
    _project: tempfile::TempDir,
    size: Vec2,
    dpi: f32,
    time: f64,
}

#[test]
fn outliner_context_menu_renames_the_clicked_row_without_shortcut_labels() {
    let mut rig = Rig::new();
    rig.editor.browser.visible = false;
    rig.editor
        .tab()
        .insert("Камера для теста".into(), None, glam::Vec3::ZERO);
    let target = rig.editor.tab().selected_node().unwrap();
    rig.editor
        .tab()
        .insert("Другой объект".into(), None, glam::Vec3::ZERO);
    let row = label(&rig.settle(), "Камера для теста").unwrap();
    rig.click(row, egui::PointerButton::Secondary);
    let menu = rig.settle();
    assert!(label(&menu, "Ctrl+D").is_none());
    assert!(label(&menu, "Delete").is_none());
    let rename = label(&menu, "Переименовать…").unwrap();
    rig.click(rename, egui::PointerButton::Primary);
    let Some(Dialog::Rename { node, name, .. }) = &mut rig.editor.dialog else {
        panic!("Rename dialog did not open");
    };
    assert_eq!(*node, target);
    assert_eq!(name, "Камера для теста");
    *name = "Новый ракурс".into();
    rig.key(rename, Key::Enter, Modifiers::NONE);
    assert!(label(&rig.settle(), "Новый ракурс").is_some());
    rig.key(row, Key::Z, Modifiers::CTRL);
    assert!(label(&rig.settle(), "Камера для теста").is_some());
}

fn label(output: &FullOutput, name: &str) -> Option<Pos2> {
    output.shapes.iter().find_map(|shape| {
        if let egui::Shape::Text(text) = &shape.shape
            && text.galley.text() == name
        {
            return Some(text.pos + text.galley.size() * 0.5);
        }
        None
    })
}

impl Rig {
    fn new() -> Self {
        let (project, root) = crate::checks::project();
        fs::create_dir_all(root.join("models/Декор")).unwrap();
        fs::write(root.join("заметки.txt"), "текст").unwrap();
        let mut editor = Editor::new(project.path(), "astrae".into()).unwrap();
        editor.browser.visible = true;
        let ctx = Context::default();
        crate::theme::style(&ctx);
        Self {
            ctx,
            editor,
            drawer: Drawer::default(),
            image: Viewer::default(),
            model: View::model_view(),
            scene_toolbar: false,
            view: View::default(),
            size: vec2(1120., 582.),
            dpi: 1.,
            time: 0.,
            _project: project,
        }
    }

    fn frame(&mut self, input: RawInput) -> FullOutput {
        let mut out = self.render_frame(input);
        out.textures_delta.clear();
        out
    }

    fn render_frame(&mut self, mut input: RawInput) -> FullOutput {
        self.time += 1. / 30.;
        input.time = Some(self.time);
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, self.size));
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(self.dpi);
        let editor = &mut self.editor;
        self.ctx.run_ui(input, |ui| {
            if editor.dialog.is_none() {
                shortcuts(ui.ctx(), editor, &mut self.view, &Default::default());
            }
            if editor.browser.visible {
                if editor.dialog.is_some() {
                    ui.disable();
                }
                self.drawer.show(ui, editor, &self.view);
            } else if editor.active_tab().is_some_and(|t| t.is_image()) {
                self.image.show(ui, editor, None);
            } else if self.scene_toolbar || editor.active_tab().is_some_and(|t| t.is_model) {
                super::toolbar::toolbar(ui, 0., editor, &mut self.view, &mut self.model);
            } else if editor.active_scene().is_some() {
                crate::sidebar::Sidebar::default().show(ui, editor, &mut self.view);
            }
            dialogs::show(ui.ctx(), editor, &mut self.view);
        })
    }

    fn settle(&mut self) -> FullOutput {
        self.frame(Default::default());
        self.frame(Default::default())
    }

    fn key(&mut self, p: Pos2, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(RawInput {
                events: vec![
                    Event::ModifiersChanged(modifiers),
                    Event::PointerMoved(p),
                    Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    },
                ],
                ..Default::default()
            });
        }
    }
    fn click(&mut self, p: Pos2, button: egui::PointerButton) {
        for pressed in [true, false] {
            self.frame(RawInput {
                events: vec![
                    Event::PointerMoved(p),
                    Event::PointerButton {
                        pos: p,
                        button,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            });
        }
    }
}

#[test]
fn translation_exit_prompt_shrinks_after_the_language_form() {
    use crate::editor::translations::Form;

    for (width, dpi) in [(1120., 1.), (840., 1.5), (340., 2.)] {
        let mut rig = Rig::new();
        rig.size = vec2(width, 510.);
        rig.dpi = dpi;
        rig.editor.browser.visible = false;
        rig.editor.open_translation_page(false).unwrap();
        let Some(Dialog::Project(project)) = &mut rig.editor.dialog else {
            panic!("Expected translation workspace")
        };
        project.translations.as_mut().unwrap().form = Some(Form::Language {
            source: false,
            code: "en".into(),
            name: "English".into(),
        });
        let add = label(&rig.settle(), "Добавить").unwrap();
        rig.click(add, egui::PointerButton::Primary);
        rig.settle();
        rig.key(Pos2::ZERO, Key::Escape, Modifiers::NONE);
        let mut prompt = rig.settle();
        // The translation workspace underneath has its own Save button.
        prompt.shapes.reverse();
        let save = label(&prompt, "Сохранить").unwrap();
        let cancel = label(&prompt, "Отмена").unwrap();
        let discard = label(&prompt, "Выйти без сохранения").unwrap();
        let bounds = rig
            .ctx
            .memory(|m| m.area_rect(m.top_modal_layer()?.id))
            .unwrap();
        assert!(bounds.height() < 200., "{bounds:?}");
        assert!(bounds.left() >= 0. && bounds.right() <= width);
        assert!(
            [save, cancel, discard]
                .into_iter()
                .all(|p| bounds.contains(p))
        );
        assert!((save.y - cancel.y).abs() < 1. && cancel.x < save.x);
        if width >= 480. {
            assert!((discard.y - cancel.y).abs() < 1. && discard.x < cancel.x);
        } else {
            assert!((discard.y - cancel.y).abs() > 32.);
        }
        rig.click(cancel, egui::PointerButton::Primary);
        let Some(Dialog::Project(project)) = &rig.editor.dialog else {
            panic!("Cancel should keep the workspace open")
        };
        let draft = project.translations.as_ref().unwrap();
        assert!(draft.dirty && draft.form.is_none());
    }
}

#[test]
fn play_scene_button_and_f6_launch_immediately() {
    for (width, shortcut) in [(1120., false), (480., true)] {
        let mut rig = Rig::new();
        rig.scene_toolbar = true;
        rig.size.x = width;
        let player = rig._project.path().join("missing-preview-player");
        rig.editor = Editor::new(rig._project.path(), player).unwrap();
        rig.editor.browser.visible = false;
        rig.editor.create();
        let bar = rig.settle();
        if shortcut {
            rig.key(Pos2::ZERO, Key::F6, Modifiers::NONE);
        } else {
            let game = label(&bar, "Запустить игру").unwrap();
            let scene = label(&bar, "Запустить сцену").unwrap();
            assert!(scene.x > game.x && scene.y == game.y);
            rig.click(scene, egui::PointerButton::Primary);
        }
        assert!(
            rig.editor.status.contains("missing-preview-player"),
            "{}",
            rig.editor.status
        );
        assert!(!rig.editor.playing());
        assert!(!rig.editor.building_game());
    }
}

#[test]
fn browser_menu_omits_missing_files_and_manual_relink() {
    let mut rig = Rig::new();
    let lost = rig.editor.root.join("lost.glb");
    fs::copy(rig.editor.root.join("models/crate.glb"), &lost).unwrap();
    rig.editor.refresh().unwrap();
    fs::remove_file(lost).unwrap();
    rig.editor.refresh().unwrap();
    let drawer = rig.settle();
    assert!(label(&drawer, "Не найдено · 1").is_none());
    assert!(label(&drawer, "lost.glb").is_none());
    let row = label(&drawer, "заметки.txt").unwrap();
    let background = pos2(rig.size.x - 64., row.y);
    rig.click(background, egui::PointerButton::Secondary);
    let menu = rig.settle();
    assert!(label(&menu, "lost.glb").is_none());
    assert!(label(&menu, "Создать изображение…").is_some());
    assert!(label(&menu, "Создать документ Pastrae…").is_none());
    assert!(label(&menu, "Собрать ресурсы").is_none());
    assert!(label(&menu, "Восстановить связь").is_none());
}

#[test]
fn browser_delete_and_f2_over_tree_never_target_the_old_card_or_scene() {
    let mut rig = Rig::new();
    rig.editor
        .add_model("models/crate.glb".into(), glam::Vec3::ZERO)
        .unwrap();
    let doc = rig.editor.tab().document.clone();
    let output = rig.settle();
    let tree = label(&output, "models").unwrap();
    let file = label(&output, "заметки.txt").unwrap();
    rig.click(file, egui::PointerButton::Primary);
    assert_eq!(
        rig.editor.browser.selected.as_deref(),
        Some(Path::new("заметки.txt"))
    );
    rig.key(tree, Key::Delete, Modifiers::NONE);
    assert!(rig.editor.deletion.pending.is_none());
    assert!(rig.editor.tab().document == doc);
    rig.key(tree, Key::F2, Modifiers::NONE);
    assert!(matches!(
        &rig.editor.dialog, Some(Dialog::Move { old, .. }) if old == Path::new("models")
    ));
    rig.editor.dialog = None;
    rig.settle();
    rig.key(file, Key::F2, Modifiers::NONE);
    assert!(
        matches!(&rig.editor.dialog, Some(Dialog::Move { old, .. }) if old == Path::new("заметки.txt"))
    );
}

#[test]
fn browser_delete_by_key_and_menu_share_one_prompt_with_cancel_selected() {
    let mut rig = Rig::new();
    let path = Path::new("models/crate.glb");
    rig.editor.browser.enter("models".into());
    rig.editor.add_model(path.into(), glam::Vec3::ZERO).unwrap();
    rig.editor.save(0, "models/Level.scene".into()).unwrap();
    for use_menu in [false, true] {
        let position = label(&rig.settle(), "crate.glb").unwrap();
        if use_menu {
            rig.click(position, egui::PointerButton::Secondary);
            let item = label(&rig.settle(), "Удалить…").unwrap();
            rig.click(item, egui::PointerButton::Primary);
        } else {
            rig.key(position, Key::Delete, Modifiers::NONE);
        }
        let out = rig.settle();
        let Some(Dialog::DeleteFile(check, false)) = rig.editor.dialog.as_ref() else {
            panic!("missing confirmation for menu={use_menu}");
        };
        assert_eq!(check.references.len(), 1);
        assert!(check.references["models/Level.scene"]);
        assert!(label(&out, "Всё равно удалить").is_some());
        rig.key(position, Key::Enter, Modifiers::NONE);
        assert!(rig.editor.dialog.is_none());
        assert!(rig.editor.deletion.pending.is_none());
        assert!(rig.editor.root.join(path).is_file());
    }
}

#[test]
fn browser_drop_targets_the_actual_breadcrumb_and_keeps_the_search() {
    let mut rig = Rig::new();
    rig.editor.browser.enter("models/Декор".into());
    rig.editor.browser.query = "фильтр".into();
    let out = rig.settle();
    let crumb = label(&out, "models").unwrap();
    assert!(crumb.y < 60.);
    let source = rig._project.path().join("новый.txt");
    fs::write(&source, b"external").unwrap();
    let hint = rig.frame(RawInput {
        events: vec![Event::PointerMoved(crumb)],
        hovered_files: vec![egui::HoveredFile {
            path: Some(source.clone()),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(label(&hint, "Копировать в «Ассеты / models»").is_some());
    rig.frame(RawInput {
        events: vec![Event::PointerMoved(crumb)],
        dropped_files: vec![std::sync::Arc::new(TestDrop(source.clone()))],
        ..Default::default()
    });
    rig.editor.wait_for_imports();
    assert_eq!(rig.editor.browser.folder, Path::new("models/Декор"));
    assert_eq!(rig.editor.browser.query, "фильтр");
    assert_eq!(
        fs::read(rig.editor.root.join("models/новый.txt")).unwrap(),
        b"external"
    );
    assert!(!rig.editor.root.join("models/Декор/новый.txt").exists());
    assert!(source.exists());
}

#[test]
fn browser_double_click_previews_models_and_folder_menu_targets_its_folder() {
    let mut rig = Rig::new();
    let before = rig.editor.tab().document.clone();
    rig.editor.browser.enter("models".into());
    let out = rig.settle();
    let model = label(&out, "crate.glb").unwrap();
    for _ in 0..2 {
        rig.click(model, egui::PointerButton::Primary);
    }
    assert!(rig.editor.active_tab().unwrap().is_model);
    assert!(rig.editor.tabs[0].document == before && rig.editor.tabs.len() == 2);
    rig.editor.close(1);
    rig.editor.browser.visible = true;
    let out = rig.settle();
    let folder = label(&out, "Декор").unwrap();
    rig.click(folder, egui::PointerButton::Secondary);
    let menu = rig.settle();
    let scene = label(&menu, "Создать сцену").unwrap();
    rig.click(scene, egui::PointerButton::Primary);
    assert!(matches!(rig.editor.dialog.as_ref(),Some(Dialog::Create(f))
        if f.folder==Path::new("models/Декор") && f.kind==Kind::Scene));
}

#[test]
fn browser_creates_a_dataset_in_the_clicked_folder_and_reopens_its_tab() {
    use crate::editor::narrative::dataset::Edit;
    let mut rig = Rig::new();
    rig.editor.browser.enter("models".into());
    let folder = label(&rig.settle(), "Декор").unwrap();
    rig.click(folder, egui::PointerButton::Secondary);
    let item = label(&rig.settle(), "Создать набор данных").unwrap();
    rig.click(item, egui::PointerButton::Primary);
    let tab = rig.editor.stories.current_mut().unwrap();
    let path = tab.path.clone();
    assert_eq!(path.parent(), Some(Path::new("models/Декор")));
    assert_eq!(path.extension().unwrap(), "dataset");
    tab.data_edit(Edit::Abilities);
    rig.key(folder, Key::S, Modifiers::MAC_CMD | Modifiers::COMMAND);
    assert!(!rig.editor.stories.current().unwrap().dirty());
    rig.key(folder, Key::W, Modifiers::MAC_CMD | Modifiers::COMMAND);
    assert!(rig.editor.stories.current().is_none());
    rig.editor.browser.visible = true;
    rig.editor.browser.enter(path.parent().unwrap().into());
    rig.time += 1.;
    rig.frame(RawInput {
        events: vec![Event::ModifiersChanged(Modifiers::NONE)],
        ..Default::default()
    });
    let file = label(&rig.settle(), path.file_name().unwrap().to_str().unwrap()).unwrap();
    rig.click(file, egui::PointerButton::Primary);
    assert_eq!(
        rig.editor.browser.selected.as_ref(),
        Some(&path),
        "click at {file:?}"
    );
    rig.click(file, egui::PointerButton::Primary);
    let tab = rig
        .editor
        .stories
        .current()
        .unwrap_or_else(|| panic!("{:?}", rig.editor.status));
    assert_eq!(tab.path, path);
    let crate::documents::Content::Dataset(doc) = &tab.content else {
        panic!()
    };
    assert_eq!(doc.records.len(), 1);
    assert_eq!(doc.fields[3].key, "damage");
}

#[test]
fn browser_dialogue_submenu_creates_both_document_types_in_the_clicked_folder() {
    for (choice, ext) in [
        ("Диалог · .dialog", "dialog"),
        ("Персонаж · .dcharacter", "dcharacter"),
    ] {
        let mut rig = Rig::new();
        rig.editor.browser.enter("models".into());
        let folder = label(&rig.settle(), "Декор").unwrap();
        rig.click(folder, egui::PointerButton::Secondary);
        let menu = rig.settle();
        assert!(label(&menu, choice).is_none());
        let trigger = label(&menu, "Диалоги").unwrap();
        rig.frame(RawInput {
            events: vec![Event::PointerMoved(trigger)],
            ..Default::default()
        });
        let item = label(&rig.settle(), choice).unwrap();
        rig.click(item, egui::PointerButton::Primary);
        let path = &rig.editor.stories.current().unwrap().path;
        assert_eq!(path.parent(), Some(Path::new("models/Декор")));
        assert_eq!(path.extension().unwrap(), ext);
        assert!(rig.editor.root.join(path).is_file());
        assert!(!egui::Popup::is_any_open(&rig.ctx));
    }
}

#[test]
fn browser_primitive_submenu_opens_the_selected_shapes_parameters() {
    let mut rig = Rig::new();
    rig.size = vec2(740., 510.);
    rig.dpi = 1.5;
    rig.editor.browser.enter("models".into());
    let folder = label(&rig.settle(), "Декор").unwrap();
    for (shape, parameters) in [
        (Shape::Plane, &["X", "Z"][..]),
        (Shape::Cube, &["X", "Y", "Z"]),
        (Shape::Circle, &["Радиус", "Сегменты"]),
        (Shape::Sphere, &["Радиус", "Меридианы", "Кольца"]),
        (Shape::Ico, &["Радиус", "Подразделения"]),
        (
            Shape::Cylinder,
            &["Радиус", "Высота", "Сегменты", "Без крышек"],
        ),
        (
            Shape::Cone,
            &[
                "Радиус",
                "Верхний радиус",
                "Высота",
                "Сегменты",
                "Без крышек",
            ],
        ),
        (
            Shape::Torus,
            &["Большой радиус", "Малый радиус", "Сегменты", "Кольца"],
        ),
    ] {
        rig.click(folder, egui::PointerButton::Secondary);
        let menu = rig.settle();
        assert!(label(&menu, shape.label()).is_none());
        let trigger = label(&menu, "Создать примитив").unwrap();
        rig.frame(RawInput {
            events: vec![Event::PointerMoved(trigger)],
            ..Default::default()
        });
        let menu = rig.settle();
        for choice in Shape::ALL {
            let name = choice.label();
            let item = label(&menu, name).expect(name);
            assert!(Rect::from_min_size(Pos2::ZERO, rig.size).contains(item));
        }
        rig.click(
            label(&menu, shape.label()).unwrap(),
            egui::PointerButton::Primary,
        );
        let modal = rig.settle();
        let Some(Dialog::Create(form)) = &rig.editor.dialog else {
            panic!("missing creation dialog for {shape:?}");
        };
        assert_eq!(form.kind, Kind::Primitive(shape));
        assert_eq!(form.mesh.shape, shape);
        assert_eq!(form.name, shape.label());
        assert_eq!(form.folder, Path::new("models/Декор"));
        assert!(!egui::Popup::is_any_open(&rig.ctx));
        for parameter in parameters {
            assert!(label(&modal, parameter).is_some(), "{shape:?}: {parameter}");
        }
        assert_eq!(label(&modal, "Y").is_some(), shape == Shape::Cube);
        for choice in Shape::ALL {
            assert_eq!(label(&modal, choice.label()).is_some(), choice == shape);
        }
        rig.click(
            label(&modal, "Отмена").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(rig.editor.dialog.is_none());
        rig.settle();
    }
}

#[test]
fn browser_model_placement_uses_the_originating_scene_and_one_undo() {
    let mut rig = Rig::new();
    rig.editor.create();
    rig.editor.activate(0);
    let first = rig.editor.tabs[0].document.clone();
    let second = rig.editor.tabs[1].document.clone();
    let mut camera = rig.view.camera();
    camera.pivot = glam::vec3(7., 2., -4.);
    rig.editor.tabs[0].free_view = Some(camera);
    rig.editor.open("models/crate.glb".into()).unwrap();
    rig.editor.browser.visible = false;
    let preview = rig.editor.active;
    assert!(
        rig.editor
            .place_asset("missing.glb".into(), glam::Vec3::ZERO)
            .is_err()
    );
    assert_eq!(rig.editor.active, preview);
    let out = rig.settle();
    assert!(label(&out, "Откройте сцену в файловом менеджере").is_none());
    assert!(rig.editor.tabs[0].document == first);
    let place = label(&out, "Добавить в сцену").unwrap();
    rig.click(place, egui::PointerButton::Primary);
    assert_eq!(rig.editor.active, 0);
    let node = rig.editor.tab().document.nodes.last().unwrap();
    assert_eq!(node.mesh.as_deref(), Some(Path::new("models/crate.glb")));
    assert_eq!(node.transform.translation, camera.pivot.to_array());
    assert!(rig.editor.tabs[1].document == second);
    assert!(rig.editor.tabs[preview].is_model);
    rig.editor.tab().undo();
    assert!(rig.editor.tabs[0].document == first);
}

#[test]
fn browser_reveal_opens_parent_and_scrolls_to_a_virtual_row() {
    let mut rig = Rig::new();
    for i in 0..80 {
        fs::write(rig.editor.root.join(format!("models/a{i:02}.txt")), b"note").unwrap();
    }
    rig.editor.refresh().unwrap();
    rig.editor.browser.query = "old search".into();
    rig.editor.open("models/crate.glb".into()).unwrap();
    rig.editor.browser.visible = false;
    let reveal = label(&rig.settle(), "К файлу").unwrap();
    rig.click(reveal, egui::PointerButton::Primary);
    let out = rig.settle();
    assert_eq!(rig.editor.browser.folder, Path::new("models"));
    assert!(rig.editor.browser.query.is_empty());
    assert_eq!(
        rig.editor.browser.selected.as_deref(),
        Some(Path::new("models/crate.glb"))
    );
    let card = label(&out, "crate.glb").expect("the selected card must be visible");
    assert!(card.y > 75. && card.y < rig.size.y - 24.);
    assert!(label(&out, "a00.txt").is_none());
}

#[test]
fn browser_asset_menu_exposes_the_last_action_at_both_window_sizes() {
    for size in [vec2(1240., 760.), vec2(740., 510.)] {
        let mut rig = Rig::new();
        rig.dpi = 1.5;
        rig.size = size;
        rig.editor.browser.enter("models".into());
        let card = label(&rig.settle(), "crate.glb").unwrap();
        rig.click(card, egui::PointerButton::Secondary);
        let popup = rig.settle();
        let fog = label(&popup, "Создать туман…").expect("last item of the file menu");
        assert!(fog.y < size.y);
        rig.click(fog, egui::PointerButton::Primary);
        assert!(
            matches!(&rig.editor.dialog,Some(Dialog::Create(form))
            if form.kind==Kind::Fog && form.folder==Path::new("models")),
            "{size:?}"
        );
    }
}

#[test]
fn browser_short_drawer_keeps_the_first_filename_and_format_above_the_footer() {
    let mut rig = Rig::new();
    rig.size = vec2(740., crate::theme::DRAWER_MIN);
    rig.dpi = 1.5;
    rig.editor.browser.enter("models".into());
    rig.editor.browser.query = "crate".into();
    let output = rig.settle();
    let name = label(&output, "crate.glb").expect("first row must include its name");
    let format = output
        .shapes
        .iter()
        .find_map(|shape| {
            if let egui::Shape::Text(t) = &shape.shape
                && t.galley.text().starts_with("GLB · ")
            {
                return Some(t.pos.y + t.galley.size().y);
            }
            None
        })
        .expect("first row must include its format");
    assert!(name.y < format && format <= rig.size.y - crate::theme::BROWSER_STATUS);
}

#[test]
fn browser_image_keyboard_reuses_tab_and_cycles_in_current_folder() {
    let mut rig = Rig::new();
    for name in ["a.png", "b.png", "models/c.png"] {
        image::RgbaImage::new(4, 4)
            .save(rig.editor.root.join(name))
            .unwrap();
    }
    rig.editor.refresh().unwrap();
    rig.editor.open("a.png".into()).unwrap();
    rig.editor.browser.visible = false;
    let id = rig.editor.tab().id;
    rig.settle();
    for (key, name) in [(Key::ArrowLeft, "b.png"), (Key::ArrowRight, "a.png")] {
        rig.key(pos2(460., 140.), key, Modifiers::NONE);
        assert_eq!(rig.editor.tab().id, id);
        assert_eq!(rig.editor.tab().path.as_deref(), Some(Path::new(name)));
        assert_eq!(rig.editor.tabs.len(), 2);
    }
}

#[test]
fn scene_card_shows_one_title_but_keeps_the_full_name_searchable() {
    let mut rig = Rig::new();
    let title = "Глава · 04 · Рассвет";
    rig.editor.tab().document.name = title.into();
    rig.editor
        .save(0, "models/04_morning.scene".into())
        .unwrap();
    // Restrict the search to this folder. Saving also creates a separate
    // environment preset with the full scene name under environments/.
    rig.editor.browser.enter("models".into());
    for query in ["Глава", "04_morning.scene", "Рассв"] {
        rig.editor.browser.query = query.into();
        let output = rig.settle();
        assert!(label(&output, "Рассвет").is_some(), "{query}");
        assert!(label(&output, title).is_none(), "{query}");
        assert!(label(&output, "Сцена · 04_morning.scene").is_none());
    }
}

#[test]
#[ignore = "requires a graphics device"]
fn browser_gpu_snapshots_at_native_and_high_dpi() {
    use astrae_render::{Capture, Gpu, platform_instance};
    let mut rig = Rig::new();
    let root = rig.editor.root.clone();
    let src = root.join("models/Знак.png");
    let sprite = image::RgbaImage::from_fn(240, 150, |x, y| {
        let d = (x as f32 - 120.).hypot(y as f32 - 75.);
        if (38.0..54.0).contains(&d) {
            image::Rgba([234, 183, 98, 255])
        } else if d < 22. {
            image::Rgba([75, 164, 239, 255])
        } else {
            image::Rgba([0; 4])
        }
    });
    sprite.save(&src).unwrap();
    fs::write(root.join("models/Ошибка.png"), b"invalid").unwrap();
    rig.editor.browser.enter("models".into());
    rig.editor
        .add_model("models/crate.glb".into(), glam::Vec3::ZERO)
        .unwrap();
    rig.editor.tab().document.name = "Главная сцена".into();
    rig.editor.save(0, "models/Level.scene".into()).unwrap();
    rig.editor.browser.selected = Some("models/Знак.png".into());
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
    crate::effects::install_buttons(&mut renderer, &gpu.device, format, false);
    crate::effects::install_stars(&mut renderer, &gpu.device, format);
    let mut snapshot = |rig: &mut Rig, title: &str| {
        let mut jobs = Vec::new();
        let mut free = Vec::new();
        let mut settled = false;
        for step in 0..150 {
            for id in free.drain(..) {
                renderer.free_texture(&id);
            }
            let mut out = rig.render_frame(Default::default());
            for (id, delta) in &out.textures_delta.set {
                for update in delta {
                    renderer.update_texture(&gpu.device, &gpu.queue, *id, update);
                }
            }
            let ready = match title {
                "environment-scene" => label(&out,"Сохранить окружение").is_some(),
                "environment-model" => label(&out,"Настройки просмотра").is_some(),
                "image" => out.shapes.iter().any(|s| {
                    matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("240 × 150"))
                }),
                "delete" => label(&out, "Всё равно удалить").is_some(),
                "primitive" => label(&out, "Тор").is_some(),
                _ => label(&out, "PNG · 240 × 150").is_some()
                    && label(&out, "Нет превью").is_some()
                    && label(&out, "Главная сцена").is_some()
                    && label(&out, "Загрузка…").is_none(),
            };
            free = out.textures_delta.free.iter().copied().collect();
            out.textures_delta.clear();
            jobs = rig.ctx.tessellate(out.shapes, out.pixels_per_point);
            if step >= 5 && ready {
                settled = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let size = [(rig.size.x * rig.dpi) as u32, (rig.size.y * rig.dpi) as u32];
        let scale = rig.dpi;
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
                > 200
        );
        if let Some(out) = std::env::var_os("ASTRAE_BROWSER_PREVIEW_DIR") {
            let path = std::path::PathBuf::from(out);
            fs::create_dir_all(&path).unwrap();
            image::save_buffer(
                path.join(format!("{title}.png")),
                &pixels,
                size[0],
                size[1],
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
        assert!(settled, "{title} did not finish rendering");
    };
    rig.size = vec2(1260., 580.);
    snapshot(&mut rig, "drawer");
    rig.dpi = 1.5;
    snapshot(&mut rig, "drawer-150");
    rig.size = vec2(910., 560.);
    rig.editor
        .request_delete_file(Path::new("models/crate.glb"))
        .unwrap();
    snapshot(&mut rig, "delete");
    rig.editor.dialog = None;
    rig.editor
        .request_creation("models".into(), Kind::Primitive(Shape::Torus));
    snapshot(&mut rig, "primitive");
    rig.editor.dialog = None;
    rig.editor.open("models/Знак.png".into()).unwrap();
    rig.editor.browser.visible = false;
    snapshot(&mut rig, "image");
    rig.editor.activate(0);
    rig.editor
        .tab()
        .selection
        .replace(Some(crate::selection::Target::Environment));
    rig.editor.save(0, "room.scene".into()).unwrap();
    rig.size = vec2(740., 510.);
    snapshot(&mut rig, "environment-scene");
    rig.editor.open_model("models/crate.glb".into()).unwrap();
    snapshot(&mut rig, "environment-model");
}

#[derive(Debug)]
struct TestDrop(std::path::PathBuf);
impl egui::DroppedFile for TestDrop {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn browser_search_centers_hint_and_query_at_each_scale() {
    use crate::components::input::{SearchStyle, search};
    for dpi in [1., 1.5, 2.] {
        let ctx = Context::default();
        crate::theme::style(&ctx);
        ctx.set_pixels_per_point(dpi);
        let rect = Rect::from_min_size(pos2(20., 20.), vec2(480., 29.));
        for value in ["", "Модель"] {
            let mut query = value.to_owned();
            let hint = "Поиск файлов и папок…";
            let output = crate::checks::ui_frame(&ctx, Default::default(), |ui| {
                search(
                    ui,
                    rect,
                    &mut query,
                    hint,
                    egui::Id::unique("compact_search_test"),
                    SearchStyle::Compact,
                );
            });
            let center = label(&output, if value.is_empty() { hint } else { value }).unwrap();
            assert!(
                (center.y - rect.center().y).abs() <= 1.,
                "{dpi} {value:?}: {center:?}"
            );
        }
    }
}

#[test]
fn environment_picker_operates_in_the_inspector_and_model_toolbar() {
    use crate::selection::Target;
    for size in [vec2(740., 510.), vec2(1280., 740.)] {
        let mut rig = Rig::new();
        rig.size = size;
        rig.editor.browser.visible = false;
        rig.editor.tab().document.name = "Рассвет".into();
        rig.editor.save(0, "morning.scene".into()).unwrap();
        rig.editor
            .tab()
            .selection
            .replace(Some(Target::Environment));
        rig.editor.tab().document.environment.ambient = 1.73;
        let save = label(&rig.settle(), "Сохранить окружение").unwrap();
        rig.click(save, egui::PointerButton::Primary);
        rig.editor.create();
        rig.editor
            .tab()
            .selection
            .replace(Some(Target::Environment));
        for trigger in ["Своё окружение", "Настройки просмотра"] {
            let button = label(&rig.settle(), trigger).expect(trigger);
            rig.click(button, egui::PointerButton::Primary);
            let preset = label(&rig.settle(), "Рассвет").expect("preset visible");
            rig.click(preset, egui::PointerButton::Primary);
            assert_eq!(
                rig.editor.tab().document.environment.ambient,
                1.73,
                "{trigger} {size:?}"
            );
            if !rig.editor.tab().is_model {
                rig.editor.tab().undo();
                rig.editor.open_model("models/crate.glb".into()).unwrap();
            }
        }
    }
}
