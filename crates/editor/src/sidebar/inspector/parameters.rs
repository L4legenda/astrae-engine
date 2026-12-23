//! Scene-defined numeric settings and gradients.
use super::*;
use astrae_assets::model::ColorGradient;
use serde::Deserialize;

pub(super) enum Edit {
    Number(String, String, f32),
    Gradient(String, ColorGradient),
}

impl Edit {
    pub(super) fn apply(self, source: &mut astrae_assets::authoring::native::Source) {
        match self {
            Self::Number(group, key, value) => source.set_number(&group, &key, value),
            Self::Gradient(group, value) => source.set_gradient(&group, value),
        }
    }
}

#[derive(Deserialize)]
struct Panel<'a> {
    title: &'a str,
    setting: &'a str,
    gradient: Option<ColorGradient>,
    #[serde(borrow)]
    fields: Vec<Field<'a>>,
}

#[derive(Deserialize)]
struct Field<'a> {
    label: &'a str,
    target: &'a str,
    min: f32,
    max: f32,
    default: f32,
    step: f32,
}

pub(super) fn show(
    ui: &mut Ui,
    doc: &Document,
    node: &mut Node,
    query: &str,
    edits: &mut Vec<Edit>,
) -> bool {
    let Some(source) = &doc.native else {
        return false;
    };
    let Some(panel) = source
        .inspector(node.id)
        .and_then(|v| Panel::deserialize(v).ok())
    else {
        return false;
    };
    let Some(settings) = source.setting(panel.setting) else {
        return false;
    };
    let mut keywords = panel
        .fields
        .iter()
        .map(|f| f.label.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    if panel.gradient.is_some() {
        keywords.push_str(" цвет градиент центр середина край переход gradient color");
    }
    section(ui, panel.title, &keywords, query, true, |ui| {
        for field in panel.fields {
            let scale = transform::scale(node);
            let old = if field.target == "scale_xz" {
                scale.x.abs()
            } else if let Some(value) = settings[field.target].as_f64() {
                value as f32
            } else {
                continue;
            };
            if ![field.min, field.max, field.step, field.default, old]
                .iter()
                .all(|v| v.is_finite())
                || field.min >= field.max
                || field.step <= 0.
            {
                continue;
            }
            let mut value = old;
            number(
                ui,
                field.label,
                &mut value,
                field.default,
                field.step,
                field.min..=field.max,
            );
            if value != old {
                if field.target == "scale_xz" {
                    transform::write_scale(
                        node,
                        Vec3::new(value.copysign(scale.x), scale.y, value.copysign(scale.z)),
                    );
                } else {
                    edits.push(Edit::Number(
                        panel.setting.into(),
                        field.target.into(),
                        value,
                    ));
                }
            }
        }
        if let Some(default) = panel.gradient
            && let Some(old) = source.gradient(node.id)
        {
            let mut value = old;
            gradient(ui, &mut value, default);
            if value != old {
                edits.push(Edit::Gradient(panel.setting.into(), value));
            }
        }
    })
}

fn gradient(ui: &mut Ui, value: &mut ColorGradient, initial: ColorGradient) {
    ui.add_space(4.);
    ui.label("Градиент цвета");
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 22.),
        egui::Sense::click_and_drag(),
    );
    let response = response
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        .on_hover_text("Перетащите маркер, чтобы сместить переход между цветами");
    if (response.dragged() || response.clicked())
        && let Some(p) = response.interact_pointer_pos()
    {
        value.midpoint = ((p.x - rect.left()) / rect.width()).clamp(0.05, 0.95);
    }
    let mut strip = egui::Mesh::default();
    for i in 0..=64 {
        let t = i as f32 / 64.;
        let [r, g, b] = value.sample(t).map(egui::ecolor::gamma_u8_from_linear_f32);
        let c = egui::Color32::from_rgb(r, g, b);
        let x = rect.left() + rect.width() * t;
        strip.colored_vertex(egui::pos2(x, rect.top()), c);
        strip.colored_vertex(egui::pos2(x, rect.bottom()), c);
        if i > 0 {
            let j = 2 * i;
            strip.add_triangle(j - 2, j - 1, j);
            strip.add_triangle(j, j - 1, j + 1);
        }
    }
    ui.painter().add(strip);
    let at = egui::pos2(rect.left() + rect.width() * value.midpoint, rect.center().y);
    ui.painter()
        .circle_stroke(at, 6., (4., egui::Color32::BLACK));
    ui.painter()
        .circle_stroke(at, 6., (2., egui::Color32::WHITE));
    color(ui, "Центр", &mut value.start, initial.start);
    color(ui, "Середина", &mut value.middle, initial.middle);
    color(ui, "Край", &mut value.end, initial.end);
    let mut percent = value.midpoint * 100.;
    let old = percent;
    number(
        ui,
        "Переход, %",
        &mut percent,
        initial.midpoint * 100.,
        1.,
        5. ..=95.,
    );
    if percent != old {
        value.midpoint = percent / 100.;
    }
}
