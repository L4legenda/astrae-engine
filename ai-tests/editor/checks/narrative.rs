#[path = "narrative_ui.rs"]
mod interaction;

use super::project;
use crate::documents::Content;
use crate::editor::{CloseRequest, Dialog, Editor};
use astrae_dialogue::NodeKind;
use std::{fs, path::Path};

#[test]
fn story_tabs_are_independent_and_project_moves_update_links_and_undo() {
    let (temp, root) = project();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    editor.create_story(true).unwrap();
    let person = editor.stories.current().unwrap().path.clone();
    editor.create_story(false).unwrap();
    let doc = editor.stories.current_mut().unwrap();
    let id = doc.id;
    let path = doc.path.clone();
    doc.add(NodeKind::Line, None);
    let Content::Dialogue(d) = &mut doc.content else {
        panic!()
    };
    d.nodes[1].speaker = Some(person.to_string_lossy().into_owned());
    editor.save_story(id).unwrap();
    editor
        .stories
        .current_mut()
        .unwrap()
        .add(NodeKind::End, None);
    editor.open(person.clone()).unwrap();
    editor.open(path.clone()).unwrap();
    assert_eq!(editor.stories.tabs.len(), 2);
    assert!(editor.active_tab().is_none());
    assert!(editor.is_file_open(&path));
    let renamed = Path::new("pilot.dcharacter");
    editor.move_file(&person, renamed).unwrap();
    let doc = editor.stories.current_mut().unwrap();
    doc.history(false);
    assert!(!doc.dirty());
    assert_eq!(doc.content, Content::read(&root, &path).unwrap());
    let Content::Dialogue(d) = &doc.content else {
        panic!()
    };
    assert_eq!(d.nodes[1].speaker.as_deref(), Some("pilot.dcharacter"));
    doc.history(true);
    editor.close_story(id);
    assert!(
        matches!(editor.dialog.take(),Some(Dialog::ConfirmClose{request:CloseRequest::Tab(t),..}) if t==id)
    );
    editor.save_before_close(CloseRequest::Tab(id)).unwrap();
    assert!(!editor.is_file_open(&path));
    let Content::Dialogue(d) = Content::read(&root, &path).unwrap() else {
        panic!()
    };
    assert_eq!(d.nodes.len(), 3);
    editor.activate(0);
    assert!(editor.active_scene().is_some());
}

#[test]
fn unsaved_character_and_linked_dialogue_are_visible_in_preview_and_protected_on_exit() {
    let (temp, root) = project();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    editor.create_story(true).unwrap();
    let person = editor.stories.current_mut().unwrap();
    let person_path = person.path.clone();
    let Content::Character(c) = &mut person.content else {
        panic!()
    };
    c.name = "Лея".into();
    editor.create_story(false).unwrap();
    let linked = editor.stories.current_mut().unwrap();
    linked.add(NodeKind::Line, None);
    let linked_path = linked.path.clone();
    let Content::Dialogue(d) = &mut linked.content else {
        panic!()
    };
    d.nodes[1].speaker = Some(person_path.to_string_lossy().into_owned());
    d.nodes[1].text = "Курс задан.".into();
    editor.create_story(false).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    let id = tab.id;
    let path = tab.path.clone();
    tab.graph.link = Some((0, 0));
    tab.add(NodeKind::Jump, None);
    let Content::Dialogue(d) = &mut tab.content else {
        panic!()
    };
    d.nodes[1].dialogue = Some(linked_path.to_string_lossy().into_owned());
    editor.preview_story().unwrap();
    let session = editor
        .stories
        .current()
        .unwrap()
        .graph
        .preview
        .as_ref()
        .unwrap();
    assert_eq!(session.player.plain_text(), "Курс задан.");
    assert_eq!(
        session.current_source(),
        Some((editor.stories.tabs[1].content.title(), false))
    );
    assert_eq!(session.player.current_line().unwrap().speaker, "Лея");
    editor.request_exit();
    assert!(!editor.exit);
    assert!(
        matches!(editor.dialog.take(),Some(Dialog::ConfirmClose{request:CloseRequest::Exit(t),..}) if t==id)
    );
    editor.cancel_close();
    fs::write(root.join(&path), b"external change").unwrap();
    assert!(editor.save_story(id).is_err());
    assert_eq!(fs::read(root.join(path)).unwrap(), b"external change");
    assert!(editor.stories.current().unwrap().dirty());
}

#[test]
fn character_title_changes_rename_without_overwriting_or_losing_history() {
    let (temp, root) = project();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    editor.create_story(true).unwrap();
    let id = editor.stories.active.unwrap();
    let old = editor.stories.current().unwrap().path.clone();
    let existing = root.join("Капитан.dcharacter");
    fs::copy(root.join(&old), &existing).unwrap();
    let before = fs::read(&existing).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    tab.checkpoint();
    let Content::Character(c) = &mut tab.content else {
        panic!()
    };
    c.name = "Капитан".into();
    editor.save_story(id).unwrap();
    assert!(!root.join(&old).exists());
    assert_eq!(fs::read(existing).unwrap(), before);
    let tab = editor.stories.current_mut().unwrap();
    assert_eq!(tab.path, Path::new("Капитан (2).dcharacter"));
    tab.history(false);
    assert!(tab.dirty());
    tab.history(true);
    assert!(!tab.dirty());
}

#[test]
fn graph_opens_fitted_and_wires_are_editable_with_the_pointer() {
    use egui::{Context, Event, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
    let (temp, _) = project();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    editor.create_story(false).unwrap();
    let id = editor.stories.active.unwrap();
    editor
        .stories
        .current_mut()
        .unwrap()
        .add(NodeKind::Line, None);
    editor.save_story(id).unwrap();
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let frame = |editor: &mut Editor, width: f32, events: Vec<Event>| {
        crate::checks::ui_frame(
            &ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 800.))),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| crate::ui::story_canvas(ui, editor));
            },
        )
    };
    // Measure actual socket centers. Curves are painted by wgpu callbacks and
    // no longer appear as epaint cubic shapes.
    let endpoints = |out: &egui::FullOutput| {
        let mut sockets: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r)
                    if r.stroke.color == crate::theme::FOCUS
                        && r.rect.width() < 20.
                        && (r.rect.width() - r.rect.height()).abs() < 0.1 =>
                {
                    Some(r.rect.center())
                }
                _ => None,
            })
            .collect();
        sockets.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert!(
            sockets.len() >= 2,
            "expected both ends of the connected wire: {sockets:?}"
        );
        (sockets[0], sockets[1])
    };
    frame(&mut editor, 1450., vec![]);
    let out = frame(&mut editor, 1450., vec![]);
    let (a, b) = endpoints(&out);
    assert!(a.x < b.x && b.x < 1150.);
    assert!(
        out.shapes.iter().any(
            |s| matches!(&s.shape,Shape::Text(t) if t.galley.text().contains("Новая реплика"))
        )
    );
    let (a, b) = endpoints(&frame(&mut editor, 980., vec![]));
    assert!(a.x < b.x && b.x < 620.);
    assert!(!editor.stories.current().unwrap().dirty());
    let click = |editor: &mut Editor, pos, button| {
        frame(editor, 980., vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                editor,
                980.,
                vec![Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Default::default(),
                }],
            );
        }
    };
    let target = |editor: &Editor| {
        let Content::Dialogue(d) = &editor.stories.current().unwrap().content else {
            panic!()
        };
        d.nodes[0].output_target(0)
    };
    let highlighted = frame(&mut editor, 980., vec![Event::PointerMoved(a)]);
    assert!(highlighted.shapes.iter().any(|s| matches!(&s.shape,Shape::Rect(r) if r.stroke.color==crate::theme::OK && r.rect.contains(b))));
    assert!(!editor.stories.current().unwrap().dirty());
    // Dropping a dragged wire in empty space must preserve the old edge.
    let empty = egui::pos2(32., 32.);
    frame(
        &mut editor,
        980.,
        vec![Event::PointerButton {
            pos: a,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }],
    );
    frame(&mut editor, 980., vec![Event::PointerMoved(empty)]);
    let actions_visible = |out: &egui::FullOutput| {
        out.shapes.iter().any(|s| {
        matches!(&s.shape, Shape::Text(t) if t.galley.text().contains("выберите вход ноды"))
    })
    };
    assert!(editor.stories.current().unwrap().graph.link.is_some());
    assert!(!actions_visible(&frame(&mut editor, 980., vec![])));
    frame(
        &mut editor,
        980.,
        vec![Event::PointerButton {
            pos: empty,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }],
    );
    assert!(editor.stories.current().unwrap().graph.link.is_none());
    assert_eq!(target(&editor), Some(1));
    click(&mut editor, a, PointerButton::Secondary);
    assert_eq!(target(&editor), None);
    click(&mut editor, a, PointerButton::Primary);
    assert_eq!(editor.stories.current().unwrap().graph.link, Some((0, 0)));
    assert!(actions_visible(&frame(&mut editor, 980., vec![])));
    click(&mut editor, b, PointerButton::Primary);
    assert_eq!(target(&editor), Some(1));
    assert!(!editor.stories.current().unwrap().dirty());
    editor.stories.current_mut().unwrap().history(false);
    assert_eq!(target(&editor), None);
    editor.stories.current_mut().unwrap().history(true);
    // At a distant zoom the same ports still accept the same pointer actions.
    editor
        .stories
        .current_mut()
        .unwrap()
        .zoom_at(vec2(490., 400.), 0.25);
    let (a, b) = endpoints(&frame(&mut editor, 980., vec![Event::PointerMoved(empty)]));
    click(&mut editor, a, PointerButton::Secondary);
    assert_eq!(target(&editor), None);
    click(&mut editor, a, PointerButton::Primary);
    click(&mut editor, b, PointerButton::Primary);
    assert_eq!(target(&editor), Some(1));
    assert_eq!(editor.stories.current().unwrap().graph.zoom, 0.25);
    assert!(!editor.stories.current().unwrap().dirty());
    editor.preview_story().unwrap();
    // Egui sizes a centered modal on the first frame.
    frame(&mut editor, 980., vec![]);
    let out = frame(&mut editor, 980., vec![]);
    let preview = editor
        .stories
        .current()
        .unwrap()
        .graph
        .preview
        .as_ref()
        .unwrap();
    assert!(preview.issue.is_none(), "{:?}", preview.issue);
    let (title, _) = preview.current_source().unwrap();
    for expected in [title, "Начать заново"] {
        assert!(
            out.shapes.iter().any(|s| matches!(&s.shape,
            Shape::Text(t) if t.galley.text()==expected)),
            "preview missing {expected}"
        );
    }
}

#[test]
fn selecting_a_start_without_outputs_does_not_change_the_file() {
    let (temp, root) = project();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    let mut d = astrae_dialogue::Dialogue::new("Проверка".into());
    d.nodes[0].choices.clear();
    let path = Path::new("empty.dialog");
    Content::Dialogue(d).save(&root, path).unwrap();
    editor.open(path.into()).unwrap();
    let ctx = egui::Context::default();
    crate::theme::style(&ctx);
    crate::checks::ui_frame(&ctx, Default::default(), |ui| {
        crate::ui::story_canvas(ui, &mut editor)
    });
    let tab = editor.stories.current_mut().unwrap();
    assert!(!tab.dirty());
    tab.add(NodeKind::Line, None);
    let Content::Dialogue(d) = &tab.content else {
        panic!()
    };
    assert_eq!(d.nodes[0].output_target(0), Some(1));
}

#[test]
fn large_text_editor_protects_a_draft_on_exit_and_applies_one_undo_step() {
    use crate::editor::narrative::text::Session;
    let (temp, _) = project();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    editor.create_story(false).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    tab.add(NodeKind::Line, None);
    let before = tab.content.clone();
    let Content::Dialogue(d) = &tab.content else {
        panic!()
    };
    let mut session = Session::new(d.node(tab.selected).unwrap());
    session.draft.text = "Другая реплика".into();
    session.draft.selection = 0..session.draft.text.len();
    session.draft.paint(|f| f.bold = true);
    tab.graph.text_edit = Some(session);
    editor.request_exit();
    assert!(!editor.exit && editor.dialog.is_none());
    let tab = editor.stories.current_mut().unwrap();
    let draft = tab.graph.text_edit.as_mut().unwrap();
    assert!(draft.confirm && draft.exiting);
    draft.exiting = false;
    draft.confirm = false;
    assert_eq!(tab.content, before);
    let ctx = egui::Context::default();
    crate::theme::style(&ctx);
    let frame = |editor: &mut Editor, events| {
        crate::checks::ui_frame(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 825.),
                )),
                events,
                ..Default::default()
            },
            |ui| crate::ui::story_canvas(ui, editor),
        )
    };
    frame(&mut editor, vec![]);
    frame(&mut editor, vec![]);
    frame(
        &mut editor,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }],
    );
    let tab = editor.stories.current_mut().unwrap();
    assert!(tab.graph.text_edit.is_none());
    let Content::Dialogue(d) = &tab.content else {
        panic!()
    };
    let n = d.node(tab.selected).unwrap();
    assert_eq!(n.text, "Другая реплика");
    assert!(n.text_spans[0].format.bold);
    tab.history(false);
    assert_eq!(tab.content, before);
}

#[test]
fn malformed_story_never_replaces_the_active_tab() {
    let (temp, root) = project();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    editor.create_story(false).unwrap();
    let id = editor.stories.active;
    fs::write(root.join("broken.dialog"), br#"{"version":1,"nodes":[]}"#).unwrap();
    assert!(editor.open("broken.dialog".into()).is_err());
    assert_eq!(editor.stories.active, id);
    assert_eq!(editor.stories.tabs.len(), 1);
}

#[test]
fn external_project_dialogues_keep_metadata_after_edit_and_preview() {
    let fixture = super::external_project::fixture();
    let source = &fixture.root;
    let extension = &fixture.extension;
    let (temp, root) = project();
    let mut docs = Vec::new();
    let mut folders = Vec::new();
    if source.join("dialogue").is_dir() {
        folders.push(std::path::PathBuf::from("dialogue"));
    }
    while let Some(folder) = folders.pop() {
        fs::create_dir_all(root.join(&folder)).unwrap();
        for entry in fs::read_dir(source.join(&folder)).unwrap() {
            let e = entry.unwrap();
            let path = folder.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                folders.push(path);
            } else if astrae_assets::files::is_narrative(&path)
                || astrae_assets::files::is_image(&path)
            {
                fs::copy(e.path(), root.join(&path)).unwrap();
                if astrae_assets::files::is_narrative(&path) {
                    docs.push(path);
                }
            }
        }
    }
    for file in [".dialogue-variables.json", ".bevy-editor-asset-moves.json"] {
        if source.join(file).exists() {
            fs::copy(source.join(file), root.join(file)).unwrap();
        }
    }
    let mut manifest = crate::project_manifest::Manifest::new("Test".into());
    manifest.game = extension.clone();
    fs::write(
        temp.path().join(crate::project_manifest::FILE_NAME),
        manifest.bytes().unwrap(),
    )
    .unwrap();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    let ctx = egui::Context::default();
    crate::theme::style(&ctx);
    let mut counts = (0, 0);
    for path in docs {
        editor.open(path.clone()).unwrap();
        crate::checks::ui_frame(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440., 850.),
                )),
                ..Default::default()
            },
            |ui| crate::ui::story_canvas(ui, &mut editor),
        );
        let tab = editor.stories.current_mut().unwrap();
        assert!(
            !tab.dirty(),
            "{} changed just by displaying it",
            path.display()
        );
        let id = tab.id;
        tab.checkpoint();
        let is_dialogue = match &mut tab.content {
            Content::Dialogue(d) => {
                counts.0 += 1;
                let node = d
                    .nodes
                    .iter_mut()
                    .find(|n| n.kind == NodeKind::Line)
                    .unwrap();
                node.text.push_str(" [i]Тест[/i]");
                true
            }
            Content::Character(c) => {
                counts.1 += 1;
                c.description.push_str("Тест");
                false
            }
            Content::Dataset(data) => {
                data.title.push_str("Тест");
                false
            }
        };
        if is_dialogue {
            editor
                .preview_story()
                .unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            let playback = editor
                .stories
                .current()
                .unwrap()
                .graph
                .preview
                .as_ref()
                .unwrap();
            assert!(playback.player.is_active(), "{:?}", playback.issue);
            crate::checks::ui_frame(&ctx, Default::default(), |ui| {
                crate::ui::story_canvas(ui, &mut editor)
            });
            editor.preview_story().unwrap();
        }
        editor.save_story(id).unwrap();
        editor.close_story(id);
        let file = Content::read(&root, &path).unwrap();
        if is_dialogue {
            let Content::Dialogue(before) = Content::read(source, &path).unwrap() else {
                panic!()
            };
            let Content::Dialogue(d) = file else { panic!() };
            assert_eq!(d.extensions, before.extensions);
            assert!(d.nodes.iter().any(|n| n.text.ends_with("[/i]")));
            let mut library = astrae_dialogue::DialogueLibrary::new(&root);
            if let Some(key) = extension {
                library = library.with_extension(key);
            }
            let data = library
                .load(&path.to_string_lossy().replace('\\', "/"))
                .unwrap();
            assert!(data.lines.iter().any(|line| line.text.ends_with("[/i]")));
        } else if let Content::Dataset(data) = file {
            assert!(data.title.ends_with("Тест"));
        } else {
            let Content::Character(c) = file else {
                panic!()
            };
            assert!(c.description.ends_with("Тест"));
        }
    }
    eprintln!(
        "Reopened {} dialogues and {} characters",
        counts.0, counts.1
    );
    assert!(counts.0 >= fixture.cases.min_dialogues && counts.1 >= fixture.cases.min_characters);
}

fn visible_picker_rows(out: &egui::FullOutput) -> Vec<egui::Rect> {
    let mut rows: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Callback(cb) = &s.shape else {
                return None;
            };
            ((cb.rect.height() - 50.).abs() < 1. && cb.rect.width() > 250.).then_some(cb.rect)
        })
        .collect();
    // A hovered entry also has a button effect at the same position.
    rows.dedup();
    rows
}

// Each portrait has a 30-point star button inside the tile's 12-point padding.
fn portrait_marks(out: &egui::FullOutput) -> Vec<egui::Pos2> {
    out.shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Rect(tile) = &s.shape else {
                return None;
            };
            if tile.corner_radius.nw != 14 || tile.stroke.width == 0. || tile.rect.height() < 200. {
                return None;
            }
            let center = tile.rect.min + egui::Vec2::splat(27.);
            s.clip_rect.contains(center).then_some(center)
        })
        .collect()
}

#[test]
#[ignore = "requires a graphics device"]
fn dialogue_canvas_renders_to_gpu_with_unicode_and_rich_text() {
    use crate::editor::narrative::text::Session;
    use astrae_render::{Capture, Gpu, platform_instance};
    let (dir, _) = project();
    let mut editor = Editor::new(dir.path(), "player".into()).unwrap();
    editor.create_story(false).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    tab.add(NodeKind::Line, None);
    let Content::Dialogue(doc) = &mut tab.content else {
        panic!()
    };
    let n = doc.node_mut(1).unwrap();
    n.text =
        "Приём, [b]Астра[/b]! Как слышно?\nНа орбите обнаружен [color=red]сигнал[/color].".into();
    n.add_answer();
    n.add_answer();
    n.choices[0].text = "Продолжить сканирование".into();
    n.choices[1].text = "Вернуться на базу".into();
    doc.add(NodeKind::End, 1);
    doc.node_mut(1).unwrap().set_output(1, Some(1));
    let ctx = egui::Context::default();
    crate::theme::style(&ctx);
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let mut renderer = egui_wgpu::Renderer::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        Default::default(),
    );
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    crate::effects::ui_material::install(&mut renderer, &gpu.device, format);
    crate::effects::install_buttons(&mut renderer, &gpu.device, format, false);
    crate::effects::install_stars(&mut renderer, &gpu.device, format);
    let run = |editor: &mut Editor,
               renderer: &mut egui_wgpu::Renderer,
               name: &str,
               size: [u32; 2]| {
        let dpi = match name {
            name if name.ends_with("-125") => 1.25,
            name if name.ends_with("-150") => 1.5,
            "speaker-hover" | "speaker-list" => 1.5,
            _ => 1.,
        };
        let mut jobs = Vec::new();
        let mut updates = egui::TexturesDelta::default();
        let mut scale = 1.;
        let mut selection = None;
        let check_picker = name.starts_with("speaker") || name.starts_with("portraits");
        let check_portraits = name.starts_with("character") && name != "character-compact";
        let mut marks = Vec::<egui::Pos2>::new();
        let removal = name
            .strip_prefix("remove-")
            .map(|s| s.parse::<usize>().unwrap());
        let addition = name
            .strip_prefix("add-")
            .map(|s| s.parse::<usize>().unwrap());
        let signal = name
            .strip_prefix("signal-")
            .map(|s| s.parse::<usize>().unwrap());
        let animated = removal.is_some() || addition.is_some() || signal.is_some();
        for step in 0..if animated { 1 } else { 5 } {
            let now = ctx.input(|i| i.time);
            let mut events = vec![];
            use egui::{Event, Modifiers, PointerButton, pos2};
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let header = pos2(168., 190.);
            let port = pos2(815., 486.);
            let grip = pos2(486., 486.);
            let trash = pos2(467., 623.);
            if matches!(addition, Some(0 | 1)) {
                events.push(Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: addition == Some(0),
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            if name == "filter-portrait" && step == 1 {
                events.push(Event::Text("Тревога".into()));
            }
            match removal {
                Some(0) => events.push(Event::PointerGone),
                Some(5) => events.push(Event::PointerMoved(trash)),
                Some(18) => events.push(button(trash, true)),
                Some(21) => events.push(button(trash, false)),
                Some(22) => events.push(Event::PointerGone),
                _ => {}
            }
            match (name, step) {
                ("character-glow", 1) => events.push(Event::PointerMoved(marks[1])),
                ("character-left", 1) => events.push(Event::PointerMoved(pos2(434., 412.))),
                ("character-right", 1) => events.push(Event::PointerMoved(pos2(467., 412.))),
                ("speaker-hover" | "speaker-list" | "character-hover", 2) => {
                    let point = if name == "speaker-list" {
                        marks.last()
                    } else {
                        marks.first()
                    };
                    let point = *point.expect("visible selection mark");
                    events.push(Event::PointerMoved(point));
                }
                ("character-narrow" | "character-hover" | "character-glow", 0) => {
                    events.push(Event::PointerGone)
                }
                (
                    "compact" | "compact-dpi-150" | "speaker-current" | "speaker-list"
                    | "speaker-hover" | "large",
                    0,
                ) => events.push(Event::PointerGone),
                ("compare", 0) => events.push(Event::PointerMoved(header)),
                ("click", 0) => events.push(button(header, true)),
                ("click", 2) => events.push(button(header, false)),
                ("trace", 0) => events.push(Event::PointerMoved(port)),
                ("wire", 0) => events.push(Event::PointerMoved(pos2(815., 541.))),
                ("wire", 1) => events.push(button(pos2(815., 541.), true)),
                ("wire", 2) => events.push(Event::PointerMoved(pos2(895., 190.))),
                ("drop", 0) => events.push(button(pos2(895., 190.), false)),
                ("lift", 0) => events.push(Event::PointerMoved(grip)),
                ("lift", 1) => events.push(button(grip, true)),
                ("lift", 2) => events.push(Event::PointerMoved(pos2(486., 540.))),
                ("cancel", 0) => events.push(button(pos2(12., 30.), false)),
                _ => {}
            }
            let dt = match name {
                _ if animated => 1.0 / 60.0,
                "speaker-hover" | "character-hover" => 0.07,
                "birth" | "click" | "wire" | "dissolve" | "restore" => 0.025,
                _ => 0.2,
            };
            let mut input = egui::RawInput {
                events,
                time: Some(now + dt),
                predicted_dt: if step == 0 { 0.016 } else { 0.1 },
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(size[0] as f32, size[1] as f32) / dpi,
                )),
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(dpi);
            let output = ctx.run_ui(input, |ui| {
                egui::Panel::top("tools")
                    .frame(egui::Frame::NONE)
                    .show_separator_line(false)
                    .exact_size(50.)
                    .show(ui, |ui| {
                        crate::ui::story_toolbar(ui, ui.max_rect().top(), editor);
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| crate::ui::story_canvas(ui, editor));
            });

            scale = output.pixels_per_point;
            if check_picker {
                marks = visible_picker_rows(&output)
                    .into_iter()
                    .map(|row| {
                        row.right_center()
                            - egui::vec2(crate::effects::narrative::PICKER_STAR_INSET, 0.)
                    })
                    .collect();
            } else if check_portraits {
                marks = portrait_marks(&output);
            }
            if name == "format" {
                // Test the selected word itself even when the toolbar or
                // workspace margins change the first line's position.
                selection = output.shapes.iter().find_map(|shape| {
                    let egui::Shape::Text(t) = &shape.shape else {
                        return None;
                    };
                    if !t.galley.text().starts_with("Привет, капитан!") {
                        return None;
                    }
                    let row = t.galley.rows.first()?;
                    let region = row.rect().translate(t.pos.to_vec2());
                    let rect = region
                        .with_min_x(region.left() + row.x_offset("Привет, ".chars().count().into()))
                        .with_max_x(
                            region.left() + row.x_offset("Привет, капитан".chars().count().into()),
                        );
                    Some(rect.intersect(shape.clip_rect))
                });
            }
            updates.append(output.textures_delta);
            jobs = ctx.tessellate(output.shapes, scale);
        }
        let retired = crate::effects::upload_textures(renderer, &gpu, updates);
        // Step the whole motion, but only read back key frames unless exporting previews.
        if animated
            && !matches!(removal, Some(17 | 25 | 36 | 68))
            && !matches!(addition, Some(3 | 15 | 31 | 60))
            && !matches!(signal, Some(9 | 23 | 45 | 72 | 89 | 103))
            && std::env::var_os("ASTRAE_DIALOGUE_PREVIEW_DIR").is_none()
        {
            for id in retired {
                renderer.free_texture(&id);
            }
            return;
        }
        assert!((scale - dpi).abs() < 0.01, "wrong display scale for {name}");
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
        let lens = crate::effects::narrative::PortraitLens::take(&ctx);
        if matches!(addition, Some(15 | 31)) {
            assert!(lens.is_some(), "missing portrait lens at {name}");
        } else if removal.is_some() || matches!(addition, Some(0 | 3 | 60)) {
            assert!(lens.is_none(), "unexpected portrait lens at {name}");
        }
        if let Some(lens) = lens {
            lens.apply(&gpu, renderer, &mut encoder, &target.view);
        }
        target.copy(&mut encoder);
        gpu.queue
            .submit(buffers.into_iter().chain([encoder.finish()]));
        for id in retired {
            renderer.free_texture(&id);
        }
        let pixels = target.rgba(&gpu).unwrap();
        assert!(
            pixels
                .chunks_exact(4)
                .filter(|p| p[0] > 170 && p[1] > 110)
                .count()
                > 400
        );
        // Distinguish a working shader from an otherwise non-empty UI.
        let count =
            |x: std::ops::Range<usize>, y: std::ops::Range<usize>, is: fn(&[u8]) -> bool| {
                y.map(|row| {
                    x.clone()
                        .filter(|col| is(&pixels[(row * size[0] as usize + col) * 4..][..4]))
                        .count()
                })
                .sum::<usize>()
            };
        if check_picker || check_portraits {
            let expected = match name {
                "speaker-list" | "character-narrow" => 2,
                _ if check_portraits => 3,
                _ => 1,
            };
            assert_eq!(marks.len(), expected, "{name}");
            for (i, center) in marks.iter().enumerate() {
                let range = |v: f32| ((v - 12.) * scale) as usize..((v + 12.) * scale) as usize;
                let gold = count(range(center.x), range(center.y), |p| {
                    p[0] > 175 && p[1] > 110 && p[0].saturating_sub(p[2]) > 38
                }) as f32
                    / scale.powi(2);
                if (i == 0 && name != "speaker") || (name == "character-glow" && i == 1) {
                    assert!(
                        (125.0..260.0).contains(&gold),
                        "{name}: expected star, got {gold} gold pixels"
                    );
                } else {
                    assert!(gold < 3., "{name}: unselected row has a mark");
                }
            }
        }
        match signal {
            Some(9) => {
                let gold = count(500..860, 272..380, |p| p[0] > 170 && p[0] > p[2]);
                let blue = count(500..860, 272..380, |p| p[2] > 135 && p[2] > p[0]);
                assert!(
                    gold > 100 && blue > 60,
                    "missing voice signal: {gold}, {blue}"
                );
                assert_eq!(count(530..665, 115..145, |p| p[0] > 155), 0);
            }
            Some(23 | 45 | 72) => {
                let letters = count(520..820, 255..295, |p| p[0] > 165 && p[1] > 165);
                assert!(letters > 140, "line text missing in {name}: {letters}");
            }
            Some(89) => {
                let coral = count(500..860, 270..380, |p| p[0] > 155 && p[1] < 150);
                assert!(coral > 80, "closing echo missing: {coral}");
            }
            Some(103) => assert_eq!(count(500..860, 110..560, |p| p[0] > 150), 0),
            _ => {}
        }
        match addition {
            Some(3) => assert!(
                count(540..700, 450..600, |p| p[0] > 160) < 350,
                "portrait flashed before the eclipse"
            ),
            Some(15) => {
                // The eclipsed center is surrounded by a warm upper limb and a blue lower arc.
                assert_eq!(count(614..630, 517..533, |p| p[0] > 125), 0);
                let gold = count(575..669, 478..525, |p| p[0] > 170 && p[0] > p[2]);
                let blue = count(575..669, 525..573, |p| p[2] > 140 && p[2] > p[0]);
                assert!(
                    gold > 35 && blue > 35,
                    "missing corona: {gold} gold, {blue} blue"
                );
            }
            Some(31) => {
                let orange = |p: &[u8]| p[0] > 175 && p[1] < 150 && p[2] < 85;
                assert!(
                    count(600..644, 500..554, orange) > 2100,
                    "portrait must open from the center"
                );
                assert_eq!(
                    count(565..585, 441..452, orange),
                    0,
                    "corner revealed too early"
                );
                // Opposite arms of the twisted image extend past the circular reveal.
                let upper = count(659..682, 464..480, orange);
                let lower = count(561..585, 578..595, orange);
                assert!(upper > 80 && lower > 80, "missing spiral: {upper}, {lower}");
            }
            Some(60) => {
                let orange = count(570..674, 458..588, |p| {
                    p[0] > 175 && p[1] < 150 && p[2] < 85
                });
                assert!(
                    orange > 12000,
                    "assembled portrait did not settle: {orange}"
                );
            }
            _ => {}
        }
        match removal {
            Some(17) => {
                let red = count(459..475, 615..631, |p| {
                    p[0] > 165 && p[0].saturating_sub(p[1]) > 65
                });
                assert!(red > 15, "trash should turn red, got {red} red pixels");
                assert!(
                    count(453..457, 610..636, |p| p[0] > 40) < 4,
                    "unexpected hover plate"
                );
            }
            Some(25) => {
                let red = count(701..717, 615..631, |p| {
                    p[0] > 165 && p[0].saturating_sub(p[1]) > 65
                });
                assert_eq!(red, 0, "hover followed the slot onto a different portrait");
            }
            Some(36) => {
                let stars = count(286..474, 455..661, |p| {
                    p[0] > 200 && p[1] > 153 && p[2] > 92
                });
                assert!(stars > 60, "missing luminous dissolve edge: {stars}");
            }
            Some(68) => {
                let green = |p: &[u8]| p[1] > 115 && p[0] < 80;
                assert!(count(305..455, 480..550, green) > 9000);
                assert_eq!(count(545..705, 480..550, green), 0);
            }
            _ => {}
        }
        if matches!(name, "trace" | "lift" | "wire") {
            let green = count(817..891, 170..600, |p| {
                p[1] > 140 && i16::from(p[1]) - i16::from(p[0]) > 35
            });
            assert!(
                green > 12,
                "highlighted wire should reach beyond the sockets, got {green} pixels"
            );
        }
        if name == "wire" {
            let green = |p: &[u8]| p[1] > 140 && i16::from(p[1]) - i16::from(p[0]) > 35;
            assert!(count(807..822, 534..548, green) > 25, "missing source");
            assert!(count(888..902, 183..197, green) > 25, "missing destination");
            assert_eq!(
                count(807..822, 479..493, green),
                0,
                "a drag must not trace an unrelated wire"
            );
        }
        if name == "format" {
            let selection = selection.expect("selected word must be drawn");
            let range = |a: f32, b: f32, max: u32| {
                (a * scale).max(0.) as usize..(b * scale).min(max as f32) as usize
            };
            let blue = count(
                range(selection.left(), selection.right(), size[0]),
                range(selection.top(), selection.bottom(), size[1]),
                |p| p[2] > 195 && p[0] < 169,
            );
            assert!(
                blue > 55,
                "the original selected glyph colour should remain visible {selection:?}, {blue} blue pixels"
            );
        }
        if let Some(out) = std::env::var_os("ASTRAE_DIALOGUE_PREVIEW_DIR") {
            let path = std::path::PathBuf::from(out).join(format!("dialogue-{name}.png"));
            image::RgbaImage::from_raw(size[0], size[1], pixels)
                .unwrap()
                .save(path)
                .unwrap();
        }
    };
    run(&mut editor, &mut renderer, "birth", [1440, 800]);
    run(&mut editor, &mut renderer, "graph", [1440, 800]);
    run(&mut editor, &mut renderer, "small", [900, 640]);
    let tab = editor.stories.current_mut().unwrap();
    let Content::Dialogue(doc) = &tab.content else {
        panic!()
    };
    tab.graph.text_edit = Some(Session::new(doc.node(1).unwrap()));
    run(&mut editor, &mut renderer, "text", [1280, 800]);
    run(&mut editor, &mut renderer, "text-compact", [493, 254]);
    let session = editor
        .stories
        .current_mut()
        .unwrap()
        .graph
        .text_edit
        .as_mut()
        .unwrap();
    let mut next = session.draft.clone();
    next.text = "Привет, капитан!\nСигнал из туманности.\nПривет, команда!".into();
    next.spans.clear();
    next.selection = "Привет, ".len().."Привет, капитан".len();
    next.paint(|f| {
        f.bold = true;
        f.italic = true;
        f.underline = true;
        f.font_size = 28.;
        f.color = Some([127, 183, 255]);
    });
    next.format.alignment = astrae_dialogue::TextAlign::Center;
    next.format.line_height = 1.5;
    session.edit(next, None, 0.);
    session.rewrite_fields = true;
    run(&mut editor, &mut renderer, "format", [1280, 900]);
    editor
        .stories
        .current_mut()
        .unwrap()
        .graph
        .text_edit
        .as_mut()
        .unwrap()
        .color = Some([127, 183, 255]);
    run(&mut editor, &mut renderer, "color", [1280, 900]);
    run(&mut editor, &mut renderer, "color-compact", [493, 254]);
    let session = editor
        .stories
        .current_mut()
        .unwrap()
        .graph
        .text_edit
        .as_mut()
        .unwrap();
    session.color = None;
    session.find_open = true;
    session.search = "ПРИВЕТ".into();
    session.replacement = "Здравствуй".into();
    run(&mut editor, &mut renderer, "search", [760, 900]);
    run(&mut editor, &mut renderer, "search-compact", [493, 254]);
    editor.stories.current_mut().unwrap().graph.text_edit = None;
    editor.preview_story().unwrap();
    editor
        .stories
        .current_mut()
        .unwrap()
        .graph
        .preview
        .as_mut()
        .unwrap()
        .player
        .apply(
            astrae_dialogue::runtime::DialogueAction::Advance,
            &mut vec![],
        );
    run(&mut editor, &mut renderer, "play", [1280, 800]);
    editor.stories.current_mut().unwrap().graph.preview = None;
    editor.stories.show_variables = true;
    run(&mut editor, &mut renderer, "library", [1280, 815]);
    editor.stories.show_variables = false;
    use crate::editor::narrative::Popup;
    editor.stories.current_mut().unwrap().popup = Some(Popup::Condition(1, Some(0)));
    run(&mut editor, &mut renderer, "condition", [1280, 815]);
    editor.stories.current_mut().unwrap().popup = None;
    let story = editor.stories.active.unwrap();
    editor.create_story(true).unwrap();
    run(&mut editor, &mut renderer, "empty", [1280, 815]);
    let tab = editor.stories.current_mut().unwrap();
    let character_id = tab.id;
    let Content::Character(c) = &mut tab.content else {
        unreachable!()
    };
    c.name = "Астра".into();
    c.description = "Навигатор исследовательского корабля. Слышит звёзды раньше остальных.".into();
    for (name, size, col) in [
        ("Спокойствие", 144, [67, 113, 170, 255u8]),
        ("Тревога", 108, [195, 122, 57, 255]),
        ("Радость", 240, [57, 142, 121, 255]),
    ] {
        let path = format!("{name}.png");
        image::RgbaImage::from_pixel(size, 144, image::Rgba(col))
            .save(editor.root.join(&path))
            .unwrap();
        c.portraits.push(astrae_dialogue::Portrait {
            label: name.to_owned(),
            uid: None,
            path,
        });
    }
    let person = tab.path.to_string_lossy().into_owned();
    run(&mut editor, &mut renderer, "loading", [760, 815]);
    run(&mut editor, &mut renderer, "character", [760, 815]);
    run(&mut editor, &mut renderer, "character-125", [950, 1020]);
    run(&mut editor, &mut renderer, "character-150", [1140, 1224]);
    run(&mut editor, &mut renderer, "character-hover", [760, 815]);
    run(&mut editor, &mut renderer, "character-glow", [760, 815]);
    run(&mut editor, &mut renderer, "character-left", [760, 815]);
    run(&mut editor, &mut renderer, "character-right", [760, 815]);
    for frame in 0..=68 {
        run(
            &mut editor,
            &mut renderer,
            &format!("remove-{frame:02}"),
            [760, 815],
        );
    }
    editor.browser.entries = crate::files::scan(&editor.root).unwrap();
    editor.stories.current_mut().unwrap().popup = Some(Popup::Image(None));
    run(&mut editor, &mut renderer, "choose-portrait", [760, 815]);
    run(&mut editor, &mut renderer, "filter-portrait", [760, 815]);
    for frame in 0..=60 {
        run(
            &mut editor,
            &mut renderer,
            &format!("add-{frame:02}"),
            [760, 815],
        );
    }
    editor.stories.current_mut().unwrap().history(false);
    editor.stories.current_mut().unwrap().history(false);
    run(&mut editor, &mut renderer, "character-narrow", [493, 570]);
    run(&mut editor, &mut renderer, "character-compact", [493, 310]);
    editor.stories.current_mut().unwrap().popup = Some(Popup::Image(None));
    run(&mut editor, &mut renderer, "images", [960, 660]);
    editor.stories.current_mut().unwrap().popup = None;
    editor.stories.active = Some(story);
    editor.stories.current_mut().unwrap().popup = Some(Popup::Speaker(1));
    run(&mut editor, &mut renderer, "speaker", [1280, 815]);
    let tab = editor.stories.current_mut().unwrap();
    let Content::Dialogue(d) = &mut tab.content else {
        unreachable!()
    };
    d.node_mut(1).unwrap().speaker = Some(person.clone());
    tab.popup = Some(Popup::Portrait(1));
    run(&mut editor, &mut renderer, "portraits", [1280, 815]);
    run(&mut editor, &mut renderer, "portraits-compact", [493, 254]);

    // Same positions and screen area as the reference editor's GPU workflow
    // (1280 by 900 minus the native title row and application footer).
    editor.create_story(false).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    tab.add(NodeKind::Line, None);
    let Content::Dialogue(d) = &mut tab.content else {
        unreachable!()
    };
    d.title = "Сигнал из туманности".into();
    d.node_mut(0).unwrap().position = [64., 180.];
    let line = d.node_mut(1).unwrap();
    line.position = [504., 180.];
    line.text = "Капитан, мы поймали сигнал. Исследуем источник или продолжим маршрут?".into();
    line.add_answer();
    line.add_answer();
    line.choices[0].text = "Исследовать сигнал".into();
    line.choices[1].text = "Продолжить маршрут".into();
    for (i, (name, y)) in [
        ("Курс на источник сигнала", 180.),
        ("Корабль продолжает путь", 458.),
    ]
    .into_iter()
    .enumerate()
    {
        let id = d.add(NodeKind::End, 1);
        let end = d.node_mut(id).unwrap();
        end.position = [944., y];
        end.text = name.into();
        d.node_mut(1).unwrap().set_output(i, Some(id));
    }
    for step in [
        "settled", "compare", "click", "trace", "wire", "drop", "lift", "cancel",
    ] {
        run(&mut editor, &mut renderer, step, [1280, 814]);
    }
    let tab = editor.stories.current_mut().unwrap();
    tab.selected = 3;
    tab.delete_node();
    run(&mut editor, &mut renderer, "dissolve", [1280, 814]);
    editor.stories.current_mut().unwrap().history(false);
    run(&mut editor, &mut renderer, "restore", [1280, 814]);

    use astrae_dialogue::conditions::{Operator, Rule, Value, Variable};
    for (id, name, value) in [
        (1, "Ключ найден", Value::Flag(true)),
        (2, "Количество расшифрованных сигналов", Value::Number(3)),
    ] {
        editor.stories.catalog.variables.insert(
            id,
            Variable {
                name: name.into(),
                default: value,
            },
        );
    }
    editor.stories.catalog.next_id = 3;
    editor.stories.catalog.save(&editor.root).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    tab.selected = 0;
    let Content::Dialogue(d) = &mut tab.content else {
        unreachable!()
    };
    let key = Rule {
        variable: 1,
        operator: Operator::Eq,
        value: Value::Flag(true),
    };
    d.node_mut(1).unwrap().set_output(1, Some(3));
    d.node_mut(0).unwrap().condition.rules.push(key.clone());
    d.node_mut(1).unwrap().condition.rules = vec![
        Rule {
            variable: 2,
            operator: Operator::Ge,
            value: Value::Number(3),
        },
        key,
    ];
    run(&mut editor, &mut renderer, "conditions", [1280, 814]);
    run(&mut editor, &mut renderer, "dpi-125", [1600, 1018]);
    run(&mut editor, &mut renderer, "dpi-150", [1920, 1221]);
    run(&mut editor, &mut renderer, "compact-dpi-150", [740, 381]);
    for (name, popup, size) in [
        ("rules", Some(Popup::Condition(1, None)), [1280, 814]),
        ("rules-compact", Some(Popup::Condition(1, None)), [493, 254]),
        ("issues", Some(Popup::Issues), [1024, 600]),
        ("navigator", Some(Popup::Find), [1280, 814]),
        ("find-compact", Some(Popup::Find), [493, 254]),
        ("compact", None, [493, 254]),
    ] {
        editor.stories.current_mut().unwrap().popup = popup;
        run(&mut editor, &mut renderer, name, size);
    }
    editor.stories.show_variables = true;
    run(&mut editor, &mut renderer, "variables", [1024, 650]);
    editor.stories.show_variables = false;
    let tab = editor.stories.current_mut().unwrap();
    let Content::Dialogue(d) = &mut tab.content else {
        unreachable!()
    };
    let line = d.node_mut(1).unwrap();
    line.speaker = Some(person);
    line.text =
        "Это наш собственный позывной. Но сообщение отправлено [color=#efbe7d]завтра[/color]."
            .into();
    line.condition = Default::default();
    line.choices[0].condition.rules.push(Rule {
        variable: 1,
        operator: Operator::Eq,
        value: Value::Flag(true),
    });
    d.node_mut(0).unwrap().condition = Default::default();
    tab.selected = 1;
    run(&mut editor, &mut renderer, "authoring", [1280, 814]);
    let tab = editor.stories.current_mut().unwrap();
    let Content::Dialogue(doc) = &tab.content else {
        unreachable!()
    };
    tab.graph.text_edit = Some(Session::new(doc.node(1).unwrap()));
    run(&mut editor, &mut renderer, "composer", [1280, 814]);
    run(&mut editor, &mut renderer, "composer-150", [1470, 924]);
    let tab = editor.stories.current_mut().unwrap();
    tab.graph.text_edit.as_mut().unwrap().expanded = true;
    run(&mut editor, &mut renderer, "composer-wide", [1280, 814]);
    editor.stories.current_mut().unwrap().graph.text_edit = None;
    editor.preview_story().unwrap();
    let preview = editor
        .stories
        .current_mut()
        .unwrap()
        .graph
        .preview
        .as_mut()
        .unwrap();
    assert!(preview.issue.is_none(), "{:?}", preview.issue);
    preview.player.apply(
        astrae_dialogue::runtime::DialogueAction::Advance,
        &mut vec![],
    );
    run(&mut editor, &mut renderer, "reading", [1280, 814]);
    run(&mut editor, &mut renderer, "reading-compact", [493, 254]);
    // The selected character without a portrait, then a hovered neighbour.
    editor.stories.active = Some(character_id);
    let Content::Character(c) = &mut editor.stories.current_mut().unwrap().content else {
        unreachable!()
    };
    c.portraits.clear();
    editor.stories.active = Some(story);
    editor.stories.current_mut().unwrap().popup = Some(Popup::Speaker(1));
    for (name, size) in [
        ("speaker-current", [900, 640]),
        ("speaker-current-125", [1125, 800]),
        ("speaker-current-150", [1350, 960]),
        ("speaker-detail-150", [564, 285]),
        ("speaker-hover", [564, 285]),
    ] {
        run(&mut editor, &mut renderer, name, size);
    }
    editor.create_story(true).unwrap();
    let Content::Character(other) = &mut editor.stories.current_mut().unwrap().content else {
        unreachable!()
    };
    other.name = "Лея".into();
    editor.stories.active = Some(story);
    run(&mut editor, &mut renderer, "speaker-list", [564, 363]);
    editor.create_story(false).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    for _ in 0..12 {
        tab.add(NodeKind::Line, None);
    }
    tab.add(NodeKind::End, None);
    run(&mut editor, &mut renderer, "large", [1280, 630]);

    // A connected voice line on a fixed canvas. Keep the text and answer
    // rows visible through the middle of the closing transition.
    editor.create_story(false).unwrap();
    let tab = editor.stories.current_mut().unwrap();
    tab.graph.zoom = 1.;
    tab.graph.pan = egui::Vec2::ZERO;
    tab.graph.fitted_size = None;
    let Content::Dialogue(doc) = &mut tab.content else {
        unreachable!()
    };
    doc.title = "Эхо Ориона".into();
    doc.node_mut(0).unwrap().position = [38., 144.];
    run(&mut editor, &mut renderer, "quiet", [900, 660]);
    let tab = editor.stories.current_mut().unwrap();
    tab.graph.link = Some((0, 0));
    tab.add(NodeKind::Line, Some([500., 56.]));
    let Content::Dialogue(doc) = &mut tab.content else {
        unreachable!()
    };
    let line = doc.node_mut(1).unwrap();
    line.text = "Слышишь? Кто-то отвечает нам с другой стороны туманности.".into();
    line.add_answer();
    line.add_answer();
    line.choices[0].text = "Ответить на сигнал".into();
    line.choices[1].text = "Изменить курс".into();
    for frame in 0..=103 {
        if frame == 60 {
            editor.stories.current_mut().unwrap().delete_node();
        }
        run(
            &mut editor,
            &mut renderer,
            &format!("signal-{frame:03}"),
            [900, 660],
        );
    }
}

#[test]
fn speaker_picker_filters_cyrillic_and_accepts_the_keyboard_selection() {
    use egui::{
        Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, pos2, vec2,
    };
    let (temp, root) = project();
    for path in [
        "people/Иван.dcharacter",
        "team/Иванка.dcharacter",
        "team/Ольга.dcharacter",
    ] {
        let path = Path::new(path);
        fs::create_dir_all(root.join(path.parent().unwrap())).unwrap();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        Content::Character(astrae_dialogue::Character {
            version: 1,
            name,
            description: String::new(),
            portraits: vec![],
        })
        .save(&root, path)
        .unwrap();
    }
    fs::write(root.join("team/Иван.png"), b"").unwrap();
    let mut editor = Editor::new(temp.path(), "player".into()).unwrap();
    editor.create_story(false).unwrap();
    editor
        .stories
        .current_mut()
        .unwrap()
        .add(NodeKind::Line, None);
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut frame = |events| {
        crate::checks::ui_frame(
            &ctx,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 840.))),
                events,
                ..Default::default()
            },
            |ui| crate::ui::story_canvas(ui, &mut editor),
        )
    };
    for _ in 0..24 {
        frame(vec![]);
    }
    let out = frame(vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Text(t) if t.galley.text() == "Выбрать персонажа" => {
                Some(t.pos + vec2(6., 7.))
            }
            _ => None,
        })
        .unwrap();
    frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    frame(vec![Event::PointerMoved(pos2(3., 410.))]);
    for _ in 0..18 {
        frame(vec![]);
    }
    frame(vec![Event::Text("ИВАН".into())]);
    let out = frame(vec![]);
    let labels = out
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        labels.contains(&"Иван") && labels.contains(&"Иванка"),
        "{labels:?}"
    );
    assert!(!labels.contains(&"Ольга") && !labels.contains(&"team/Иван.png"));
    for key in [Key::ArrowDown, Key::Enter] {
        for pressed in [true, false] {
            frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
    }
    let Content::Dialogue(d) = &editor.stories.current().unwrap().content else {
        unreachable!()
    };
    assert_eq!(
        d.node(1).unwrap().speaker.as_deref(),
        Some("team/Иванка.dcharacter")
    );
}
