use super::*;
use crate::{theme, ui::Shell, view::View};
use astrae_music::{Draft, Style};
use egui::{Frame, Pos2, RawInput, Rect, vec2};
use std::path::Path;

#[test]
fn window_moves_hold_the_wave_without_rewinding_playback() {
    let mut motion = art::Motion::default();
    let initial = motion.sample(1., true, 59.9, [0.1; 3]);
    for (now, cursor) in [(1.02, 59.92), (1.18, 0.08), (2.5, 1.4)] {
        motion.moved = true;
        assert_eq!(motion.sample(now, true, cursor, [1.; 3]), initial);
        assert_eq!(motion.sample(now + 0.01, true, cursor, [0.; 3]), initial);
    }
    let resumed = motion.sample(3., true, 1.9, [1.; 3]);
    assert!((0. ..=0.034).contains(&(resumed.0 - initial.0)));
    assert!(resumed.0 > initial.0);
    assert!(resumed.1[0] > 0.1 && resumed.1[0] < 0.5);
    assert_eq!(motion.sample(4., false, 1.9, [1.; 3]), resumed);
    let mut player = Player {
        motion,
        ..Default::default()
    };
    player.seek(0.5);
    assert_eq!(player.motion.sample(5., true, 30., [0.; 3]).0, 30.);
}

fn poll(music: &mut Music, editor: &Editor, ctx: &Context, until: impl Fn(&Music) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    loop {
        music.tick(ctx, editor);
        if until(music) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "music event timeout, error {:?}",
            music.error
        );
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[test]
fn collection_paths_are_deduplicated_by_directory_identity() {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = fixture(dir.path());
    let original = paths.output.clone();
    #[cfg(windows)]
    {
        paths.masters = paths.masters.canonicalize().unwrap();
    }
    #[cfg(not(windows))]
    {
        paths.masters = original.join("..");
    }
    assert!(paths.masters.join("RustStudio").is_dir());
    paths.shared = Some(original.parent().unwrap().to_owned());
    let songs = library::scan(&paths, &[]);
    assert_eq!(songs.len(), 6);
    assert_eq!(
        songs
            .iter()
            .filter(|s| s.score.is_some() && s.file.starts_with(&original))
            .count(),
        4
    );
}

#[test]
fn deleting_a_track_groups_only_its_files_and_restores_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let paths = fixture(dir.path());
    let songs = library::scan(&paths, &[]);
    let song = songs.iter().find(|s| s.score.is_some()).unwrap();
    let folder = song.file.parent().unwrap();
    let before = std::fs::read(&song.file).unwrap();
    let mut group = deletion::Pending::new(&paths, song)
        .unwrap()
        .remove()
        .unwrap();
    assert!(!folder.exists());
    assert_eq!(library::scan(&paths, &[]).len(), songs.len() - 1);
    group.restore().unwrap();
    assert_eq!(std::fs::read(&song.file).unwrap(), before);
    assert!(studio::read_score(&folder.join("score.json")).is_ok());

    let plain = songs
        .iter()
        .find(|s| s.file.starts_with(&paths.assets))
        .unwrap();
    let alt = plain.file.with_extension("ogg");
    std::fs::write(&alt, b"second encoding").unwrap();
    let other = paths.assets.join("score.json");
    std::fs::write(&other, b"unrelated").unwrap();
    let mut group = deletion::Pending::new(&paths, plain)
        .unwrap()
        .remove()
        .unwrap();
    assert!(!alt.exists() && !plain.file.exists() && other.exists());
    std::fs::write(&alt, b"new song").unwrap();
    assert!(group.restore().is_err());
    assert_eq!(std::fs::read(&alt).unwrap(), b"new song");
    assert!(!plain.file.exists());
    std::fs::remove_file(&alt).unwrap();
    group.restore().unwrap();
    assert_eq!(std::fs::read(&alt).unwrap(), b"second encoding");
    let pending = deletion::Pending::new(&paths, plain).unwrap();
    std::fs::write(&alt, b"changed").unwrap();
    assert!(pending.remove().is_err());
    assert!(plain.file.exists());
    let foreign = Roots::new(&dir.path().join("other"), &dir.path().join("elsewhere"));
    assert!(deletion::Pending::new(&foreign, song).is_err());
}

#[test]
fn discovers_real_tracks_deduplicates_encodings_and_handles_errors() {
    let dir = tempfile::tempdir().unwrap();
    let paths = fixture(dir.path());
    std::fs::write(paths.masters.join("After Hours.ogg"), b"duplicate").unwrap();
    std::fs::create_dir_all(paths.masters.join("build")).unwrap();
    std::fs::write(paths.masters.join("build/export.wav"), b"intermediate").unwrap();
    std::fs::write(paths.assets.join("missing.mp3"), b"broken").unwrap();
    let songs = library::scan(&paths, &[]);
    assert_eq!(songs.len(), 7);
    assert_eq!(songs.iter().filter(|s| s.score.is_some()).count(), 4);
    let master = songs.iter().find(|s| s.title == "After Hours").unwrap();
    assert_eq!(master.format(), "WAV");
    let bad = songs.iter().find(|s| s.title == "missing").unwrap();
    assert!(Decoded::read(&bad.file).is_err());
    let audio = Decoded::read(&master.file).unwrap();
    assert_eq!(audio.peaks.len(), 500);
    assert_eq!(audio.peaks.len(), audio.energy.len());
    assert!(
        audio
            .energy
            .iter()
            .any(|bands| bands.iter().all(|v| v.is_finite() && *v > 0.))
    );
    assert!(
        audio
            .peaks
            .iter()
            .all(|pair| pair.iter().all(|v| (0.0..=1.0).contains(v)))
    );
    let mut player = Player {
        device: Some(Audio::silent("")),
        decoded: Some(audio),
        ..Default::default()
    };
    assert!(player.toggle().is_err());
    assert!(!player.playing());
}

#[test]
fn both_local_render_and_external_publication_reach_the_drawer() {
    let (dir, _) = crate::checks::project();
    let editor = Editor::new(dir.path(), "player".into()).unwrap();
    let paths = fixture(dir.path());
    let ctx = Context::default();
    let lib = Library::start(paths.clone(), ctx.clone());
    let mut music = Music {
        library: Some(lib),
        loading: true,
        ..Default::default()
    };
    music.set_open(true);
    poll(&mut music, &editor, &ctx, |m| m.player.decoded.is_some());
    music.new_track();
    let initial = music.form.as_ref().unwrap();
    let score = initial.score.clone();
    music.start_render(&ctx, "Ночной сеанс".into(), score.clone());
    assert!(music.busy());
    poll(&mut music, &editor, &ctx, |m| {
        !m.busy()
            && m.form.is_none()
            && m.song().is_some_and(|s| s.title == "Ночной сеанс")
            && m.player.decoded.is_some()
    });
    assert!(music.replay.is_some());
    assert!(music.error.is_none());
    music.new_track();
    music.start_render(&ctx, "Ночной сеанс".into(), score.clone());
    poll(&mut music, &editor, &ctx, |m| {
        !m.busy() && m.error.is_some()
    });
    assert!(
        music.form.is_some(),
        "a rejected save must keep the editable draft"
    );
    music.form = None;
    music.error = None;
    // Pause an independent writer after its first published progress record.
    let (ready_tx, ready_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let mut calls = 0;
        studio::save(&paths.output, "Сигналы", &score, |_| {
            calls += 1;
            if calls == 2 {
                ready_tx.send(())?;
                go_rx.recv_timeout(Duration::from_secs(10))?;
            }
            Ok(())
        })
        .unwrap()
    });
    ready_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    poll(&mut music, &editor, &ctx, |m| {
        m.job
            .as_ref()
            .is_some_and(|j| j.local.is_none() && j.title == "Сигналы")
    });
    assert!(!music.songs.iter().any(|s| s.title == "Сигналы"));
    go_tx.send(()).unwrap();
    let output = writer.join().unwrap();
    poll(&mut music, &editor, &ctx, |m| {
        !m.busy()
            && m.song()
                .is_some_and(|s| s.file == output.directory.join("track.wav"))
            && m.player.decoded.is_some()
    });
    assert!(music.replay.is_some());
    assert!(!music.playing(), "new files should never auto-play");
}

#[test]
fn composer_numbers_edit_the_score_and_respect_the_tempo_limit() {
    use egui::{Event, MouseWheelUnit, TouchPhase, pos2};
    let ctx = Context::default();
    theme::style(&ctx);
    let mut music = Music::default();
    music.new_track();
    let mut time = 0.;
    let mut frame = |events| {
        time += 1. / 60.;
        let mut input = raw([300, 550], 1., time);
        input.events = events;
        ctx.run_ui(input, |ui| music.composer(ui, ui.max_rect()))
            .drop_without_applying_deltas();
        let score = &music.form.as_ref().unwrap().score;
        (score.bpm, score.bars)
    };
    let wheel = |n| Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: MouseWheelUnit::Line,
        delta: vec2(0., n),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    let bpm = Event::PointerMoved(pos2(245., 246.));
    let bars = Event::PointerMoved(pos2(245., 296.));
    frame(vec![]);
    frame(vec![bpm.clone()]);
    assert_eq!(frame(vec![wheel(1.)]), (49., 8));
    frame(vec![bars]);
    assert_eq!(frame(vec![wheel(100.)]), (49., 61));
    frame(vec![bpm]);
    assert_eq!(frame(vec![wheel(-100.)]), (30., 37));
}

#[test]
fn keyboard_and_pointer_operate_the_real_drawer() {
    use egui::{Event, PointerButton, pos2};
    let (dir, _) = crate::checks::project();
    let mut editor = Editor::new(dir.path(), "player".into()).unwrap();
    editor.browser.visible = true;
    let paths = fixture(dir.path());
    let ctx = Context::default();
    theme::style(&ctx);
    let mut shell = Shell::default();
    shell.music.songs = library::scan(&paths, &[]);
    shell.music.library = Some(Library::start(paths.clone(), ctx.clone()));
    let i = shell
        .music
        .songs
        .iter()
        .position(|s| s.title == "Ночная смена")
        .unwrap();
    shell.music.select(i);
    shell.music.player.decoded = Some(Decoded::read(&shell.music.song().unwrap().file).unwrap());
    shell.music.height = Some(600.);
    let mut time = 0.;
    let confirm = std::cell::Cell::new(None);
    let mut step = |shell: &mut Shell, editor: &mut Editor, events: Vec<Event>| {
        time += 1. / 30.;
        let mut input = raw([1140, 600], 1., time);
        input.events = events;
        let output = frame(&ctx, shell, editor, input);
        confirm.set(output.shapes.iter().find_map(|shape| {
            if let egui::Shape::Text(text) = &shape.shape
                && text.galley.text() == "Удалить"
            {
                return Some(text.pos + text.galley.size() * 0.5);
            }
            None
        }));
        output.drop_without_applying_deltas()
    };
    let mut click = |shell: &mut Shell, editor: &mut Editor, at: Pos2| {
        step(shell, editor, vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            step(
                shell,
                editor,
                vec![Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        step(shell, editor, vec![]);
    };
    click(&mut shell, &mut editor, pos2(300., 583.));
    assert!(shell.music.open);
    assert!(!editor.browser.visible);
    shell.drawer_progress = 1.;
    // Let the drawer settle after jumping past its opening animation.
    click(&mut shell, &mut editor, pos2(100., 492.));
    click(&mut shell, &mut editor, pos2(240., 130.));
    assert!(
        shell.music.deletion.pending.is_some(),
        "error {:?}, selection {:?}",
        shell.music.error,
        shell.music.selected
    );
    click(&mut shell, &mut editor, pos2(100., 380.));
    assert!(shell.music.deletion.pending.is_none());
    assert_eq!(library::scan(&paths, &[]).len(), shell.music.songs.len());
    click(&mut shell, &mut editor, pos2(240., 130.));
    click(
        &mut shell,
        &mut editor,
        confirm.get().expect("delete confirmation"),
    );
    assert!(shell.music.deletion.can_undo());
    assert!(shell.music.deletion.effect.is_some());
    assert_eq!(
        library::scan(&paths, &[]).len(),
        shell.music.songs.len() - 1
    );
    click(&mut shell, &mut editor, pos2(243., 32.));
    assert!(!shell.music.deletion.can_undo());
    assert!(shell.music.deletion.effect.is_none());
    assert_eq!(library::scan(&paths, &[]).len(), shell.music.songs.len());
    shell.music.replay = Some(0.);
    click(&mut shell, &mut editor, pos2(768., 366.));
    assert!(shell.music.replay.is_none());
    assert!((0.4..0.6).contains(&shell.music.player.position));
    click(&mut shell, &mut editor, pos2(426., 533.));
    assert!(!shell.music.player.repeat);
    click(&mut shell, &mut editor, pos2(1070., 533.));
    assert!((0.4..0.65).contains(&shell.music.player.volume));
    click(&mut shell, &mut editor, pos2(134., 533.));
    assert!(shell.music.form.is_some());
    click(&mut shell, &mut editor, pos2(218., 208.));
    assert!(
        shell
            .music
            .form
            .as_ref()
            .unwrap()
            .score
            .tracks
            .iter()
            .any(|t| t.instrument == Instrument::Kick)
    );
    click(&mut shell, &mut editor, pos2(19., 30.));
    assert!(shell.music.form.is_none());
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    step(&mut shell, &mut editor, vec![key(Key::F, Modifiers::CTRL)]);
    step(&mut shell, &mut editor, vec![Event::Text("сме".to_owned())]);
    assert_eq!(shell.music.query, "сме");
    ctx.memory_mut(|m| m.surrender_focus(egui::Id::unique(widgets::SEARCH)));
    step(&mut shell, &mut editor, vec![key(Key::M, Modifiers::CTRL)]);
    assert!(!shell.music.open);
    assert_eq!(shell.music.player.position, 0.);
}

fn fixture(base: &Path) -> Roots {
    let masters = base.join("Music");
    let output = masters.join("RustStudio");
    std::fs::create_dir_all(&output).unwrap();
    let roots = Roots {
        output,
        masters,
        assets: base.join("assets/music"),
        shared: None,
    };
    for (n, (title, style)) in [
        ("Ночная смена", Style::NightRoom),
        ("Утренний свет", Style::QuietPiano),
        ("Дальние огни", Style::Pulse),
        ("Пустой коридор", Style::Suspense),
    ]
    .into_iter()
    .enumerate()
    {
        let score = Draft {
            style,
            bars: Some(2),
            bpm: None,
            root: None,
            seed: n as u32,
        }
        .compose()
        .unwrap();
        studio::save(&roots.output, title, &score, |_| Ok(())).unwrap();
    }
    let recorded = roots.output.join("Ночная смена/track.wav");
    std::fs::copy(&recorded, roots.masters.join("After Hours.wav")).unwrap();
    std::fs::create_dir_all(&roots.assets).unwrap();
    std::fs::copy(&recorded, roots.assets.join("Game.wav")).unwrap();
    roots
}

fn frame(ctx: &Context, shell: &mut Shell, editor: &mut Editor, raw: RawInput) -> egui::FullOutput {
    let view = View::default();
    ctx.run_ui(raw, |ui| {
        theme::track_focus(ctx);
        shell.music.keys(ctx, editor);
        egui::Panel::bottom("status")
            .frame(Frame::NONE)
            .show_separator_line(false)
            .exact_size(theme::FOOT)
            .show(ui, |ui| {
                crate::ui::footer::footer(ui, editor, shell, &Default::default())
            });
        shell.bottom_drawer(ctx, ui.available_rect_before_wrap(), editor, &view);
    })
}

fn raw(size: [u32; 2], dpi: f32, time: f64) -> RawInput {
    let mut raw = RawInput {
        time: Some(time),
        predicted_dt: 1. / 60.,
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            vec2(size[0] as f32, size[1] as f32) / dpi,
        )),
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(dpi);
    raw
}

#[test]
#[ignore = "requires a graphics device"]
fn music_drawer_gpu() {
    use astrae_render::{Capture, Gpu, platform_instance};
    let (dir, _) = crate::checks::project();
    let mut editor = Editor::new(dir.path(), "player".into()).unwrap();
    editor.browser.visible = false;
    let paths = std::env::var_os("ASTRAE_MUSIC_REVIEW_SOURCE")
        .map(PathBuf::from)
        .map(|masters| Roots {
            output: masters.join("RustStudio"),
            masters,
            assets: dir.path().join("assets/music"),
            shared: None,
        })
        .unwrap_or_else(|| fixture(dir.path()));
    let songs = library::scan(&paths, &[]);
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
    crate::effects::install_buttons(&mut renderer, &gpu.device, format, false);
    crate::effects::install_stars(&mut renderer, &gpu.device, format);
    crate::effects::install_music(&mut renderer, &gpu.device, format);
    let playback = std::env::var("ASTRAE_MUSIC_PLAYBACK").ok();

    for (name, size, dpi) in [
        ("library", [1400, 660], 1.),
        ("delete", [1140, 600], 1.),
        ("dissolve", [1140, 600], 1.),
        ("playback", [1400, 660], 1.),
        ("creation", [1320, 640], 1.),
        ("replay", [1240, 580], 1.),
        ("composer", [1160, 608], 1.),
        ("master", [1024, 546], 1.),
        ("compact", [740, 414], 1.),
        ("small", [740, 322], 1.5),
        ("small-list", [740, 322], 1.5),
        ("small-parts", [740, 322], 1.5),
        ("small-form", [740, 322], 1.5),
        ("small-new", [740, 322], 1.5),
        ("dpi-150", [1440, 820], 1.5),
        ("empty", [920, 460], 1.),
    ] {
        let ctx = Context::default();
        theme::style(&ctx);
        let mut shell = Shell {
            drawer_progress: 1.,
            showing_music: true,
            ..Default::default()
        };
        let music = &mut shell.music;
        music.open = true;
        music.height = Some(size[1] as f32);
        if name != "empty" {
            if matches!(name, "library" | "delete" | "compact" | "small-list") {
                music.library = Some(Library::start(paths.clone(), ctx.clone()));
            }
            music.songs = songs.clone();
            let i = if name == "playback"
                && let Some(title) = &playback
            {
                Some(
                    songs
                        .iter()
                        .position(|s| s.title == *title)
                        .expect("playback track"),
                )
            } else if name == "master" {
                songs.iter().position(|s| s.score.is_none())
            } else {
                songs
                    .iter()
                    .position(|s| matches!(s.title.as_str(), "night shift" | "Ночная смена"))
            }
            .or_else(|| songs.iter().position(|s| s.score.is_some()))
            .unwrap();
            music.select(i);
            let song = &music.songs[i];
            music.player.decoded = Some(Decoded::read(&song.file).unwrap());
            music.player.position = 0.355;
            match name {
                "dissolve" => {
                    // Simulate the refreshed list without touching any audio files.
                    let index = 1;
                    music.deletion.effect = Some(deletion::Dissolve {
                        song: music.songs.remove(index),
                        index,
                        selected: true,
                        start: Some(20.),
                    });
                    music.selected = Some(i.saturating_sub(usize::from(i > index)));
                    music.scroll_to = false;
                }
                "delete" => music.ask_delete(i),
                "playback" => {
                    // Drive the cursor at a fixed rate without opening an audio device.
                    music.player.paused = false;
                    music.player.position = 0.;
                }
                "creation" => {
                    music.player.stop();
                    music.job = Some(Creation {
                        score: song.score.clone().unwrap(),
                        title: "Тихий коридор".into(),
                        progress: Progress::Synth {
                            track: 2,
                            done: 5,
                            total: 11,
                        },
                        local: None,
                    });
                }
                "replay" => {
                    music.player.stop();
                    music.replay = Some(20. - music.replay_seconds() * 0.57);
                }
                "small-list" => music.show_list = true,
                "small-parts" => music.compact_parts = true,
                "composer" | "small-form" => music.new_track(),
                "small-new" => {
                    music.songs.clear();
                    music.selected = None;
                    music.player.decoded = None;
                }
                _ => {}
            }
        }
        let mut animation = if name == "replay"
            && let Some(path) = std::env::var_os("ASTRAE_MUSIC_PREVIEW_GIF")
        {
            let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(
                std::fs::File::create(path).unwrap(),
                12,
            );
            encoder
                .set_repeat(image::codecs::gif::Repeat::Infinite)
                .unwrap();
            Some(encoder)
        } else {
            None
        };
        let duration = shell.music.replay_seconds();
        let frames = if name == "dissolve" {
            if std::env::var_os("ASTRAE_MUSIC_PREVIEW_DIR").is_some() {
                36
            } else {
                3
            }
        } else if name == "playback" {
            if playback.is_some() { 239 } else { 3 }
        } else if animation.is_some() {
            (duration * 20.) as usize + 13
        } else {
            0
        };
        let mut previous = Vec::new();
        for index in 0..=frames {
            let now = if name == "dissolve" {
                20. + 1.2 * index as f64 / frames as f64
            } else if name == "playback" {
                let t = index as f64 / 30.;
                let seconds = shell.music.song().unwrap().seconds;
                shell.music.player.position = (t / seconds).fract() as f32;
                if playback.is_none() && index == 3 {
                    shell.music.player.paused = true;
                }
                20. + t
            } else if index == 0 {
                20.
            } else {
                let start = 21.;
                let t = (index - 1) as f64 / 20.;
                shell.music.replay = (t < duration).then_some(start);
                start + t
            };
            let mut retired = Vec::new();
            let mut jobs = vec![];
            for i in 0..if index == 0 { 3 } else { 1 } {
                let out = frame(
                    &ctx,
                    &mut shell,
                    &mut editor,
                    raw(
                        size,
                        dpi,
                        if matches!(name, "playback" | "dissolve") {
                            now
                        } else {
                            now + i as f64 * 0.02
                        },
                    ),
                );
                assert!((out.pixels_per_point - dpi).abs() < 0.01);
                retired.extend(crate::effects::upload_textures(
                    &mut renderer,
                    &gpu,
                    out.textures_delta,
                ));
                jobs = ctx.tessellate(out.shapes, dpi);
            }
            let target = Capture::new(&gpu, size[0], size[1]);
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: size,
                pixels_per_point: dpi,
            };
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
            if name == "dissolve" {
                let strip: Vec<_> = pixels
                    .chunks_exact(size[0] as usize * 4)
                    .skip(164)
                    .take(50)
                    .flat_map(|row| &row[10 * 4..256 * 4])
                    .copied()
                    .collect();
                if index == 0 {
                    previous = strip;
                } else if index == frames / 3 {
                    assert!(
                        strip
                            .iter()
                            .zip(&previous)
                            .filter(|(a, b)| a.abs_diff(**b) > 30)
                            .count()
                            > 500
                    );
                    assert!(shell.music.deletion.effect.is_some());
                } else if index == frames {
                    assert!(shell.music.deletion.effect.is_none());
                }
            }
            if name == "playback" && playback.is_none() {
                // Only the shader is visible in this strip (no title or playhead).
                let strip: Vec<_> = pixels
                    .chunks_exact(size[0] as usize * 4)
                    .skip(90)
                    .take(90)
                    .flat_map(|row| &row[480 * 4..])
                    .copied()
                    .collect();
                if index == 3 {
                    assert!(strip == previous, "waves moved on pause");
                } else if index > 0 {
                    let changed = strip
                        .iter()
                        .zip(&previous)
                        .filter(|(a, b)| a.abs_diff(**b) > 3)
                        .count();
                    assert!(changed > strip.len() / 100, "waves did not animate");
                }
                previous = strip;
                if index > 0 {
                    continue;
                }
            }
            if index > 0
                && let Some(encoder) = animation.as_mut()
            {
                let img = image::RgbaImage::from_raw(size[0], size[1], pixels).unwrap();
                encoder
                    .encode_frame(image::Frame::from_parts(
                        img,
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(50, 1),
                    ))
                    .unwrap();
                continue;
            }
            assert!(
                pixels
                    .chunks_exact(4)
                    .filter(|c| c[0] > 110 && c[1] > 95 && c[2] > 90)
                    .count()
                    > 160,
                "missing music panel text at {name}"
            );
            if let Some(folder) = std::env::var_os("ASTRAE_MUSIC_PREVIEW_DIR") {
                let folder = PathBuf::from(folder);
                std::fs::create_dir_all(&folder).unwrap();
                let file = if name == "dissolve" || (name == "playback" && playback.is_some()) {
                    format!("{name}-{index:03}.png")
                } else {
                    format!("{name}.png")
                };
                image::save_buffer(
                    folder.join(file),
                    &pixels,
                    size[0],
                    size[1],
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
    }
}

#[test]
fn time_and_captions() {
    assert_eq!(widgets::clock(74.2), "1:14");
    assert_eq!(
        widgets::plural(11, ["такт", "такта", "тактов"]),
        "11 тактов"
    );
    assert_eq!(widgets::plural(21, ["такт", "такта", "тактов"]), "21 такт");
}
