use egui::{Response, RichText, Ui};

use super::number;
use crate::theme::{MUTED, VIEW_AXES};

#[derive(Clone, Copy)]
pub enum Vector3Style {
    /// Scene inspector: small label and three prefixed inputs.
    Inspector,
    /// Transform panel: colored axis labels, fixed precision and mixed-value
    /// placeholder.
    Transform,
}

pub struct Vector3Field<'a> {
    label: &'a str,
    rows: &'a [[f32; 3]],
    speed: f32,
    style: Vector3Style,
    enabled: [bool; 3],
}

pub struct Vector3Response {
    pub values: [Option<f32>; 3],
    pub dragging: bool,
}

impl Vector3Response {
    /// Apply edited axes to a single value array.
    pub fn apply(&self, values: &mut [f32; 3]) {
        for (target, value) in values.iter_mut().zip(self.values) {
            if let Some(value) = value {
                *target = value;
            }
        }
    }
}

impl<'a> Vector3Field<'a> {
    pub fn new(label: &'a str, rows: &'a [[f32; 3]], speed: f32) -> Self {
        Self {
            label,
            rows,
            speed,
            style: Vector3Style::Inspector,
            enabled: [true; 3],
        }
    }

    pub fn style(mut self, style: Vector3Style) -> Self {
        self.style = style;
        self
    }

    pub fn enabled(mut self, enabled: [bool; 3]) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Vector3Response {
        let mut values = [None; 3];
        let mut dragging = false;
        let Some(first) = self.rows.first().copied() else {
            return Vector3Response { values, dragging };
        };
        match self.style {
            Vector3Style::Inspector => {
                ui.label(RichText::new(self.label).size(11.).color(MUTED));
                ui.horizontal(|ui| {
                    let width =
                        ((ui.available_width() - ui.spacing().item_spacing.x * 2.) / 3.).max(0.);
                    for axis in 0..3 {
                        let mut value = first[axis];
                        let edit = ui
                            .add_enabled_ui(self.enabled[axis], |ui| {
                                ui.add_sized(
                                    [width, 25.],
                                    number::value(
                                        &mut value,
                                        f32::MIN..=f32::MAX,
                                        self.speed.into(),
                                        |v| v.max_decimals(3).prefix(["X ", "Y ", "Z "][axis]),
                                    ),
                                )
                            })
                            .inner;
                        dragging |= edit.dragged();
                        if edit.changed() {
                            values[axis] = Some(value);
                        }
                    }
                });
            }
            Vector3Style::Transform => {
                ui.label(self.label);
                ui.horizontal(|ui| {
                    for axis in 0..3 {
                        let original = first[axis];
                        let mixed = self
                            .rows
                            .iter()
                            .any(|other| (other[axis] - original).abs() > 1e-5);
                        let mut value = original;
                        ui.label(RichText::new(["X", "Y", "Z"][axis]).color(VIEW_AXES[axis]));
                        let widget = number::value(
                            &mut value,
                            f32::MIN..=f32::MAX,
                            self.speed.into(),
                            |v| {
                                v.fixed_decimals(2)
                                    .update_while_editing(false)
                                    .custom_formatter(move |value, _| {
                                        if mixed && (value - f64::from(original)).abs() < 1e-5 {
                                            "—".to_owned()
                                        } else {
                                            format!("{value:.2}")
                                        }
                                    })
                            },
                        );
                        let edit = ui
                            .add_enabled_ui(self.enabled[axis], |ui| {
                                ui.add_sized([60., 22.], widget)
                            })
                            .inner;
                        dragging |= edit.dragged();
                        // A keystroke may change only the draft. Don't collapse
                        // mixed values to the first object's axis before Enter.
                        if edit.changed() && (value != original || !edit.has_focus()) {
                            values[axis] = Some(value);
                        }
                    }
                });
            }
        }
        Vector3Response { values, dragging }
    }
}

#[derive(Clone, Copy)]
pub enum NumberStyle {
    Inspector,
    Transform,
}

pub struct NumberField<'a> {
    label: &'a str,
    value: &'a mut f32,
    speed: f32,
    range: Option<std::ops::RangeInclusive<f32>>,
    style: NumberStyle,
}

impl<'a> NumberField<'a> {
    pub fn new(label: &'a str, value: &'a mut f32, speed: f32) -> Self {
        Self {
            label,
            value,
            speed,
            range: None,
            style: NumberStyle::Inspector,
        }
    }

    pub fn range(mut self, range: std::ops::RangeInclusive<f32>) -> Self {
        self.range = Some(range);
        self
    }

    pub fn style(mut self, style: NumberStyle) -> Self {
        self.style = style;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        ui.horizontal(|ui| {
            match self.style {
                NumberStyle::Inspector => {
                    ui.label(RichText::new(self.label).size(12.).color(MUTED));
                }
                NumberStyle::Transform => {
                    ui.label(self.label);
                }
            }
            let range = self.range.unwrap_or(f32::MIN..=f32::MAX);
            ui.add(number::value(self.value, range, self.speed.into(), |v| {
                v.update_while_editing(matches!(self.style, NumberStyle::Inspector))
            }))
        })
        .inner
    }
}
