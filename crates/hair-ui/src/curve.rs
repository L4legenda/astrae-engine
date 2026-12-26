use astrae_assets::authoring::hair::{Key, Value};
use egui::{
    Align2, Button, Color32, CursorIcon, DragValue, FontId, PointerButton, Pos2, Rect, Sense,
    Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};

#[derive(Clone, Copy)]
enum Part {
    Knot(usize),
    Slope { incoming: bool },
}

#[derive(Default, Clone)]
struct State {
    selected: usize,
    drag: Option<Part>,
}

struct Plot {
    frame: Rect,
    bounds: Rect,
    strength: f32,
    maximum: f32,
}

impl Plot {
    fn new(rect: Rect, value: &Value, reference: Option<&Value>) -> Self {
        // Display a normalized percentage if strength is zero so the curve
        // can still be edited before turning the response back on.
        let strength = if value.value == 0 {
            100.
        } else {
            value.value as f32
        };
        let maximum = strength.max(reference.map_or(0., |v| v.value as f32));
        Self {
            frame: rect,
            bounds: Rect::from_min_max(rect.min + vec2(45., 14.), rect.max - vec2(14., 26.)),
            strength,
            maximum,
        }
    }

    fn pos(&self, x: f32, y: f32) -> Pos2 {
        pos2(
            self.bounds.left() + x * self.bounds.width(),
            self.bounds.bottom() - y * self.bounds.height() / self.maximum,
        )
    }

    fn key(&self, k: Key) -> Pos2 {
        self.pos(k.x as f32 / 1000., k.y as f32 * self.strength / 1000.)
    }

    fn normalized(&self, pos: Pos2) -> (f32, f32) {
        (
            (pos.x - self.bounds.left()) / self.bounds.width(),
            (self.bounds.bottom() - pos.y) / self.bounds.height() * self.maximum / self.strength,
        )
    }

    fn handles(&self, k: Key) -> impl Iterator<Item = (bool, Pos2)> {
        let center = self.key(k);
        [(true, k.incoming), (false, k.outgoing)]
            .into_iter()
            .filter_map(move |(incoming, angle)| {
                if (incoming && k.x == 0) || (!incoming && k.x == 1000) {
                    return None;
                }
                let direction = if incoming { -1. } else { 1. };
                let dy = -(angle as f32).to_radians().tan() * self.bounds.height() * self.strength
                    / self.maximum;
                let ray = vec2(self.bounds.width(), dy).normalized() * direction;
                let limit = |v: f32, min: f32, max: f32| if v < 0. { min / -v } else { max / v };
                let area = self.bounds.expand(9.);
                let distance = 40f32
                    .min(limit(
                        ray.x,
                        center.x - area.left(),
                        area.right() - center.x,
                    ))
                    .min(limit(
                        ray.y,
                        center.y - area.top(),
                        area.bottom() - center.y,
                    ));
                Some((incoming, center + distance * ray))
            })
    }

    fn hit(&self, value: &Value, selected: usize, pos: Pos2) -> Option<Part> {
        let knots = value
            .keys
            .iter()
            .enumerate()
            .map(|(i, &k)| (Part::Knot(i), self.key(k)));
        let handles = self
            .handles(value.keys[selected])
            .map(|(incoming, p)| (Part::Slope { incoming }, p));
        knots
            .chain(handles)
            .map(|(part, p)| (part, p.distance_sq(pos)))
            .filter(|(_, d)| *d < 81.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|p| p.0)
    }
}

fn permille(x: f32) -> u16 {
    (x.clamp(0., 1.) * 1000.).round() as u16
}

fn angle(slope: f32) -> i16 {
    (slope.atan().to_degrees().round() as i16).clamp(-Key::MAX_ANGLE, Key::MAX_ANGLE)
}

fn insert(value: &mut Value, state: &mut State, x: u16, y: Option<u16>) {
    if value.keys.len() >= Value::MAX_KEYS || x == 0 || x >= 1000 {
        return;
    }
    let i = value.keys.partition_point(|k| k.x < x);
    if value.keys[i].x == x {
        state.selected = i;
        return;
    }
    let t = x as f32 / 1000.;
    let slope = (value.factor(t + 0.0005) - value.factor(t - 0.0005)) * 1000.;
    let y = y.unwrap_or_else(|| permille(value.factor(t)));
    value.keys.insert(i, Key::new(x, y, angle(slope)));
    state.selected = i;
}

fn x_limits(keys: &[Key], i: usize) -> (u16, u16) {
    if i == 0 || i + 1 == keys.len() {
        (keys[i].x, keys[i].x)
    } else {
        (keys[i - 1].x + 1, keys[i + 1].x - 1)
    }
}

fn drag(plot: &Plot, value: &mut Value, state: &State, pos: Pos2) {
    let (x, y) = plot.normalized(pos);
    match state.drag {
        Some(Part::Knot(i)) if i < value.keys.len() => {
            let (a, b) = x_limits(&value.keys, i);
            let k = &mut value.keys[i];
            k.x = permille(x).clamp(a, b);
            k.y = permille(y);
        }
        Some(Part::Slope { incoming }) => {
            let k = &mut value.keys[state.selected];
            let dir = if incoming { -1. } else { 1. };
            let dx = ((x - k.x as f32 / 1000.) * dir).max(0.001);
            let tilt = angle((y - k.y as f32 / 1000.) * dir / dx);
            if incoming || !k.split {
                k.incoming = tilt
            }
            if !incoming || !k.split {
                k.outgoing = tilt
            }
        }
        _ => {}
    }
}

fn draw(
    ui: &Ui,
    plot: &Plot,
    value: &Value,
    points: &[f32],
    suffix: &str,
    reference: Option<&Value>,
    selected: usize,
) {
    let rect = plot.frame;
    let p = ui.painter_at(rect);
    let visuals = ui.visuals();
    let label = visuals.text_color();
    let line = visuals.hyperlink_color;
    let grid = visuals.widgets.noninteractive.bg_stroke;
    let accent = visuals.warn_fg_color;
    let samples = if visuals.dark_mode {
        Color32::from_rgb(101, 222, 161)
    } else {
        Color32::from_rgb(0, 125, 81)
    };
    let bg = visuals.extreme_bg_color;
    p.rect(rect, 4., bg, grid, StrokeKind::Inside);
    let bounds = plot.bounds;
    let font = FontId::proportional(11.);
    for i in 0..=4 {
        let t = i as f32 / 4.;
        let y = t * plot.maximum;
        p.line_segment([plot.pos(t, 0.), plot.pos(t, plot.maximum)], grid);
        p.line_segment([plot.pos(0., y), plot.pos(1., y)], grid);
        if i % 2 == 0 {
            let number = if y.fract() == 0. {
                format!("{y:.0}")
            } else {
                format!("{y:.1}")
            };
            p.text(
                plot.pos(0., y) - vec2(9., 0.),
                Align2::RIGHT_CENTER,
                format!("{number}{}", suffix.trim()),
                font.clone(),
                label,
            );
        }
    }
    p.text(
        bounds.left_bottom() + vec2(0., 8.),
        Align2::LEFT_TOP,
        "Основание",
        font.clone(),
        label,
    );
    p.text(
        bounds.right_bottom() + vec2(0., 8.),
        Align2::RIGHT_TOP,
        "Кончик",
        font,
        label,
    );
    let path = |v: &Value, scale: f32| {
        let steps = bounds.width().ceil() as usize;
        (0..=steps)
            .map(|i| {
                let x = i as f32 / steps as f32;
                plot.pos(x, v.factor(x) * scale)
            })
            .collect::<Vec<_>>()
    };
    if let Some(reference) = reference {
        p.extend(Shape::dashed_line(
            &path(reference, reference.value as f32),
            Stroke::new(1.5, label.gamma_multiply(0.7)),
            5.,
            4.,
        ));
    }
    p.add(Shape::line(
        path(value, plot.strength),
        Stroke::new(2., line),
    ));
    let current = value.keys[selected];
    for (_, pos) in plot.handles(current) {
        p.line_segment([plot.key(current), pos], Stroke::new(1.3, accent));
        p.circle(pos, 3.5, accent, Stroke::new(1., bg));
    }
    for (i, &k) in value.keys.iter().enumerate() {
        let color = if i == selected { accent } else { line };
        let side = if i == selected { 13. } else { 11. };
        p.rect(
            Rect::from_center_size(plot.key(k), vec2(side, side)),
            1.,
            bg,
            Stroke::new(2., color),
            StrokeKind::Inside,
        );
    }
    for &x in points {
        p.circle(
            plot.pos(x, value.factor(x) * plot.strength),
            3.,
            samples,
            Stroke::new(0.8, bg),
        );
    }
}

fn fields(ui: &mut Ui, value: &mut Value, state: &mut State, suffix: &str, scale: f32) {
    let count = value.keys.len();
    let mut remove = false;
    let mut add = false;
    ui.horizontal_wrapped(|ui| {
        ui.label("Точка");
        let mut number = state.selected + 1;
        if ui
            .add(
                DragValue::new(&mut number)
                    .speed(0.1)
                    .range(1..=count)
                    .suffix(format!(" / {count}")),
            )
            .changed()
        {
            state.selected = number - 1;
        }
        add = ui
            .add_enabled(count < Value::MAX_KEYS, Button::new("+"))
            .on_hover_text("Добавить точку на кривой")
            .clicked();
        remove = ui
            .add_enabled(
                state.selected > 0 && state.selected + 1 < count,
                Button::new("Удалить"),
            )
            .clicked();
    });
    if remove {
        value.keys.remove(state.selected);
        state.selected -= 1;
    } else if add && let Some(pair) = value.keys.windows(2).max_by_key(|p| p[1].x - p[0].x) {
        insert(value, state, pair[0].x.midpoint(pair[1].x), None);
    }
    let (a, b) = x_limits(&value.keys, state.selected);
    let k = &mut value.keys[state.selected];
    ui.horizontal_wrapped(|ui| {
        ui.label("Длина");
        let mut x = k.x as f32 / 10.;
        if ui
            .add_enabled(
                a != b,
                DragValue::new(&mut x)
                    .range(a as f32 / 10. ..=b as f32 / 10.)
                    .speed(0.1)
                    .suffix(" %"),
            )
            .changed()
        {
            k.x = permille(x / 100.).clamp(a, b);
        }
        ui.label("Значение")
            .on_hover_text("Значение параметра в выбранной точке");
        let mut y = k.y as f32 * scale / 1000.;
        if ui
            .add(
                DragValue::new(&mut y)
                    .range(0. ..=scale)
                    .speed(scale / 1000.)
                    .max_decimals(2)
                    .suffix(suffix),
            )
            .changed()
        {
            k.y = permille(y / scale)
        }
    });
    let middle = k.x > 0 && k.x < 1000;
    if middle && ui.checkbox(&mut k.split, "Раздельные наклоны").changed() && !k.split
    {
        k.outgoing = k.incoming;
    }
    let tilt = |ui: &mut Ui, v: &mut i16| {
        ui.add(
            DragValue::new(v)
                .range(-Key::MAX_ANGLE..=Key::MAX_ANGLE)
                .suffix("°"),
        )
        .changed()
    };
    ui.horizontal_wrapped(|ui| {
        if middle && k.split {
            ui.label("Слева");
            tilt(ui, &mut k.incoming);
            ui.label("Справа");
            tilt(ui, &mut k.outgoing);
        } else {
            ui.label("Наклон");
            let mut v = if k.x == 0 { k.outgoing } else { k.incoming };
            if tilt(ui, &mut v) {
                k.incoming = v;
                k.outgoing = v;
            }
        }
        if ui
            .small_button("0°")
            .on_hover_text("Выровнять касательную")
            .clicked()
        {
            k.incoming = 0;
            k.outgoing = 0;
        }
    });
}

pub(super) fn show(
    ui: &mut Ui,
    value: &mut Value,
    points: &[f32],
    suffix: &str,
    reference: Option<&Value>,
) {
    if value.keys.len() < 2 {
        return;
    }
    let id = ui.scope_id().with("knots");
    let mut state = ui.data(|d| d.get_temp::<State>(id)).unwrap_or_default();
    state.selected = state.selected.min(value.keys.len() - 1);
    let (suffix, reference) = if value.value > 0 {
        (suffix, reference)
    } else {
        (" %", None)
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width().max(132.), 164.),
        Sense::click_and_drag(),
    );
    let plot = Plot::new(rect, value, reference);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Group, ui.is_enabled(), "Кривая по длине пряди")
    });
    if response.drag_started_by(PointerButton::Primary) {
        state.drag = ui
            .input(|i| i.pointer.press_origin())
            .and_then(|p| plot.hit(value, state.selected, p));
        if let Some(Part::Knot(i)) = state.drag {
            state.selected = i
        }
    }
    if (response.dragged_by(PointerButton::Primary) || response.drag_stopped())
        && let Some(p) = response.interact_pointer_pos()
    {
        drag(&plot, value, &state, p);
    }
    if response.drag_stopped() {
        state.drag = None
    }
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        match plot.hit(value, state.selected, p) {
            Some(Part::Knot(i)) => state.selected = i,
            None if response.double_clicked() && plot.bounds.contains(p) => {
                let (x, y) = plot.normalized(p);
                insert(value, &mut state, permille(x), Some(permille(y)))
            }
            _ => {}
        }
    }
    if let Some(p) = response.hover_pos() {
        let hit = plot.hit(value, state.selected, p);
        let (x, _) = plot.normalized(p);
        let x = x.clamp(0., 1.);
        response
            .on_hover_cursor(if hit.is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Crosshair
            })
            .on_hover_text_at_pointer(format!(
                "{:.1} %  ·  {:.1}{suffix}",
                100. * x,
                plot.strength * value.factor(x)
            ));
    }
    draw(ui, &plot, value, points, suffix, reference, state.selected);
    ui.label(
        egui::RichText::new("Двойной щелчок добавляет точку. Зелёные метки показывают кости.")
            .size(11.)
            .weak(),
    );
    if reference.is_some() {
        ui.small("Пунктир показывает значения инспектора.");
    }
    if value.value == 0 {
        ui.small("Сила равна нулю. Показана форма в процентах.");
    }
    fields(ui, value, &mut state, suffix, plot.strength);
    ui.data_mut(|d| d.insert_temp(id, state));
}

#[cfg(test)]
mod tests;
