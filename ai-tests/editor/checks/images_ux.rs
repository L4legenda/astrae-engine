// Shared assertions for the production egui pass. Use the rendered text so that
// a clipped or missing command fails even if its keyboard shortcut still works.
impl Harness {
    fn command_rect(&mut self, text: &str) -> Rect {
        let out = self.frame(vec![]);
        let viewport = Rect::from_min_size(
            Pos2::ZERO,
            vec2(self.dims[0] as f32, self.dims[1] as f32) / self.dpi,
        );
        let mut seen = Vec::new();
        for item in &out.shapes {
            if let egui::Shape::Text(t) = &item.shape {
                let value = t.galley.text();
                if value == text {
                    let bounds = t.visual_bounding_rect();
                    let clip = item.clip_rect.intersect(viewport);
                    assert!(
                        clip.expand(2.).contains_rect(bounds),
                        "{value} at {bounds:?} clipped to {clip:?}"
                    );
                    return bounds;
                }
                seen.push(value);
            }
        }
        panic!("Missing command {text:?} in {seen:?}")
    }

    fn click_command(&mut self, text: &str) {
        let pt = self.command_rect(text).center();
        self.click(pt);
        self.idle();
    }

    fn workspace_layout(&self) -> layout::Workspace {
        layout::Workspace::new(
            self.workspace,
            self.editor.images.current().unwrap().editing,
            self.studio.width,
            self.studio.collapsed,
            self.studio.compact_layers,
        )
    }
}

const IMAGE_VIEWPORTS: [([u32; 2], f32); 9] = [
    ([740, 510], 0.75),
    ([740, 510], 1.),
    ([740, 510], 1.25),
    ([740, 510], 1.5),
    ([1024, 720], 2.),
    ([1440, 880], 1.),
    ([1440, 880], 1.5),
    ([1480, 1020], 2.),
    ([2880, 1760], 2.),
];

#[test]
fn controls_remain_separate_and_transform_can_finish_by_click_at_each_scale() {
    let mut h = Harness::new(80, 60, true);
    for (dims, dpi) in IMAGE_VIEWPORTS {
        h.dims = dims;
        h.dpi = dpi;
        h.idle();
        let layout = h.workspace_layout();
        let mut controls: Vec<_> = (0..6).map(|i| layout::tool(layout.rail, i)).collect();
        controls.extend((0..2).map(|i| layout::history(layout.rail, i)));
        controls.extend(layout::colors(layout.rail));
        for (i, a) in controls.iter().enumerate() {
            assert!(
                layout.rail.contains_rect(*a),
                "{dims:?} {dpi}, {a:?} outside {:?}",
                layout.rail
            );
            for b in &controls[i + 1..] {
                // The two colour samples intentionally overlap.
                if i != controls.len() - 2 {
                    assert!(!a.intersects(*b), "{dims:?} {dpi} {a:?} intersects {b:?}");
                }
            }
        }
        h.key(Key::T, Modifiers::CTRL);
        h.idle();
        assert!(h.page().transform.active());
        let apply = h.command_rect("Применить");
        let cancel = h.command_rect("Отмена");
        assert!(apply.right() < cancel.left());
        h.click_command("Отмена");
        assert!(!h.page().transform.active());
        h.key(Key::T, Modifiers::CTRL);
        h.idle();
        h.click_command("Применить");
        assert!(!h.page().transform.active());
        h.key(Key::B, Modifiers::NONE);
        h.idle();
        let main = layout::colors(layout.rail)[2].center();
        h.click(main);
        h.idle();
        assert!(h.studio.tools.modal());
        h.command_rect("Основной цвет");
        h.command_rect("Выбрать");
        h.command_rect("В образцы");
        h.click_command("Отмена");
        assert!(!h.studio.tools.modal());
        assert!(!h.book().dirty());
    }
}

#[test]
fn quick_fill_uses_the_fitted_picture_at_each_scale() {
    let mut h = Harness::new(640, 440, true);
    h.studio.tools.colors[0] = [1., 0., 0., 1.];
    let original = h.book().live.revision;
    for (dims, dpi) in IMAGE_VIEWPORTS {
        h.dims = dims;
        h.dpi = dpi;
        h.idle();
        let start = layout::colors(h.workspace_layout().rail)[2].center();
        let end = canvas::position(h.picture(), vec2(640., 440.), pos2(320., 110.));
        h.frame(vec![Event::PointerMoved(start)]);
        h.frame(vec![
            pointer(start, true),
            Event::PointerMoved(end),
            pointer(end, false),
        ]);
        h.idle();
        let image = h.book().live.preview();
        let pixel = |y: usize| &image.pixels[(y * 640 + 320) * 4..(y * 640 + 321) * 4];
        assert_eq!(pixel(110), [255, 0, 0, 255], "fill at {dims:?} × {dpi}");
        assert_eq!(pixel(330), [71, 188, 163, 175]);
        h.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(h.book().live.revision, original);
    }
}

#[test]
fn fitted_image_leaves_the_rotation_handle_and_pixels_reachable() {
    let mut h = Harness::new(640, 440, true);
    h.idle();
    for (size, scale, film) in [
        ([740, 510], 1.5, false),
        ([740, 510], 1.5, true),
        ([740, 510], 1., false),
        ([740, 510], 1.25, true),
        ([1024, 720], 2., true),
        ([1440, 880], 1.5, true),
        ([1440, 880], 1., false),
        ([1480, 1020], 2., false),
    ] {
        h.dims = size;
        h.dpi = scale;
        h.page().animation.visible = film;
        h.key(Key::B, Modifiers::NONE);
        h.idle();
        let mut canvas = h.workspace_layout().canvas;
        if film {
            canvas.max.y = timeline::panel(canvas).top() - 4.;
        }
        let picture = h.picture();
        assert!(!picture.intersects(h.studio.tools.rail_rect(canvas)));
        h.key(Key::A, Modifiers::COMMAND);
        h.key(Key::T, Modifiers::CTRL);
        h.idle();
        assert_eq!(picture, h.picture(), "changing tools shifted the picture");
        let knob = picture.center_top() - vec2(0., transform::ROTATION_ARM);
        assert!(canvas.contains_rect(Rect::from_center_size(knob, Vec2::splat(18.))));
        let drawn = h.frame(vec![]).shapes.into_iter().any(|item| {
            matches!(item.shape, egui::Shape::Circle(c)
                if c.center.distance(knob) < 1. && c.radius == 5.
                && item.clip_rect.contains_rect(Rect::from_center_size(knob, Vec2::splat(12.))))
        });
        assert!(drawn, "rotation handle at {knob:?} in {canvas:?}");
        h.frame(vec![Event::PointerMoved(knob), pointer(knob, true)]);
        assert!(h.page().transform.dragging());
        h.frame(vec![pointer(knob, false)]);
        h.click_command("Отмена");
        h.key(Key::D, Modifiers::COMMAND);
    }
}

#[test]
fn selection_actions_follow_the_target_without_stealing_strokes() {
    let mut h = Harness::new(640, 440, true);
    h.idle();
    h.key(Key::M, Modifiers::NONE);
    h.book()
        .live
        .layer_command(
            "select.rect",
            json!({"x":150,"y":80,"width":120,"height":100}),
        )
        .unwrap();
    h.idle();
    let original = h.book().live.revision;
    h.click_command("Сдвинуть фрагмент · V");
    assert_eq!(h.studio.tools.tool, Tool::Move);
    assert_eq!(h.book().live.revision, original);
    h.command_rect("Перемещение · Фрагмент");
    let start = h.picture().min + vec2(188., 110.);
    let end = start + vec2(100., 0.);
    h.frame(vec![
        Event::PointerMoved(start),
        pointer(start, true),
        Event::PointerMoved(end),
        pointer(end, false),
    ]);
    assert_ne!(h.book().live.revision, original);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.book().live.revision, original);
    h.key(Key::M, Modifiers::NONE);
    h.idle();
    h.click_command("Преобразовать");
    assert!(h.page().transform.active());
    h.click_command("Отмена");
    h.key(Key::M, Modifiers::NONE);
    h.idle();
    h.click_command("Снять");
    assert!(h.book().live.document.selection.is_none());
    h.key(Key::V, Modifiers::NONE);
    h.idle();
    h.command_rect("Перемещение · Слой");
    h.key(Key::M, Modifiers::NONE);
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::B, Modifiers::NONE);
    h.idle();
    let click = h.picture().center();
    let rev = h.book().live.revision;
    h.click(click);
    assert_ne!(h.book().live.revision, rev);
}

#[test]
fn gallery_edit_and_duplicate_frame_have_direct_actions() {
    let mut h = Harness::new(96, 96, false);
    h.idle();
    h.click_command("Редактировать");
    h.ready();
    h.idle();
    assert!(h.editor.images.current().unwrap().editing);
    h.click_command("Анимация");
    let rev = h.book().live.preview();
    h.command_rect("1 / 1");
    let panel = timeline::panel(h.workspace_layout().canvas);
    h.click(panel.right_top() + vec2(-277., 25.));
    h.idle();
    assert_eq!(h.book().count(), 2);
    assert_eq!(h.book().live.preview().pixels, rev.pixels);
    h.command_rect("2 / 2");
    // Change only frame two, then duplicate frame one via its thumbnail.
    let point = h.picture().center();
    h.click(point);
    assert_ne!(h.book().live.preview().pixels, rev.pixels);
    let tile = panel.min + vec2(43., 86.);
    h.frame(vec![Event::PointerMoved(tile)]);
    for pressed in [true, false] {
        h.frame(vec![Event::PointerButton {
            pos: tile,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    h.idle();
    h.click_command("Дублировать кадр");
    h.command_rect("2 / 3");
    assert_eq!(h.book().live.preview().pixels, rev.pixels);
    h.key(Key::S, Modifiers::COMMAND);
    h.ready();
    assert!(
        h.editor.status.contains("b-transparent.png.pastrae"),
        "{}",
        h.editor.status
    );
}

#[test]
#[ignore = "requires a graphics device"]
fn gpu_image_context_and_compact_layout() {
    let mut render = image_renderer();
    let mut h = Harness::new(640, 440, true);
    h.idle();
    h.studio.tools.colors[0] = [1., 0., 0., 1.];
    h.begin_swatch(FRONT);
    let dest = pos2(480., 348.);
    h.frame(vec![Event::PointerMoved(dest)]);
    render(&mut h, "27-fast-drag", vec![]);
    h.frame(vec![pointer(dest, false)]);
    render(&mut h, "28-fast", vec![]);
    h.key(Key::Z, Modifiers::COMMAND);
    h.time += 0.6;
    h.key(Key::M, Modifiers::NONE);
    let start = pos2(391., 309.);
    let end = pos2(504., 421.);
    h.frame(vec![Event::PointerMoved(start), pointer(start, true)]);
    h.frame(vec![Event::PointerMoved(end)]);
    h.frame(vec![pointer(end, false)]);
    h.idle();
    assert!(h.book().live.document.selection.is_some());
    render(&mut h, "31-select-after", vec![]);
    h.key(Key::V, Modifiers::NONE);
    render(&mut h, "32-v-selected", vec![]);
    h.key(Key::D, Modifiers::COMMAND);
    render(&mut h, "34-v-whole", vec![]);
    h.key(Key::B, Modifiers::NONE);
    h.frame(vec![Event::PointerGone]);
    h.tab_to(layout::tool(h.workspace_layout().rail, 0).center());
    render(&mut h, "44-tab-move", vec![]);
    h.key(Key::Tab, Modifiers::NONE);
    render(&mut h, "44-tab-select", vec![]);
    h.click(layout::tool(h.workspace_layout().rail, 3).center());
    h.frame(vec![Event::PointerGone]);
    h.book()
        .live
        .layer_command("layer.layerMask.revealAll", json!({}))
        .unwrap();
    h.book().live.mask_target = true;
    render(&mut h, "46-mask-target", vec![]);
    h.book().live.mask_target = false;
    render(&mut h, "47-layer-target", vec![]);
    h.dims = [740, 510];
    h.idle();
    render(&mut h, "37-min", vec![]);
    h.key(Key::M, Modifiers::NONE);
    render(&mut h, "38-min-select", vec![]);
    h.key(Key::T, Modifiers::CTRL);
    render(&mut h, "39-min-transform", vec![]);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::B, Modifiers::NONE);
    h.page().animation.toggle();
    render(&mut h, "40-min-timeline", vec![]);
    h.dpi = 1.5;
    h.idle();
    render(&mut h, "40-zoom-timeline", vec![]);
    h.page().animation.toggle();
    render(&mut h, "41-min-zoom", vec![]);
    let main = layout::colors(h.workspace_layout().rail)[2].center();
    h.click(main);
    h.idle();
    render(&mut h, "52-min-zoom-color", vec![]);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::M, Modifiers::NONE);
    h.key(Key::A, Modifiers::COMMAND);
    h.idle();
    render(&mut h, "42-min-zoom-select", vec![]);
    h.key(Key::T, Modifiers::CTRL);
    render(&mut h, "42-min-zoom-transform", vec![]);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::D, Modifiers::COMMAND);
    h.key(Key::B, Modifiers::NONE);
    h.dims = [1280, 900];
    h.dpi = 1.;
    h.idle();
    h.frame(vec![Event::PointerMoved(pos2(85., 548.))]);
    h.time += 0.7;
    render(&mut h, "53-slider", vec![]);
    h.book().insert(true).unwrap();
    h.key(Key::S, Modifiers::COMMAND);
    h.ready();
    render(&mut h, "51-saved", vec![]);
    h.click(pos2(110., 846.));
    render(&mut h, "51-file-info", vec![]);
    h.key(Key::Escape, Modifiers::NONE);
    h.book().set_fps(18);
    fs::write(h.editor.root.join("b-transparent.png"), b"external change").unwrap();
    h.key(Key::S, Modifiers::COMMAND);
    h.ready();
    h.idle();
    render(&mut h, "56-error", vec![]);
}

#[test]
#[ignore = "requires a graphics device and rigged reference models"]
fn gpu_pose_detail_visibility_and_direct_manipulation() {
    let mut render = image_renderer();
    for (var, name) in [
        ("ASTRAE_IMAGE_QA_COMPLEX", "57-complex"),
        ("ASTRAE_IMAGE_QA_MODEL", "59-simple"),
    ] {
        let Some(path) = std::env::var_os(var) else {
            continue;
        };
        let mut h = Harness::new(700, 700, true);
        let asset = "models/actor.glb";
        fs::copy(path, h.editor.root.join(asset)).unwrap();
        image::RgbaImage::from_pixel(700, 700, image::Rgba([245, 245, 245, 255]))
            .save(h.editor.root.join("pose.png"))
            .unwrap();
        h.editor.open_image("pose.png".into(), true).unwrap();
        h.ready();
        h.idle();
        let pt = h.picture().center();
        h.editor.dragged_model = Some(asset.into());
        h.frame(vec![Event::PointerMoved(pt), pointer(pt, false)]);
        h.editor.dragged_model = None;
        h.wait_for_model();
        h.key(Key::P, Modifiers::NONE);
        h.idle();
        assert!(h.page().pose.posing);
        h.click_command("Стоя");
        h.wait_for_model();
        let before = h.book().live.revision;
        let (all, visible, head, hand) = h.pose_controls();
        assert!(all > 0, "{name} expected head descendants");
        assert_eq!(visible, 0);
        h.frame(vec![Event::PointerGone]);
        render(&mut h, &format!("{name}-rig"), vec![]);
        h.click_command("Детали · D");
        assert_eq!(h.pose_controls().1, all);
        h.click_command("Суставы");
        render(&mut h, &format!("{name}-details"), vec![]);
        assert!(h.ctx.text_edit_focused());
        if name == "57-complex" {
            h.command_rect("Грудь · 1");
            h.command_rect("Грудь · 2");
            h.command_rect("Грудь · 3");
        }
        h.frame(vec![Event::Text("ГОЛОВА".into())]);
        h.command_rect("Голова");
        h.click_command("Голова");
        assert!(h.page().pose.status_hint().contains("Кольцо"));
        h.key(Key::Escape, Modifiers::NONE);
        h.click_command("Суставы");
        h.frame(vec![Event::Text("нет такой кости".into())]);
        h.command_rect("Сустав не найден");
        h.key(Key::Escape, Modifiers::NONE);
        h.idle();
        assert!(!egui::Popup::is_any_open(&h.ctx));
        if name == "57-complex" {
            h.click_command("Суставы");
            h.frame(vec![Event::Text("CC_BASE_L_FOREARMTWIST01".into())]);
            h.command_rect("cc_base_l_forearmtwist01");
            h.key(Key::Enter, Modifiers::NONE);
            h.idle();
            assert!(!egui::Popup::is_any_open(&h.ctx));
            assert!(h.page().pose.status_hint().contains("Кольцо"));
            h.key(Key::Escape, Modifiers::NONE);
        }
        h.key(Key::D, Modifiers::NONE);
        h.idle();
        assert_eq!(h.pose_controls().1, 0);
        assert_eq!(h.book().live.revision, before);
        for (start, shift) in [(head, vec2(32., 9.)), (hand, vec2(32., -45.))] {
            let end = start + shift;
            h.drag_reference(start, end);
            assert_eq!(h.book().live.revision, before);
            h.frame(vec![pointer(end, false)]);
            h.wait_for_model();
            let changed = h.book().live.revision;
            assert_ne!(changed, before);
            h.key(Key::Z, Modifiers::CTRL);
            assert_eq!(h.book().live.revision, before);
            h.idle();
        }
        h.dims = [740, 510];
        h.dpi = 1.5;
        h.idle();
        render(&mut h, &format!("{name}-small"), vec![]);
    }
}

impl Harness {
    fn pose_controls(&mut self) -> (usize, usize, Pos2, Pos2) {
        let picture = self.picture();
        let doc = &self
            .editor
            .images
            .current()
            .unwrap()
            .book
            .as_ref()
            .unwrap()
            .live;
        self.studio.pages[&self.id()]
            .pose
            .test_controls(doc, picture)
    }

    fn focused_rect(&self) -> Option<Rect> {
        self.ctx
            .memory(|m| m.focused())
            .and_then(|id| self.ctx.read_response(id))
            .map(|r| r.rect)
    }

    #[track_caller]
    fn tab_to(&mut self, point: Pos2) {
        self.frame(vec![Event::PointerGone]);
        for _ in 0..65 {
            self.key(Key::Tab, Modifiers::NONE);
            self.idle();
            if self.focused_rect().is_some_and(|r| r.contains(point)) {
                return;
            }
        }
        panic!(
            "Tab could not reach {point:?} (last {:?})",
            self.focused_rect()
        );
    }
}

#[test]
fn tab_arrows_enter_and_escape_work_without_a_pointer() {
    let mut h = Harness::new(96, 64, true);
    h.idle();
    let rail = h.workspace_layout().rail;
    let first = layout::tool(rail, 0);
    let second = layout::tool(rail, 1);
    h.tab_to(first.center());
    assert_eq!(h.focused_rect(), Some(first));
    assert!(h.studio.tools.focus_hint.is_some());
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.idle();
    assert_eq!(h.focused_rect(), Some(second));
    h.key(Key::Enter, Modifiers::NONE);
    h.idle();
    assert_eq!(h.studio.tools.tool, Tool::Select(Select::Rectangle));
    h.key(Key::Tab, Modifiers::SHIFT);
    h.idle();
    assert_eq!(h.focused_rect(), Some(first));
    h.key(Key::Tab, Modifiers::NONE);
    assert_eq!(h.focused_rect(), Some(second));
    h.key(Key::B, Modifiers::NONE);
    let front = layout::colors(rail)[2];
    h.tab_to(front.center());
    h.key(Key::Enter, Modifiers::NONE);
    h.idle();
    assert!(h.studio.tools.modal());
    h.key(Key::Escape, Modifiers::NONE);
    h.idle();
    assert!(!h.studio.tools.modal());
    assert_eq!(h.focused_rect(), Some(front));
    h.key(Key::T, Modifiers::CTRL);
    h.idle();
    let apply = h.command_rect("Применить");
    assert!(h.focused_rect().is_some_and(|r| r.contains(apply.center())));
    h.key(Key::Tab, Modifiers::NONE);
    let cancel = h.command_rect("Отмена");
    assert!(
        h.focused_rect()
            .is_some_and(|r| r.contains(cancel.center()))
    );
    h.key(Key::Enter, Modifiers::NONE);
    h.idle();
    assert!(!h.page().transform.active());
    assert!(!h.book().dirty());
}

#[test]
fn both_brush_tracks_are_accessible_above_the_filmstrip() {
    let mut h = Harness::new(80, 60, true);
    h.idle();
    h.page().animation.toggle();
    for (dims, dpi) in [
        ([740, 510], 1.5),
        ([740, 510], 1.),
        ([1440, 880], 1.5),
        ([1440, 880], 1.),
    ] {
        h.dims = dims;
        h.dpi = dpi;
        h.idle();
        let mut canvas = h.workspace_layout().canvas;
        let film = timeline::panel(canvas);
        canvas.max.y = film.top() - 4.;
        let rail = h.studio.tools.rail_rect(canvas);
        assert!(canvas.contains_rect(rail));
        let inline = rail.width() > 60.;
        for i in 0..2 {
            let center = rail.center()
                + if inline {
                    vec2((i as f32 - 0.5) * rail.width() / 2., 8.)
                } else {
                    vec2(0., (i as f32 - 0.5) * rail.height() / 2. + 8.)
                };
            h.click(center);
            h.idle();
            let focused = h.focused_rect().unwrap();
            assert!(rail.contains_rect(focused));
            let size = h.studio.tools.size();
            let opacity = h.studio.tools.opacity;
            h.key(Key::ArrowDown, Modifiers::NONE);
            h.idle();
            assert_eq!(h.focused_rect(), Some(focused));
            if i == 0 {
                assert_eq!(h.studio.tools.size(), size - 1.);
                assert_eq!(h.studio.tools.opacity, opacity);
            } else {
                assert_eq!(h.studio.tools.size(), size);
                assert_eq!(h.studio.tools.opacity, opacity - 0.01);
            }
        }
        assert!(!h.book().dirty());
    }
}

#[test]
fn mask_thumbnail_changes_the_paint_target_even_with_layers_folded() {
    let mut h = Harness::new(96, 64, true);
    h.book()
        .live
        .layer_command("layer.layerMask.revealAll", json!({}))
        .unwrap();
    h.idle();
    h.click(pos2(1088., 316.));
    assert!(!h.book().live.mask_target);
    h.click(pos2(1123., 316.));
    h.idle();
    assert!(h.book().live.mask_target);
    h.click(pos2(1016., 115.));
    h.idle();
    assert!(h.studio.collapsed);
    h.command_rect("Маска · Исходное изображение");
    let before = h.book().live.revision;
    let sample = |h: &mut Harness| {
        let layer = h.book().live.active_layer().unwrap();
        (
            layer.surface().unwrap().rgba(48, 32),
            layer.mask.as_ref().unwrap().surface.rgba(48, 32),
        )
    };
    let source = sample(&mut h);
    let pt = h.picture().center();
    h.click(pt);
    h.idle();
    let after = sample(&mut h);
    assert_eq!(after.0, source.0);
    assert_ne!(after.1, source.1);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.book().live.revision, before);
    assert_eq!(sample(&mut h), source);
    h.click(pos2(1264., 115.));
    h.idle();
    h.click(pos2(1088., 316.));
    h.idle();
    assert!(!h.book().live.mask_target);
    let pt = h.picture().center();
    h.click(pt);
    let changed = sample(&mut h);
    assert_ne!(changed.0, source.0);
    assert_eq!(changed.1, source.1);
}

#[test]
fn palette_accepts_enter_and_invalid_input_stays_recoverable() {
    let mut h = Harness::new(96, 64, true);
    h.idle();
    let main = layout::colors(h.workspace_layout().rail)[2].center();
    h.click(main);
    h.idle();
    assert!(h.studio.tools.modal());
    h.key(Key::Enter, Modifiers::NONE);
    h.idle();
    assert!(!h.studio.tools.modal());
    h.click(main);
    h.idle();
    let field = h.command_rect("000000").center();
    h.click(field);
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Text("FFZ".into())]);
    h.key(Key::Enter, Modifiers::NONE);
    h.idle();
    assert!(h.studio.tools.modal());
    h.click(field);
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Text("FF0000".into())]);
    h.key(Key::Enter, Modifiers::NONE);
    h.idle();
    assert!(!h.studio.tools.modal());
    assert_eq!(h.studio.tools.colors[0], [1., 0., 0., 1.]);
    assert!(!h.book().dirty());
}

#[test]
fn recover_by_name_in_a_small_window_and_keep_later_edits_dirty() {
    use crate::editor::{CloseRequest, Dialog};
    use astrae_assets::images::companion;
    let mut h = Harness::new(48, 48, true);
    h.dims = [740, 510];
    h.dpi = 1.5;
    h.idle();
    let id = h.id();
    let path = h.editor.root.join("b-transparent.png");
    let original = fs::read(&path).unwrap();
    let first = h.book().live.preview();
    h.book().insert(true).unwrap();
    h.book().live.add_layer();
    let pt = h.workspace_layout().canvas.center();
    h.click(pt);
    assert_ne!(h.book().live.preview().pixels, first.pixels);
    fs::write(companion(&path), b"external copy").unwrap();
    h.editor
        .save_image(id, Some(CloseRequest::Exit(id)))
        .unwrap();
    h.ready();
    h.idle();
    assert!(
        matches!(&h.editor.dialog, Some(Dialog::ImageCopy(spec)) if spec.reason.contains("Слои изменены"))
    );
    h.command_rect("Вернуться к рисунку");
    h.frame(vec![Event::Text("b-transparent".into())]);
    h.click_command("Сохранить копию");
    assert!(matches!(&h.editor.dialog, Some(Dialog::ImageCopy(spec)) if spec.error.is_some()));
    assert_eq!(fs::read(&path).unwrap(), original);
    h.frame(vec![Event::Text("Вариант 2.PNG".into())]);
    let button = h.command_rect("Сохранить копию").center();
    h.click(button);
    assert!(h.editor.dialog.is_none());
    h.book().set_fps(24);
    h.ready();
    assert!(h.book().dirty());
    let copy = h.editor.root.join("Вариант 2.png");
    assert_eq!(
        h.editor.root.join(&h.editor.images.current().unwrap().path),
        copy
    );
    assert_eq!(
        image::open(&copy).unwrap().to_rgba8().into_raw(),
        first.pixels
    );
    let saved = Book::open(&copy).unwrap();
    assert_eq!((saved.fps(), saved.current(), saved.count()), (12, 1, 2));
    h.key(Key::S, Modifiers::COMMAND);
    h.ready();
    assert_eq!(Book::open(&copy).unwrap().fps(), 24);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read(companion(&path)).unwrap(), b"external copy");
}

#[test]
fn compact_tool_menus_keep_their_commands_reachable() {
    let mut h = Harness::new(160, 160, true);
    h.dims = [740, 510];
    h.dpi = 1.5;
    h.idle();
    h.key(Key::U, Modifiers::NONE);
    h.idle();
    h.click_command("К прозрачному");
    assert!(h.studio.tools.transparent);
    h.key(Key::W, Modifiers::NONE);
    h.idle();
    h.click_command("Новое");
    h.click_command("Пересечь");
    assert_eq!(h.studio.tools.combine, 3);
    h.click_command("…");
    h.click_command("Все слои");
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::A, Modifiers::COMMAND);
    h.idle();
    h.click_command("Снять");
    assert!(h.book().live.document.selection.is_none());
    h.key(Key::T, Modifiers::CTRL);
    h.idle();
    h.click_command("…");
    h.click_command("Повернуть вправо");
    h.click_command("Отмена");
    assert!(!h.page().transform.active());
}

#[test]
#[ignore = "requires a graphics device"]
fn gpu_image_small_menus_and_feedback() {
    let mut render = image_renderer();
    let mut h = Harness::new(640, 440, true);
    h.dims = [740, 510];
    h.dpi = 1.5;
    h.idle();
    h.click_command("Кисти · 24 px");
    render(&mut h, "60-compact-brushes", vec![]);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::U, Modifiers::NONE);
    h.idle();
    render(&mut h, "61-compact-gradient", vec![]);
    h.key(Key::W, Modifiers::NONE);
    h.idle();
    h.click_command("…");
    render(&mut h, "62-compact-wand", vec![]);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::T, Modifiers::CTRL);
    h.idle();
    h.click_command("…");
    render(&mut h, "63-compact-transform-menu", vec![]);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::B, Modifiers::NONE);
    h.book()
        .live
        .layer_command("layer.layerMask.revealAll", json!({}))
        .unwrap();
    h.book().live.mask_target = true;
    let fold = h.workspace_layout().canvas.right_top() + vec2(-16., 22.);
    h.click(fold);
    h.idle();
    render(&mut h, "64-compact-mask", vec![]);
    h.page().animation.toggle();
    h.idle();
    render(&mut h, "65-compact-layers-film", vec![]);
    h.page().animation.toggle();
    h.book().insert(true).unwrap();
    h.key(Key::S, Modifiers::COMMAND);
    h.ready();
    h.idle();
    render(&mut h, "66-compact-saved", vec![]);
    h.book().set_fps(18);
    fs::write(h.editor.root.join("b-transparent.png"), b"external change").unwrap();
    h.key(Key::S, Modifiers::COMMAND);
    h.ready();
    h.idle();
    render(&mut h, "67-compact-copy", vec![]);
}

#[test]
fn brush_and_mode_popups_return_to_their_trigger_after_escape() {
    let mut h = Harness::new(48, 48, true);
    h.idle();
    for name in ["Кисти · 24 px", "Редактирование"] {
        let at = h.command_rect(name).center();
        h.tab_to(at);
        let trigger = h.focused_rect();
        h.key(Key::Enter, Modifiers::NONE);
        h.idle();
        assert!(egui::Popup::is_any_open(&h.ctx), "menu {name}");
        h.key(Key::ArrowDown, Modifiers::NONE);
        h.idle();
        h.key(Key::Escape, Modifiers::NONE);
        h.idle();
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert_eq!(h.focused_rect(), trigger, "return to {name}");
    }
}

#[test]
fn viewing_svg_and_gif_never_advertises_editing() {
    let mut h = Harness::new(48, 48, false);
    fs::write(h.editor.root.join("view.svg"),r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><circle cx="5" cy="6" r="2"/></svg>"#).unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([51, 0, 0, 255]))
        .save(h.editor.root.join("view.gif"))
        .unwrap();
    for name in ["view.svg", "view.gif"] {
        h.editor.open_image(name.into(), false).unwrap();
        h.ready();
        h.idle();
        h.command_rect("Просмотр");
        let out = h.frame(vec![]);
        assert!(
            !out.shapes.iter().any(
                |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Редактировать")
            )
        );
    }
}

#[test]
fn every_saved_sample_is_visible_and_selectable_in_the_small_palette() {
    let mut h = Harness::new(48, 48, true);
    h.dims = [740, 510];
    h.dpi = 1.5;
    h.idle();
    let at = layout::colors(h.workspace_layout().rail)[2].center();
    for i in 0..13 {
        h.studio.tools.colors[0] = [0.1 + i as f32 * 0.05, 0.24, 0.7, 1.];
        h.click(at);
        h.idle();
        h.click_command("В образцы");
        h.click_command("Выбрать");
    }
    h.click(at);
    h.idle();
    let out = h.frame(vec![]);
    let mut samples = Vec::new();
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(740., 510.) / 1.5);
    // The palette paints the sample grid last, after its action row.
    for s in out.shapes.into_iter().rev() {
        if matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="В образцы") {
            break;
        }
        if let egui::Shape::Rect(r) = s.shape
            && (r.rect.size() - vec2(22., 22.)).length() < 0.1
        {
            assert!(s.clip_rect.intersect(viewport).contains_rect(r.rect));
            samples.push((r.rect, r.fill));
        }
    }
    assert_eq!(samples.len(), 21);
    for (rect, expected) in samples {
        h.click(rect.center());
        h.idle();
        h.click_command("Выбрать");
        assert_eq!(palette::color(h.studio.tools.colors[0]), expected);
        h.click(at);
        h.idle();
    }
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.studio.tools.modal());
}
