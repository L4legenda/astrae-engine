//! Native scenes can expose numeric settings alongside an object's transform.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Panel<'a> {
    title: &'a str,
    setting: &'a str,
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
    edits: &mut Vec<(String, String, f32)>,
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
    let keywords = panel
        .fields
        .iter()
        .map(|f| f.label.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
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
                    edits.push((panel.setting.into(), field.target.into(), value));
                }
            }
        }
    })
}
