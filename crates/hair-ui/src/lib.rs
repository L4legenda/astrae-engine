//! Shared, optional tools for previewing and authoring bone-based hair.
pub mod transfer;

mod curve;
use astrae_assets::authoring::hair::{Group, Layout, Parameter, Profile};
use egui::{Button, ComboBox, DragValue, RichText, Ui, vec2};

/// Initial inspector focus for the animation preview. Only names, never
/// model-specific bone indices, travel between the two processes.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    group: String,
    root: Option<String>,
    param: Parameter,
    hide: bool,
    pub through: bool,
}

impl Selection {
    pub fn restore(self, ui: &Ui) {
        let id = ui.scope_id().with("hair-selection");
        ui.data_mut(|d| d.insert_temp(id, self));
    }
}

/// View-local state. It is never part of the scene, undo history or edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub joints: Vec<usize>,
    pub selection: Selection,
}

#[derive(Default)]
pub struct Edit {
    pub changed: bool,
    pub highlight: Option<Highlight>,
}

fn highlighted_joints(
    ui: &mut Ui,
    group: &Group,
    layout: &Layout,
    selection: &mut Selection,
) -> Option<Vec<usize>> {
    let roots = selection
        .root
        .as_ref()
        .map_or(group.roots.as_slice(), std::slice::from_ref);
    let chains = roots.iter().filter_map(|root| layout.joints.get(root));
    let count = chains.clone().map(Vec::len).sum();
    let available = count > 0;
    let mut visible = !selection.hide;
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled(available, egui::Checkbox::new(&mut visible, "Подсветка"))
            .on_hover_text("Показать на персонаже выбранную группу или прядь")
            .on_disabled_hover_text("Для выделения нужны привязанные кости волос");
        ui.add_enabled(
            available && visible,
            egui::Checkbox::new(&mut selection.through, "Сквозь модель"),
        )
        .on_hover_text("Показать и скрытые участки прядей, например внутренний слой");
    });
    selection.hide = !visible;
    (available && visible).then(|| {
        let mut joints = Vec::with_capacity(count);
        for chain in chains {
            joints.extend_from_slice(chain);
        }
        joints
    })
}

fn label(p: Parameter) -> &'static str {
    match p {
        Parameter::Inertia => "Инерция",
        Parameter::Stiffness => "Упругость",
        Parameter::Damping => "Затухание",
        Parameter::Gravity => "Гравитация",
        Parameter::Angle => "Предел угла",
        Parameter::Friction => "Трение",
    }
}

fn unit(p: Parameter) -> &'static str {
    if p == Parameter::Angle { "°" } else { " %" }
}

fn hint(p: Parameter) -> &'static str {
    match p {
        Parameter::Inertia => "Отставание пряди при движении и развороте.",
        Parameter::Stiffness => "Сила возврата к заданной форме.",
        Parameter::Damping => "Как быстро затихает покачивание.",
        Parameter::Gravity => "Влияние силы тяжести на волосы.",
        Parameter::Angle => "Допустимое отклонение звена от исходного направления.",
        Parameter::Friction => "Сопротивление скольжению по телу и другим прядям.",
    }
}

fn picker(ui: &mut Ui, profile: &Profile, layout: &Layout, selected: &mut Selection) -> usize {
    let mut index = profile
        .groups
        .iter()
        .position(|g| g.name == selected.group)
        .unwrap_or(0);
    let group = &profile.groups[index];
    let title = |g: &Group| format!("{} · {}", g.name, g.roots.len());
    ui.label("Группа");
    ComboBox::from_id_salt("group")
        .width(ui.available_width())
        .truncate()
        .selected_text(title(group))
        .show_ui(ui, |ui| {
            for (i, g) in profile.groups.iter().enumerate() {
                ui.selectable_value(&mut index, i, title(g));
            }
        });
    let group = &profile.groups[index];
    if selected.group != group.name
        || selected
            .root
            .as_ref()
            .is_some_and(|r| !group.roots.contains(r))
    {
        selected.group = group.name.clone();
        selected.root = None;
    }
    let invalid = |r: &str| !layout.samples.contains_key(r);
    let missing = group.roots.iter().filter(|r| invalid(r)).count();
    ui.label("Прядь");
    let title = selected.root.as_deref().unwrap_or("Вся группа").to_owned();
    ComboBox::from_id_salt("root")
        .width(ui.available_width())
        .truncate()
        .selected_text(&title)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut selected.root, None, "Вся группа");
            for root in &group.roots {
                let suffix = if invalid(root) {
                    " · нет кости"
                } else if group.strands.contains_key(root) {
                    " · своя"
                } else {
                    ""
                };
                if ui
                    .selectable_label(
                        selected.root.as_ref() == Some(root),
                        format!("{root}{suffix}"),
                    )
                    .clicked()
                {
                    selected.root = Some(root.clone());
                }
            }
        })
        .response
        .on_hover_text(title);
    if missing > 0 {
        ui.colored_label(ui.visuals().warn_fg_color,format!("Не удалось привязать пряди к модели · {missing}. Проверьте имена костей. Настройки останутся у этих прядей."));
    }
    index
}

/// Only content edits set changed. The caller owns history and storage.
/// A reference draws the last acknowledged inspector settings in F5.
pub fn show(
    ui: &mut Ui,
    profile: &mut Profile,
    layout: &Layout,
    reference: Option<&Profile>,
) -> Edit {
    if profile.is_empty() {
        ui.weak("У модели нет групп волос.");
        return Edit::default();
    }
    let id = ui.scope_id().with("hair-selection");
    let mut selection = ui
        .data(|d| d.get_temp::<Selection>(id))
        .unwrap_or(Selection {
            param: Parameter::Angle,
            ..Default::default()
        });
    let index = picker(ui, profile, layout, &mut selection);
    let group = &mut profile.groups[index];
    let joints = highlighted_joints(ui, group, layout, &mut selection);
    let root = selection.root.as_deref();
    let mut changed = false;
    ui.add_space(4.);
    ui.push_id((index, root), |ui| {
        for param in Parameter::ALL {
            ui.push_id(param, |ui| {
                let mut value = group.resolve(root, param);
                let selected = selection.param == param;
                let local = root.is_some_and(|r| !group.inherited(r, param));
                let source = match (root, local, value.curved) {
                    (Some(_), true, _) => "Своя",
                    (Some(_), false, _) => "Группа",
                    (None, _, true) => "По длине",
                    _ => "",
                };
                let width = ui.available_width();
                ui.horizontal(|ui| {
                    let gap = ui.spacing().item_spacing.x;
                    let size = ui.spacing().interact_size.y;
                    let field = 68.;
                    let name = (width - field - gap).max(32.);
                    if ui
                        .add_sized(
                            vec2(name, size),
                            Button::selectable(selected, label(param))
                                .right_text(RichText::new(source).size(10.5).weak())
                                .truncate(),
                        )
                        .on_hover_text(hint(param))
                        .clicked()
                    {
                        selection.param = param
                    }
                    let response = ui
                        .add_sized(
                            vec2(field, size),
                            DragValue::new(&mut value.value)
                                .suffix(unit(param))
                                .range(0..=param.maximum())
                                .speed(0.5),
                        )
                        .on_hover_text(hint(param));
                    if response.changed() {
                        selection.param = param;
                        group.set(root, param, Some(value));
                        changed = true;
                    }
                });
            });
        }
        ui.separator();
        let param = selection.param;
        ui.push_id(("details", param), |ui| {
            let own = root.is_some_and(|r| !group.inherited(r, param));
            ui.horizontal_wrapped(|ui| {
                ui.strong(label(param));
                if root.is_some() {
                    ui.weak(if own {
                        "Своя настройка"
                    } else {
                        "От группы"
                    });
                }
            });
            let mut value = group.resolve(root, param);
            let before = value.clone();
            let mut reset = false;
            ui.horizontal_wrapped(|ui| {
                if param.allows_curve() {
                    let mut enabled = value.curved;
                    if ui.checkbox(&mut enabled, "Кривая").changed() {
                        value.set_curved(enabled)
                    }
                }
                let can_reset = if root.is_some() {
                    own
                } else {
                    group.parameters.contains_key(&param)
                };
                let text = if root.is_some() {
                    "Как у группы"
                } else {
                    "По умолчанию"
                };
                reset = ui
                    .add_enabled(can_reset, Button::new(text))
                    .on_hover_text("Сбросить только выбранный параметр")
                    .on_disabled_hover_text("Этот параметр уже наследуется")
                    .clicked();
            });
            if value.curved {
                let prior = reference
                    .and_then(|p| p.groups.get(index))
                    .map(|g| g.resolve(root, param))
                    .filter(|v| v != &value);
                let example = root.or_else(|| {
                    group
                        .roots
                        .iter()
                        .find(|r| layout.samples.contains_key(*r))
                        .map(String::as_str)
                });
                let points = example
                    .and_then(|n| layout.samples.get(n))
                    .map_or(&[][..], Vec::as_slice);
                let suffix = unit(param);
                curve::show(ui, &mut value, points, suffix, prior.as_ref());
                if !points.is_empty() {
                    let name = if root.is_none() {
                        format!("Пример · {}", example.unwrap())
                    } else {
                        format!("Костей · {}", points.len())
                    };
                    ui.add(egui::Label::new(RichText::new(&name).weak().size(11.)).truncate())
                        .on_hover_text(&name);
                    let numbers = points
                        .iter()
                        .map(|&d| {
                            let n = format!("{:.2}", value.sample(d));
                            format!("{}{suffix}", n.trim_end_matches('0').trim_end_matches('.'))
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    ui.label(RichText::new(numbers).color(ui.visuals().hyperlink_color));
                }
            } else {
                ui.weak(hint(param));
            }
            if reset || value != before {
                group.set(root, param, (!reset).then_some(value));
                changed = true;
            }
        });
    });
    let highlight = joints.map(|joints| Highlight {
        joints,
        selection: selection.clone(),
    });
    selection.restore(ui);
    Edit { changed, highlight }
}
