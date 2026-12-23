use super::*;

#[test]
fn animation_clock_pauses_scrubs_loops_and_stops_at_the_end() {
    let mut player = Player::default();
    player.toggle(2., 13.);
    player.advance(2., 13.5);
    assert_eq!(player.time, 0.5);
    player.toggle(2., 13.5);
    player.advance(2., 100.);
    assert_eq!(player.time, 0.5);
    player.speed = 2.;
    player.toggle(2., 100.);
    player.advance(2., 101.5);
    assert_eq!(player.time, 1.5);
    player.seek(1.75);
    assert!(player.active && player.last_tick.is_none());
    player.repeat = false;
    player.toggle(2., 103.);
    player.advance(2., 104.);
    assert_eq!(player.time, 2.);
    assert!(player.last_tick.is_none());
    player.toggle(2., 107.);
    assert_eq!(player.time, 0.);
    player.stop();
    assert!(!player.active && player.last_tick.is_none());
    player.toggle(0., 108.);
    assert!(player.active && player.last_tick.is_none());
    assert_eq!(player.time, 0.);
}

#[test]
fn animation_panel_uses_selection_falls_back_without_one_and_releases_on_close() {
    use crate::{
        checks::{animated::fixture, ui_frame},
        theme,
        ui::{Shell, footer},
    };
    use egui::{Event, RawInput};

    let (_dir, mut editor, mut scene) = fixture();
    assert!(Animations::show_button(&editor, &scene));
    let root = editor.root.clone();
    let ctx = Context::default();
    theme::style(&ctx);
    let mut shell = Shell::default();
    editor.browser.visible = true;
    let first = editor.tab().document.nodes[0].id;
    let other = editor.tab().document.nodes[1].id;
    editor.tab().selection.replace(None);
    let mut time = 0.;
    let mut draw =
        |shell: &mut Shell, editor: &mut Editor, scene: &PreviewScene, key: Option<Key>| {
            time += 0.05;
            let mut input = RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(740., 510.))),
                ..Default::default()
            };
            if let Some(key) = key {
                let modifiers = if key == Key::A {
                    Modifiers::CTRL | Modifiers::SHIFT
                } else {
                    Modifiers::NONE
                };
                input.events.push(Event::ModifiersChanged(modifiers));
                for pressed in [true, false] {
                    input.events.push(Event::Key {
                        key,
                        pressed,
                        physical_key: None,
                        repeat: false,
                        modifiers,
                    });
                }
            }
            ui_frame(&ctx, input, |ui| {
                shell
                    .animations
                    .shortcut(&ctx, editor, &mut shell.music, scene);
                egui::Panel::bottom("status")
                    .frame(egui::Frame::NONE)
                    .exact_size(theme::FOOT)
                    .show(ui, |ui| footer(ui, editor, shell, scene));
                shell.animations.show(ui, editor, scene, true);
            })
            .drop_without_applying_deltas();
        };
    draw(&mut shell, &mut editor, &scene, Some(Key::A));
    for _ in 0..6 {
        draw(&mut shell, &mut editor, &scene, None);
    }
    assert!(shell.animations.open && !editor.browser.visible);
    assert!(shell.animation_sample().is_none());
    draw(&mut shell, &mut editor, &scene, Some(Key::Space));
    draw(&mut shell, &mut editor, &scene, None);
    let playing = shell.animation_sample().unwrap();
    assert_eq!(playing.rig.node, first);
    assert!(playing.time > 0.);
    draw(&mut shell, &mut editor, &scene, Some(Key::Space));
    let paused = shell.animation_sample();
    draw(&mut shell, &mut editor, &scene, None);
    assert_eq!(shell.animation_sample(), paused);
    editor.tab().selection.replace(Some(Target::Node(other)));
    draw(&mut shell, &mut editor, &scene, None);
    assert!(shell.animation_sample().is_none());
    draw(&mut shell, &mut editor, &scene, Some(Key::Space));
    assert_eq!(shell.animation_sample().unwrap().rig.node, other);
    draw(&mut shell, &mut editor, &scene, Some(Key::Escape));
    assert!(!shell.animations.open && shell.animation_sample().is_none());
    editor.create();
    scene.sync_tab(editor.tab(), &root, false).unwrap();
    draw(&mut shell, &mut editor, &scene, Some(Key::A));
    draw(&mut shell, &mut editor, &scene, Some(Key::Space));
    assert!(!Animations::show_button(&editor, &scene));
    assert!(!shell.animations.open && shell.animations.bound.is_none());
    assert!(shell.animation_sample().is_none());
}

#[test]
fn fbx_drop_autoplays_on_the_bound_character_and_never_writes_into_the_project() {
    use crate::checks::{project, ui_frame};
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::{Duration, Instant},
    };
    #[derive(Debug)]
    struct DropPath(PathBuf);
    impl egui::DroppedFile for DropPath {
        fn path(&self) -> &Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            unreachable!()
        }
    }

    let (dir, root) = project();
    let fbx = include_str!("../../assets/animated.fbx");
    std::fs::write(root.join("base.fbx"), fbx).unwrap();
    let source = dir.path().join("motion.FBX");
    std::fs::write(&source, fbx).unwrap();
    let mut editor = Editor::new(dir.path(), "astrae".into()).unwrap();
    let mut scene = PreviewScene::default();
    editor.open_model("base.fbx".into()).unwrap();
    scene.sync_tab(editor.tab(), &root, false).unwrap();
    let doc = editor.tab().document.clone();
    let mut panel = Animations::default();
    panel.toggle(&mut editor, &mut super::super::music::Music::default());
    let ctx = Context::default();
    crate::theme::style(&ctx);
    let mut now = 0.;
    let mut frame = |panel: &mut Animations,
                     scene: &mut PreviewScene,
                     editor: &mut Editor,
                     drop: Option<PathBuf>| {
        now += 0.1;
        panel.poll(editor, scene);
        let mut input = egui::RawInput {
            time: Some(now),
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(900., 520.))),
            events: vec![egui::Event::PointerMoved(pos2(230., 480.))],
            ..Default::default()
        };
        if let Some(path) = drop {
            input.dropped_files.push(Arc::new(DropPath(path)));
        }
        ui_frame(&ctx, input, |ui| {
            panel.show(ui, editor, scene, true);
        })
        .drop_without_applying_deltas();
    };
    for _ in 0..6 {
        frame(&mut panel, &mut scene, &mut editor, None);
    }
    frame(&mut panel, &mut scene, &mut editor, Some(source.clone()));
    let limit = Instant::now() + Duration::from_secs(5);
    while panel.import.is_some() {
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(2));
        frame(&mut panel, &mut scene, &mut editor, None);
    }
    frame(&mut panel, &mut scene, &mut editor, None);
    assert_eq!(panel.error, None);
    let sample = panel
        .sample()
        .expect("drop should start first compatible take");
    assert_eq!(sample.clip, 1);
    assert!(sample.time > 0.);
    assert_eq!(scene.animation_targets(editor.tab())[0].clips.len(), 2);
    assert_eq!(editor.tab().document, doc);
    assert!(!root.join("motion.FBX").exists());
    assert_eq!(std::fs::read_to_string(source).unwrap(), fbx);
}

#[test]
fn animation_panel_uses_selection_and_shows_button_only_while_scene_has_clips() {
    let (dir, root) = crate::checks::project();
    let fbx = include_str!("../../assets/animated.fbx");
    let motion = root.join("motion.fbx");
    std::fs::write(&motion, fbx).unwrap();
    std::fs::write(
        root.join("rig.fbx"),
        fbx.replace("C: \"OP\",8,5,\"Lcl Translation\"", ""),
    )
    .unwrap();
    let mut editor = Editor::new(dir.path(), "astrae".into()).unwrap();
    let tab = editor.tab();
    tab.insert("Actor".into(), Some("rig.fbx".into()), glam::Vec3::ZERO);
    let id = tab.id;
    let mut scene = PreviewScene::default();
    scene.sync_tab(tab, &root, false).unwrap();
    let actor = &scene.animation_targets(tab)[0];
    let rig = actor.rig;
    let clips = scene.motion_target(actor).load_fbx(&motion).unwrap();
    assert!(!Animations::show_button(&editor, &scene));
    assert!(Animations::available(&editor, &scene));
    scene.attach_fbx(id, rig, motion, clips).unwrap();
    assert!(Animations::show_button(&editor, &scene));
    assert!(scene.detach_motion(id, rig, 0));
    assert!(!Animations::show_button(&editor, &scene));
}
