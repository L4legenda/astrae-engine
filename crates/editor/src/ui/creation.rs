use crate::components::number;
use crate::{
    components::{button::Button, focus, input::TextInput, modal::Modal},
    editor::{
        Editor,
        creation::{Form, Kind},
    },
    files::model::primitives::{Cap, Settings, Shape},
    theme::{ERROR, MUTED},
};
use egui::{Align, Layout, RichText, Ui};
use std::ops::RangeInclusive;

pub(super) fn show(ctx: &egui::Context, editor: &mut Editor, form: &mut Form) -> bool {
    let id = egui::Id::unique("create_resource");
    let width = (ctx.content_rect().width() * 0.9 - 46.).clamp(240., 430.);
    let modal = Modal::new(id, width)
        .margin(22)
        .spacing(12.)
        .show(ctx, |ui| {
            let title = match form.kind {
                Kind::Scene => "Создать сцену",
                Kind::Image => "Создать изображение",
                Kind::Primitive(shape) => shape.label(),
                Kind::Fog => "Создать туман",
            };
            ui.label(RichText::new(title).size(21.));
            let folder = crate::browser_ui::asset_location(&form.folder);
            ui.add(egui::Label::new(RichText::new(&folder).size(13.).color(MUTED)).truncate())
                .on_hover_text(folder);
            let mut field = TextInput::new(&mut form.name, "Название файла")
                .id(id.with("name"))
                .show(ui);
            crate::mcp::inspect::response(ui, "browser.create.name", "text", &field.response);
            if form.focus && !ui.is_sizing_pass() {
                focus::select_all(ctx, &mut field, form.name.chars().count());
                form.focus = false;
            }
            if field.response.changed() {
                form.error = None;
            }
            let enter =
                field.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 265.).clamp(105., 380.))
                .show(ui, |ui| {
                    ui.set_width(width);
                    match form.kind {
                        Kind::Image => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Ширина");
                                ui.add(number::value(&mut form.width, 1..=8192, 4., |v| {
                                    v.suffix(" px")
                                }));
                                ui.label("Высота");
                                ui.add(number::value(&mut form.height, 1..=8192, 4., |v| {
                                    v.suffix(" px")
                                }));
                            });
                            ui.checkbox(&mut form.transparent, "Прозрачный фон");
                            ui.label(
                                RichText::new("До 16 Мп, максимум 8192 пикселя по стороне")
                                    .size(12.)
                                    .color(MUTED),
                            );
                        }
                        Kind::Primitive(_) => mesh_options(ui, &mut form.mesh),
                        Kind::Fog => dimensions(ui, &mut form.mesh.size, &[0, 1, 2], 0.01..=1000.),
                        Kind::Scene => {}
                    }
                });
            if let Some(error) = &form.error {
                ui.label(RichText::new(error).color(ERROR));
            } else if let Ok(target) = form.target() {
                let path = target.file_name().unwrap_or_default().to_string_lossy();
                ui.add(
                    egui::Label::new(RichText::new(path.as_ref()).color(MUTED).size(12.))
                        .truncate(),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let create = ui.add(Button::dialog("Создать", true));
                let cancel = ui.add(Button::dialog("Отмена", false));
                crate::mcp::inspect::response(ui, "browser.create.confirm", "button", &create);
                crate::mcp::inspect::response(ui, "browser.create.cancel", "button", &cancel);
                (create.clicked() || enter, cancel.clicked())
            })
            .inner
        });
    if modal.inner.1 || modal.should_close() {
        return false;
    }
    if modal.inner.0 {
        return match editor.create_resource(form) {
            Ok(()) => false,
            Err(e) => {
                form.error = Some(format!("{e:#}"));
                true
            }
        };
    }
    true
}

fn dimensions(ui: &mut Ui, size: &mut glam::Vec3, axes: &[usize], range: RangeInclusive<f32>) {
    ui.horizontal_wrapped(|ui| {
        for &i in axes {
            ui.label(["X", "Y", "Z"][i]);
            ui.add(number::value(&mut size[i], range.clone(), 0.02, |v| {
                v.suffix(" м")
            }));
        }
    });
}

fn mesh_options(ui: &mut Ui, p: &mut Settings) {
    use Shape::*;
    if matches!(p.shape, Plane | Cube) {
        let axes: &[_] = if p.shape == Plane {
            &[0, 2]
        } else {
            &[0, 1, 2]
        };
        dimensions(ui, &mut p.size, axes, 0.0001..=10000.);
        return;
    }
    egui::Grid::new("shape_parameters")
        .num_columns(2)
        .spacing([20., 8.])
        .show(ui, |ui| {
            let mut scalar = |text: &str, value: &mut f32, min: f32| {
                ui.label(text);
                ui.add(number::value(value, min..=10000., 0.01, |v| v.suffix(" м")));
                ui.end_row();
            };
            scalar(
                if p.shape == Torus {
                    "Большой радиус"
                } else {
                    "Радиус"
                },
                &mut p.radius,
                0.0001,
            );
            if p.shape == Torus {
                scalar("Малый радиус", &mut p.tube, 0.0001);
            }
            if p.shape == Cone {
                scalar("Верхний радиус", &mut p.top, 0.);
            }
            if matches!(p.shape, Cylinder | Cone) {
                scalar("Высота", &mut p.size.y, 0.0001);
            }
            if p.shape == Ico {
                ui.label("Подразделения");
                ui.add(number::value(&mut p.subdivisions, 1..=5, 0.25, |v| v));
            } else {
                ui.label(if p.shape == Sphere {
                    "Меридианы"
                } else {
                    "Сегменты"
                });
                ui.add(number::value(&mut p.segments, 3..=256, 0.25, |v| v));
            }
            ui.end_row();
            if matches!(p.shape, Torus | Sphere) {
                ui.label("Кольца");
                let min = if p.shape == Torus { 3 } else { 2 };
                ui.add(number::value(&mut p.rings, min..=256, 0.25, |v| v));
                ui.end_row();
            }
        });
    if matches!(p.shape, Cone | Cylinder) {
        ui.horizontal_wrapped(|ui| {
            for (style, title) in [
                (Cap::Polygon, "Многоугольник"),
                (Cap::Fan, "От центра"),
                (Cap::Open, "Без крышек"),
            ] {
                ui.selectable_value(&mut p.cap, style, title);
            }
        });
    }
}
