use super::*;
use egui::{Context, Key, Modifiers, PointerButton, Pos2, RawInput, ScrollArea, pos2, vec2};

struct Panel {
    ctx: Context,
    time: f64,
    value: f32,
    integer: String,
    enabled: bool,
    deferred: bool,
    modifiers: Modifiers,
    field: Rect,
    other: Rect,
    scroll: f32,
}

fn wheel_event(unit: MouseWheelUnit, amount: f32) -> Event {
    Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit,
        delta: vec2(0., amount),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

impl Panel {
    fn new() -> Self {
        let mut panel = Self {
            ctx: Context::default(),
            time: 0.,
            value: 0.5,
            integer: "0".into(),
            enabled: true,
            deferred: false,
            modifiers: Modifiers::NONE,
            field: Rect::NOTHING,
            other: Rect::NOTHING,
            scroll: 0.,
        };
        panel.frame(vec![]);
        panel.frame(vec![]);
        panel
    }

    fn frame(&mut self, events: Vec<Event>) -> bool {
        self.time += 1. / 60.;
        let mut changed = false;
        self.ctx
            .run_ui(
                RawInput {
                    time: Some(self.time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(360., 160.))),
                    events: std::iter::once(Event::ModifiersChanged(self.modifiers))
                        .chain(events)
                        .collect(),
                    ..Default::default()
                },
                |ui| {
                    let panel = ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(130.)
                        .show(ui, |ui| {
                            ui.add_enabled_ui(self.enabled, |ui| {
                                let r = ui.add_sized(
                                    [100., 30.],
                                    value_with_mode(
                                        &mut self.value,
                                        0.0..=1.,
                                        0.05,
                                        self.deferred,
                                        |v| v.fixed_decimals(2),
                                    ),
                                );
                                changed |= r.changed();
                                self.field = r.rect;
                                let edit = ui.add_sized(
                                    [150., 30.],
                                    TextEdit::singleline(&mut self.integer),
                                );
                                self.other = edit.rect;
                                let r = draft(
                                    ui,
                                    edit.rect,
                                    edit,
                                    &mut self.integer,
                                    DraftNumber::Integer,
                                );
                                changed |= r.changed();
                            });
                            ui.allocate_space(vec2(300., 600.));
                        });
                    self.scroll = panel.state.clamped_offset().y;
                },
            )
            .drop_without_applying_deltas();
        changed
    }

    fn click(&mut self, at: Pos2) {
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![button(at, true)]);
        self.frame(vec![button(at, false)]);
        self.frame(vec![]);
    }

    fn enter(&mut self) {
        self.key(Key::Enter);
    }

    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
    }
}

#[test]
fn wheel_over_number_consumes_the_notch_and_scroll_tail_only() {
    let mut panel = Panel::new();
    panel.frame(vec![Event::PointerMoved(panel.field.center())]);
    assert!(panel.frame(vec![wheel_event(MouseWheelUnit::Line, -1.)]));
    assert_eq!(panel.value, 0.45);
    panel.frame(vec![Event::PointerMoved(pos2(210., 60.))]);
    for _ in 0..24 {
        panel.frame(vec![]);
    }
    assert_eq!(panel.scroll, 0.);
    assert_eq!(panel.value, 0.45);
    panel.frame(vec![wheel_event(MouseWheelUnit::Line, -1.)]);
    assert!(panel.scroll > 0.);
    assert_eq!(panel.value, 0.45);
}

#[test]
fn horizontal_drag_ignores_vertical_motion_and_keeps_working_outside() {
    let mut panel = Panel::new();
    let start = panel.field.right_center() - vec2(2., 0.);
    panel.frame(vec![Event::PointerMoved(start)]);
    panel.frame(vec![button(start, true)]);
    panel.frame(vec![Event::PointerMoved(start + vec2(0., 30.))]);
    assert_eq!(panel.value, 0.5);
    assert!(panel.frame(vec![Event::PointerMoved(start + vec2(6., 30.))]));
    assert_eq!(panel.value, 0.8);
    panel.frame(vec![Event::PointerMoved(start + vec2(90., 0.))]);
    assert_eq!(panel.value, 1.);
    let end = start - vec2(5., 0.);
    panel.frame(vec![Event::PointerMoved(end)]);
    panel.frame(vec![button(end, false)]);
    assert_eq!(panel.value, 0.25);
}

#[test]
fn changing_precision_mid_drag_only_affects_future_motion() {
    let mut panel = Panel::new();
    let at = panel.field.center();
    panel.frame(vec![Event::PointerMoved(at)]);
    panel.frame(vec![button(at, true)]);
    panel.frame(vec![Event::PointerMoved(at + vec2(6., 8.))]);
    assert_eq!(panel.value, 0.8);
    panel.modifiers = Modifiers::SHIFT;
    panel.frame(vec![]);
    assert_eq!(panel.value, 0.8);
    panel.frame(vec![Event::PointerMoved(at + vec2(16., 0.))]);
    assert_eq!(panel.value, 0.85);
    panel.modifiers = Modifiers::NONE;
    panel.frame(vec![Event::PointerMoved(at + vec2(15., 0.))]);
    assert_eq!(panel.value, 0.8);
}

#[test]
fn arrow_keys_step_from_the_visible_input_in_both_edit_modes() {
    let mut panel = Panel::new();
    panel.deferred = true;
    panel.click(panel.field.center());
    panel.frame(vec![Event::Text("0,75".into())]);
    panel.key(Key::ArrowDown);
    panel.enter();
    assert_eq!(panel.value, 0.7);
    panel.click(panel.other.center());
    panel.frame(vec![Event::Text("-10".into())]);
    panel.key(Key::ArrowUp);
    assert_eq!(panel.integer, "-9");
    panel.key(Key::ArrowDown);
    assert_eq!(panel.integer, "-10");
}

#[test]
fn small_integer_ranges_keep_fine_drag_and_whole_wheel_steps() {
    let ctx = Context::default();
    let mut count = 2_u32;
    let mut frame = |events| {
        let mut at = Pos2::ZERO;
        ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                at = ui.add(value(&mut count, 1..=5, 0.25, |v| v)).rect.center();
            },
        )
        .drop_without_applying_deltas();
        (count, at)
    };
    let (_, at) = frame(vec![]);
    frame(vec![Event::PointerMoved(at)]);
    assert_eq!(frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]).0, 3);
    frame(vec![button(at, true)]);
    let end = at + vec2(8., 10.);
    assert_eq!(frame(vec![Event::PointerMoved(end)]).0, 5);
    frame(vec![button(end, false)]);
    frame(vec![Event::PointerMoved(at)]);
    assert_eq!(frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]).0, 5);
    assert_eq!(frame(vec![wheel_event(MouseWheelUnit::Line, -1.)]).0, 4);
    assert_eq!(frame(vec![wheel_event(MouseWheelUnit::Line, -9.)]).0, 1);
    for pressed in [true, false] {
        frame(vec![button(at, pressed)]);
    }
    frame(vec![]);
    let arrow = |key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(frame(vec![arrow(Key::ArrowDown)]).0, 1);
    assert_eq!(frame(vec![arrow(Key::ArrowUp)]).0, 2);
}

#[test]
fn keyboard_replaces_the_number_and_wheel_edits_survive_enter() {
    let mut panel = Panel::new();
    panel.click(panel.field.center());
    panel.frame(vec![Event::Text("0,75".into())]);
    assert_eq!(panel.value, 0.75);
    panel.frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]);
    panel.enter();
    assert_eq!(panel.value, 0.8);
    panel.click(panel.field.center());
    panel.frame(vec![Event::Paste("NaN".into())]);
    panel.enter();
    assert_eq!(panel.value, 0.8);
}

#[test]
fn wheel_uses_the_visible_value_before_keyboard_commit() {
    let mut panel = Panel::new();
    panel.deferred = true;
    panel.click(panel.field.center());
    panel.frame(vec![Event::Text("0,75".into())]);
    assert_eq!(panel.value, 0.5);
    panel.frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]);
    panel.enter();
    assert_eq!(panel.value, 0.8);
}

#[test]
fn disabled_fields_and_incomplete_drafts_are_preserved() {
    let mut panel = Panel::new();
    panel.enabled = false;
    panel.frame(vec![Event::PointerMoved(panel.field.center())]);
    assert!(!panel.frame(vec![wheel_event(MouseWheelUnit::Line, 2.)]));
    assert_eq!(panel.value, 0.5);
    panel.enabled = true;
    panel.integer = "-".into();
    panel.frame(vec![Event::PointerMoved(panel.other.center())]);
    panel.frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]);
    assert_eq!(panel.integer, "-");
}

#[test]
fn integer_draft_keeps_all_64_bits_and_accumulates_trackpad_input() {
    let mut panel = Panel::new();
    panel.integer = (i64::MAX - 1).to_string();
    panel.frame(vec![Event::PointerMoved(panel.other.center())]);
    for _ in 0..2 {
        assert!(!panel.frame(vec![wheel_event(MouseWheelUnit::Point, 10.)]));
    }
    assert!(panel.frame(vec![wheel_event(MouseWheelUnit::Point, 10.)]));
    assert_eq!(panel.integer, i64::MAX.to_string());
    assert!(!panel.frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]));
    assert_eq!(panel.integer, i64::MAX.to_string());
    panel.frame(vec![wheel_event(MouseWheelUnit::Line, -2.)]);
    assert_eq!(panel.integer, (i64::MAX - 2).to_string());
}

#[test]
fn mixed_axes_keep_disabled_and_untouched_values() {
    use crate::components::fields::{Vector3Field, Vector3Style};
    let ctx = Context::default();
    let rows = [[1., 2., 3.], [4., 2., 6.]];
    let frame = |events| {
        let mut values = [None; 3];
        let mut out = ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                values = Vector3Field::new("Позиция", &rows, 0.25)
                    .style(Vector3Style::Transform)
                    .enabled([true, true, false])
                    .show(ui)
                    .values;
            },
        );
        out.textures_delta.clear();
        (out, values)
    };
    let (out, _) = frame(vec![]);
    let mixed: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            egui::Shape::Text(t) if t.galley.text() == "—" => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            _ => None,
        })
        .collect();
    assert_eq!(mixed.len(), 2);
    frame(vec![Event::PointerMoved(mixed[0])]);
    assert_eq!(
        frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]).1,
        [Some(1.25), None, None]
    );
    frame(vec![Event::PointerMoved(mixed[1])]);
    assert_eq!(
        frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]).1,
        [None; 3]
    );
}

#[test]
fn focused_draft_accepts_wheel_and_saturates_on_horizontal_drag() {
    let mut panel = Panel::new();
    let at = panel.other.center();
    panel.click(at);
    panel.frame(vec![Event::Text("-6".into())]);
    assert_eq!(panel.integer, "-6");
    panel.frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]);
    assert_eq!(panel.integer, "-5");
    panel.enter();
    panel.integer = (i64::MIN + 1).to_string();
    panel.frame(vec![]);
    panel.frame(vec![button(at, true)]);
    let left = at - vec2(24., 0.);
    panel.frame(vec![Event::PointerMoved(left)]);
    panel.frame(vec![button(left, false)]);
    assert_eq!(panel.integer, i64::MIN.to_string());
}

#[test]
fn inspector_rgb_wheel_preserves_untouched_linear_channels() {
    use egui::ecolor::{gamma_u8_from_linear_f32, linear_f32_from_gamma_u8};
    let ctx = Context::default();
    let original = [0.12345, 0.67891, 0.31415];
    let mut rgb = original;
    let mut frame = |events| {
        ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 420.))),
                events,
                ..Default::default()
            },
            |ui| {
                crate::components::color::edit_color(ui, &mut rgb);
            },
        )
        .drop_without_applying_deltas();
        rgb
    };
    let button_pos = pos2(12., 8.);
    frame(vec![]);
    frame(vec![Event::PointerMoved(button_pos)]);
    for pressed in [true, false] {
        frame(vec![button(button_pos, pressed)]);
    }
    for _ in 0..4 {
        assert_eq!(frame(vec![]), original);
    }
    frame(vec![Event::PointerMoved(pos2(42., 64.))]);
    let next = frame(vec![wheel_event(MouseWheelUnit::Line, 1.)]);
    assert_eq!(
        next[0],
        linear_f32_from_gamma_u8(gamma_u8_from_linear_f32(original[0]) + 1)
    );
    assert_eq!(next[1..], original[1..]);
}
