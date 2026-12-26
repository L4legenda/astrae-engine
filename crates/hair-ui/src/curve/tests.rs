use super::*;
use astrae_assets::authoring::hair::Parameter;
use egui::{Context, Event, Modifiers, RawInput};

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn paint(
    ctx: &Context,
    value: &mut Value,
    time: &mut f64,
    events: Vec<Event>,
) -> (Plot, Option<Pos2>) {
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(240., 700.))),
        events,
        time: Some(*time),
        ..Default::default()
    };
    *time += 0.03;
    let mut origin = Pos2::ZERO;
    let mut frame = ctx.run_ui(raw, |ui| {
        ui.set_width(208.);
        origin = ui.cursor().min;
        show(ui, value, &[0., 0.26, 0.6, 1.], "°", None);
        assert!(ui.min_rect().width() < 209., "{:?}", ui.min_rect());
    });
    let remove = frame.shapes.iter().find_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == "Удалить" => {
            Some(t.visual_bounding_rect().center())
        }
        _ => None,
    });
    frame.textures_delta.clear();
    (
        Plot::new(Rect::from_min_size(origin, vec2(208., 164.)), value, None),
        remove,
    )
}

#[test]
fn narrow_curve_supports_double_click_drag_tangents_and_delete() {
    let ctx = Context::default();
    let mut now = 0.;
    let mut value = Parameter::Angle.initial();
    let (plot, _) = paint(&ctx, &mut value, &mut now, vec![]);
    let point = plot.pos(0.45, 12.);
    for _ in 0..2 {
        paint(
            &ctx,
            &mut value,
            &mut now,
            vec![Event::PointerMoved(point), button(point, true)],
        );
        paint(&ctx, &mut value, &mut now, vec![button(point, false)]);
    }
    assert_eq!(value.keys.len(), 3);
    assert!(value.keys[1].x.abs_diff(450) <= 1);
    assert!(value.keys[1].y.abs_diff(375) <= 1);
    now += 1.;
    let to = plot.pos(0.58, 17.);
    paint(&ctx, &mut value, &mut now, vec![button(point, true)]);
    paint(&ctx, &mut value, &mut now, vec![Event::PointerMoved(to)]);
    paint(&ctx, &mut value, &mut now, vec![button(to, false)]);
    assert!(value.keys[1].x.abs_diff(580) <= 1);
    assert!(value.keys[1].y.abs_diff(531) <= 1);
    let (_, handle) = plot.handles(value.keys[1]).last().unwrap();
    let to = plot.key(value.keys[1]) + vec2(30., 22.);
    paint(
        &ctx,
        &mut value,
        &mut now,
        vec![Event::PointerMoved(handle), button(handle, true)],
    );
    paint(&ctx, &mut value, &mut now, vec![Event::PointerMoved(to)]);
    let (_, remove) = paint(&ctx, &mut value, &mut now, vec![button(to, false)]);
    assert!(value.keys[1].outgoing < -25);
    assert_eq!(value.keys[1].incoming, value.keys[1].outgoing);
    let remove = remove.unwrap();
    paint(
        &ctx,
        &mut value,
        &mut now,
        vec![Event::PointerMoved(remove), button(remove, true)],
    );
    paint(&ctx, &mut value, &mut now, vec![button(remove, false)]);
    assert_eq!(value.keys.len(), 2);
}

#[test]
fn split_handles_endpoints_and_exact_units_obey_limits() {
    let mut value = Parameter::Angle.initial();
    let mut state = State::default();
    let plot = Plot::new(
        Rect::from_min_size(Pos2::ZERO, vec2(300., 160.)),
        &value,
        None,
    );
    insert(&mut value, &mut state, 450, None);
    let before = value.keys[1].incoming;
    value.keys[1].split = true;
    state.drag = Some(Part::Slope { incoming: false });
    drag(&plot, &mut value, &state, plot.pos(0.45, 0.));
    assert_eq!(value.keys[1].incoming, before);
    assert_eq!(value.keys[1].outgoing, -Key::MAX_ANGLE);
    state.drag = Some(Part::Knot(1));
    drag(&plot, &mut value, &state, plot.pos(1.2, 40.));
    assert_eq!((value.keys[1].x, value.keys[1].y), (999, 1000));
    state.drag = Some(Part::Knot(0));
    drag(&plot, &mut value, &state, plot.pos(0.8, -10.));
    assert_eq!((value.keys[0].x, value.keys[0].y), (0, 0));
}
