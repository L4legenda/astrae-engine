//! Variable library and anchored condition sheets. A draft is committed only
//! on Apply, so filtering the catalogue and Escape never dirty a document.
use super::*;
use crate::{components::icon, editor::narrative::Workspace};
use astrae_dialogue::conditions::{Catalog, Condition, Operator, Rule, Value, Variable};
use bevy_scene_format::Revision;
use egui::{Align2, Id, Key, Modifiers, Response, Sense, StrokeKind, Vec2, pos2, vec2};

fn commit(root: &Path, ws: &mut Workspace, catalog: Catalog) -> anyhow::Result<()> {
    for (&id, old) in &ws.catalog.variables {
        if catalog.variables.get(&id).is_some_and(|v| {
            std::mem::discriminant(&v.default) == std::mem::discriminant(&old.default)
        }) {
            continue;
        }
        let used = |content: &Content| {
            matches!(content,Content::Dialogue(d) if d.nodes.iter().any(|n|
            std::iter::once(&n.condition).chain(n.choices.iter().map(|c|&c.condition)).any(|condition|condition.rules.iter().any(|r|r.variable==id))))
        };
        anyhow::ensure!(
            !ws.tabs.iter().any(|t| used(&t.content)),
            "Переменная используется в открытом диалоге"
        );
        for entry in crate::files::scan(root)?
            .into_iter()
            .filter(|e| !e.directory && files::is_dialogue(&e.path))
        {
            let content = Content::read(root, &entry.path).map_err(anyhow::Error::msg)?;
            anyhow::ensure!(
                !used(&content),
                "Переменная используется в {}",
                entry.path.display()
            );
        }
    }
    let path = root.join(".dialogue-variables.json");
    let expected = ws.catalog_revision.unwrap_or(Revision::Missing);
    ws.catalog_revision = Some(bevy_scene_format::atomic_write(
        &path,
        &serde_json::to_vec_pretty(&catalog)?,
        expected,
    )?);
    ws.tests.retain(|id, value| {
        catalog.variables.get(id).is_some_and(|definition| {
            std::mem::discriminant(value) == std::mem::discriminant(&definition.default)
                && *value != definition.default
        })
    });
    ws.catalog = catalog;
    Ok(())
}

#[derive(Default, Clone)]
struct Form {
    id: Option<u64>,
    name: String,
    number: String,
    integer: bool,
    flag: bool,
    menu: bool,
}
impl Form {
    fn empty(name: String) -> Self {
        Self {
            name,
            number: "0".into(),
            ..Default::default()
        }
    }
    fn edit(id: u64, var: &Variable) -> Self {
        let mut form = Self::empty(var.name.clone());
        form.id = Some(id);
        match var.default {
            Value::Number(n) => {
                form.integer = true;
                form.number = n.to_string();
            }
            Value::Flag(flag) => form.flag = flag,
        }
        form
    }
    fn dirty(&self, catalog: &Catalog) -> bool {
        let old = self
            .id
            .and_then(|id| catalog.variables.get(&id).map(|var| Self::edit(id, var)))
            .unwrap_or_else(|| Self::empty(String::new()));
        self.name != old.name
            || self.integer != old.integer
            || if self.integer {
                self.number != old.number
            } else {
                self.flag != old.flag
            }
    }
    fn validate(&self, catalog: &Catalog) -> Result<Variable, &'static str> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Введите название переменной.");
        }
        if catalog
            .variables
            .iter()
            .any(|(&id, v)| Some(id) != self.id && v.name.to_lowercase() == name.to_lowercase())
        {
            return Err("Переменная с таким названием уже существует.");
        }
        let default = if self.integer {
            Value::Number(
                self.number
                    .trim()
                    .parse()
                    .map_err(|_| "Введите целое число.")?,
            )
        } else {
            Value::Flag(self.flag)
        };
        Ok(Variable {
            name: name.to_owned(),
            default,
        })
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Leave,
    Delete,
    ChangeType,
}

#[derive(Default, Clone)]
struct State {
    draft: Condition,
    chooser: Option<usize>,
    form: Option<Form>,
    query: String,
    cursor: usize,
    keyboard: bool,
    focus: bool,
    confirm: Option<Confirm>,
    operator: Option<usize>,
    numbers: std::collections::BTreeMap<usize, String>,
    error: String,
}
impl State {
    fn choose(&mut self, index: usize, catalog: &Catalog) {
        self.query.clear();
        self.cursor = 0;
        self.keyboard = false;
        self.focus = true;
        self.chooser = Some(index);
        self.operator = None;
        if catalog.variables.is_empty() {
            self.form = Some(Form::empty(String::new()));
        }
    }
    fn select(&mut self, id: u64, catalog: &Catalog) {
        let Some(var) = catalog.variables.get(&id) else {
            return;
        };
        self.focus = true;
        if let Some(index) = self.chooser.take() {
            let rule = Rule {
                variable: id,
                operator: Operator::Eq,
                value: var.default,
            };
            if index < self.draft.rules.len() {
                self.draft.rules[index] = rule;
            } else {
                self.draft.rules.push(rule);
            }
            self.numbers.remove(&index);
            self.query.clear();
        } else {
            self.form = Some(Form::edit(id, var));
        }
    }
    fn close(&mut self, library: bool, catalog: &Catalog) -> bool {
        self.error.clear();
        if self.confirm.take().is_some() || self.operator.take().is_some() {
            return false;
        }
        if let Some(form) = self.form.as_mut() {
            if form.menu {
                form.menu = false;
                return false;
            }
            if library && form.dirty(catalog) {
                self.confirm = Some(Confirm::Leave);
                return false;
            }
            self.form = None;
            if !library {
                self.focus = true;
                return false;
            }
        }
        if self.chooser.take().is_some() {
            return false;
        }
        true
    }
}

fn small(ui: &mut Ui, value: impl Into<String>, size: f32, color: Color32) {
    ui.label(RichText::new(value.into()).size(size).color(color));
}
fn key(ui: &Ui, key: Key) -> bool {
    ui.input_mut(|i| i.consume_key(Modifiers::NONE, key))
}

pub(super) fn anchor(ui: &Ui, node: u32, answer: Option<usize>, rect: Rect) {
    ui.data_mut(|d| d.insert_temp(Id::new(("rule-anchor", node, answer)), rect));
}

fn sheet(
    ui: &Ui,
    key: Id,
    trigger: Option<Rect>,
    title: &str,
    subtitle: &str,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let room = widgets::modal_bounds(ui);
    let wanted = if trigger.is_some() {
        vec2(522., 448.)
    } else {
        vec2((room.width() * 0.94).min(548.), room.height() * 0.93)
    };
    let (panel, pivot) = widgets::popup_room(ui, trigger, wanted, 338.);
    let centered = pivot == Align2::CENTER_CENTER;
    let tight = panel.height() < 368.;
    let margin = if tight {
        12
    } else if trigger.is_some() || room.width() < 760. {
        16
    } else {
        22
    };
    let area = egui::Modal::default_area(key).fade_in(false).anchor(
        pivot,
        pivot.pos_in_rect(&panel) - pivot.pos_in_rect(&ui.ctx().content_rect()),
    );
    let width = panel.width();
    let height = panel.height();
    let mut close = false;
    let response = egui::Modal::new(key)
        .area(area.default_width(width))
        .backdrop_color(if !centered {
            Color32::TRANSPARENT
        } else {
            Color32::from_rgba_unmultiplied(4, 5, 8, 189)
        })
        .frame(
            Frame::new()
                .corner_radius(18.)
                .fill(PANEL)
                .inner_margin(margin)
                .stroke(Stroke::new(
                    1.0_f32,
                    widgets::accent(FOCUS, if centered { 0.42 } else { 0.28 }),
                )),
        )
        .show(ui.ctx(), |ui| {
            ui.set_width((width - 2. * f32::from(margin) - 2.).max(120.));
            widgets::surface(
                ui,
                height - 2. * f32::from(margin) - 2.,
                f32::from(margin),
                17.,
                |ui| {
                    ui.spacing_mut().item_spacing = vec2(8., if tight { 6. } else { 13. });
                    ui.horizontal(|ui| {
                        ui.set_height(30.);
                        widgets::heading(ui, title);
                        if !subtitle.is_empty() {
                            let (r, _) = ui.allocate_exact_size(
                                vec2((ui.available_width() - 38.).max(0.), 28.),
                                Sense::hover(),
                            );
                            widgets::clipped(ui, r, subtitle, 12., MUTED);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close =
                                widgets::icon_button(ui, Icon::Close, "Закрыть · Esc").clicked();
                        });
                    });
                    widgets::divider(ui);
                    egui::ScrollArea::vertical()
                        .id_salt(("sheet-scroll", title))
                        .max_height(ui.available_height().max(48.))
                        .auto_shrink([false, true])
                        .show(ui, body);
                },
            );
        });
    close || response.should_close()
}

pub(super) fn show(ui: &mut Ui, ws: &mut Workspace, root: &Path, status: &mut String) {
    let Some(tab) = ws.current() else {
        return;
    };
    let target = if let Some(Popup::Condition(id, i)) = tab.popup {
        Some((id, i))
    } else {
        None
    };
    let library = target.is_none();
    let id = ui.id().with(("variables", tab.id, target));
    let trigger = target
        .and_then(|(node, i)| ui.data(|d| d.get_temp::<Rect>(Id::new(("rule-anchor", node, i)))));
    let mut state = ui
        .data_mut(|d| d.remove_temp::<State>(id))
        .unwrap_or_else(|| {
            let mut state = State {
                focus: true,
                ..Default::default()
            };
            if let Some((node, answer)) = target
                && let Content::Dialogue(doc) = &tab.content
                && let Some(n) = doc.node(node)
            {
                state.draft = answer
                    .and_then(|i| n.choices.get(i))
                    .map_or_else(|| n.condition.clone(), |c| c.condition.clone());
            } else if library && ws.catalog.variables.is_empty() {
                state.form = Some(Form::empty(String::new()));
            }
            state
        });
    let mut close = false;
    let mut save = false;
    let mut remove = false;
    let mut apply = false;
    let title = match (state.confirm, &state.form) {
        (Some(Confirm::Delete), _) => "Удалить переменную?",
        (Some(Confirm::ChangeType), _) => "Изменить тип переменной?",
        (_, Some(f)) if f.id.is_some() => "Свойства переменной",
        (_, Some(_)) => "Новая переменная",
        (_, None) if library => "Переменные диалогов",
        (_, None) if state.chooser.is_some() => "Выбор переменной",
        _ => "Условие",
    };
    let subtitle = match target {
        Some((node, Some(i))) if state.form.is_none() => {
            format!("Нода #{node}  ·  ответ {}", i + 1)
        }
        Some((node, None)) if state.form.is_none() => format!("Нода #{node}"),
        _ => String::new(),
    };
    let dismiss = sheet(ui, id, trigger, title, &subtitle, |ui| {
        if let Some(confirm) = state.confirm {
            let name = state.form.as_ref().map_or("", |f| &f.name);
            small(
                ui,
                match confirm {
                    Confirm::Leave => "Сохранить изменения переменной?".to_owned(),
                    Confirm::Delete => format!("Удалить «{name}» из библиотеки?"),
                    Confirm::ChangeType => format!("Изменить тип переменной «{name}»?"),
                },
                14.,
                TEXT,
            );
            ui.horizontal_wrapped(|ui| {
                if confirm == Confirm::Leave
                    && widgets::action(ui, "Отменить изменения", false).clicked()
                {
                    close = true;
                }
                if widgets::action(
                    ui,
                    if confirm == Confirm::Leave {
                        "Продолжить редактирование"
                    } else {
                        "Отмена"
                    },
                    false,
                )
                .clicked()
                {
                    state.confirm = None;
                }
                if widgets::action(
                    ui,
                    match confirm {
                        Confirm::Delete => "Удалить",
                        Confirm::Leave => "Сохранить",
                        Confirm::ChangeType => "Изменить тип",
                    },
                    true,
                )
                .clicked()
                {
                    remove = confirm == Confirm::Delete;
                    save = !remove;
                }
            });
        } else if state.form.is_some() {
            match form(ui, &mut state, library) {
                Some(FormAction::Cancel) => {
                    state.form = None;
                    state.error.clear();
                    state.focus = true;
                }
                Some(FormAction::Save) => save = true,
                Some(FormAction::Remove) => state.confirm = Some(Confirm::Delete),
                None => {}
            }
        } else if library || state.chooser.is_some() {
            list(ui, &mut state, &ws.catalog, library);
        } else {
            apply = condition(ui, &mut state, &ws.catalog);
        }
        if !state.error.is_empty() {
            small(ui, &state.error, 12., AMBER);
        }
    });
    if dismiss {
        close = state.close(library, &ws.catalog);
    }
    if save || remove {
        let leaving = state.confirm == Some(Confirm::Leave);
        match persist(&mut state, ws, root, remove) {
            Ok(saved) => {
                if saved {
                    *status = "Переменные сохранены".into();
                    close |= leaving;
                    state.confirm = None;
                    state.error.clear();
                    state.form = None;
                    state.focus = true;
                }
            }
            Err(e) => {
                state.confirm = None;
                state.error = e.to_string();
            }
        }
    }
    if apply
        && let Some((node, answer)) = target
        && let Some(tab) = ws.current_mut()
    {
        let old = match &tab.content {
            Content::Dialogue(d) => d.node(node).and_then(|n| match answer {
                Some(i) => n.choices.get(i).map(|c| &c.condition),
                None => Some(&n.condition),
            }),
            _ => None,
        };
        if old.is_some_and(|c| *c != state.draft) {
            tab.checkpoint();
            if let Content::Dialogue(d) = &mut tab.content
                && let Some(n) = d.node_mut(node)
            {
                if let Some(i) = answer {
                    n.choices[i].condition = state.draft.clone();
                } else {
                    n.condition = state.draft.clone();
                    if !n.has_otherwise() {
                        n.otherwise = None;
                    }
                }
            }
        }
        close = true;
    }
    if close {
        ws.show_variables = false;
        if let Some(tab) = ws.current_mut() {
            tab.popup = None;
        }
    } else {
        ui.data_mut(|d| d.insert_temp(id, state));
    }
}

fn persist(
    state: &mut State,
    ws: &mut Workspace,
    root: &Path,
    remove: bool,
) -> anyhow::Result<bool> {
    let Some(form) = &state.form else {
        return Ok(false);
    };
    let mut next = ws.catalog.clone();
    let id = if let Some(id) = form.id {
        id
    } else {
        let id = next
            .next_id
            .max(
                next.variables
                    .keys()
                    .next_back()
                    .copied()
                    .unwrap_or_default(),
            )
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Закончились идентификаторы переменных."))?;
        next.next_id = id;
        id
    };
    if remove {
        next.variables.remove(&id);
    } else {
        let value = form.validate(&next).map_err(anyhow::Error::msg)?;
        if state.confirm != Some(Confirm::ChangeType)
            && next.variables.get(&id).is_some_and(|v| {
                std::mem::discriminant(&v.default) != std::mem::discriminant(&value.default)
            })
        {
            state.confirm = Some(Confirm::ChangeType);
            return Ok(false);
        }
        next.variables.insert(id, value);
    }
    commit(root, ws, next)?;
    ws.tests.remove(&id);
    if state.chooser.is_some() {
        state.select(id, &ws.catalog);
    } else {
        state.query.clear();
    }
    Ok(true)
}

#[derive(Clone, Copy)]
enum FormAction {
    Cancel,
    Remove,
    Save,
}
fn type_caption(ui: &Ui, rect: Rect, integer: bool) {
    let (glyph, color, value) = if integer {
        (Icon::Hash, BLUE, "Целое число")
    } else {
        (Icon::Flag, OK, "Флаг (да / нет)")
    };
    icon::paint(ui, glyph, color, rect.left_center() + vec2(18., 0.), 16.);
    widgets::label(
        ui,
        rect.left_center() + vec2(34., 0.),
        Align2::LEFT_CENTER,
        value,
        14.,
        TEXT,
    );
}

fn form(ui: &mut Ui, state: &mut State, library: bool) -> Option<FormAction> {
    let form = state.form.as_mut()?;
    let mut action = None;
    let mut menu_rect = Rect::NOTHING;
    let name_id = ui.id().with("variable-name");
    let number_id = ui.id().with("variable-number");
    let enter =
        ui.memory(|m| m.has_focus(name_id) || m.has_focus(number_id)) && key(ui, Key::Enter);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 5.;
        small(ui, "Название", 12., MUTED);
        let prompt = if form.integer {
            "Например, «Уровень доверия»"
        } else {
            "Например, «Маяк найден»"
        };
        let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
        let name = widgets::field(ui, name_id, rect, &mut form.name, prompt, 1., false);
        if state.focus {
            name.request_focus();
            state.focus = false;
        }
        if name.changed() {
            state.error.clear();
        }
    });
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 5.;
        small(ui, "Тип переменной", 12., MUTED);
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::click());
        menu_rect = rect;
        ui.painter().rect(
            rect,
            7.,
            WELL,
            Stroke::new(1.0_f32, if form.menu { FOCUS } else { EDGE }),
            StrokeKind::Inside,
        );
        widgets::plate(ui, &r, 6., false);
        type_caption(ui, rect, form.integer);
        icon::paint(
            ui,
            if form.menu {
                Icon::ChevronUp
            } else {
                Icon::Down
            },
            MUTED,
            rect.right_center() - vec2(17., 0.),
            14.,
        );
        r.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::ComboBox,
                r.enabled(),
                if form.integer {
                    "Целое число"
                } else {
                    "Флаг (да / нет)"
                },
            )
        });
        if r.clicked() {
            form.menu = !form.menu;
        }
    });
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 5.;
        small(ui, "Значение по умолчанию", 12., MUTED);
        if form.integer {
            let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
            if widgets::field(ui, number_id, rect, &mut form.number, "0", 1., false).changed() {
                state.error.clear();
            }
        } else {
            flag_control(ui, &mut form.flag, 144.);
        }
    });
    if form.menu {
        let popup = egui::Area::new(ui.id().with("variable-type-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(menu_rect.left_bottom() + vec2(0., 4.))
            .movable(false)
            .fade_in(false)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .inner_margin(4)
                    .fill(CHROME)
                    .stroke(Stroke::new(1.0_f32, EDGE))
                    .corner_radius(8.)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.;
                        for integer in [false, true] {
                            let (rect, r) = ui.allocate_exact_size(
                                vec2((menu_rect.width() - 10.).max(100.), 32.),
                                Sense::click(),
                            );
                            if form.integer == integer {
                                ui.painter().rect_filled(rect, 5., theme::ACTIVE);
                            }
                            widgets::plate(ui, &r, 5., false);
                            type_caption(ui, rect, integer);
                            r.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    r.enabled(),
                                    form.integer == integer,
                                    if integer {
                                        "Целое число"
                                    } else {
                                        "Флаг (да / нет)"
                                    },
                                )
                            });
                            if r.clicked() {
                                form.integer = integer;
                                form.menu = false;
                                state.error.clear();
                            }
                        }
                    });
            });
        if ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !popup.response.rect.contains(p) && !menu_rect.contains(p))
        }) {
            form.menu = false;
        }
    }
    ui.painter().hline(
        ui.max_rect().x_range(),
        ui.next_widget_position().y,
        Stroke::new(1.0_f32, EDGE),
    );
    ui.add_space(12.);
    ui.horizontal(|ui| {
        if form.id.is_some()
            && widgets::icon_button(ui, Icon::Trash, "Удалить переменную").clicked()
        {
            action = Some(FormAction::Remove);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if !library {
                "Создать и выбрать"
            } else if form.id.is_some() {
                "Сохранить"
            } else {
                "Создать"
            };
            if widgets::action(ui, label, true).clicked() || enter && !form.menu {
                action = Some(FormAction::Save);
            }
            if widgets::action(ui, "Отмена", false).clicked() {
                action = Some(FormAction::Cancel);
            }
        });
    });
    action
}

fn result_row(ui: &mut Ui, var: &Variable, library: bool, active: bool) -> Response {
    let h = if library { 53. } else { 43. };
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let col = rect.left_center();
    if active {
        ui.painter()
            .rect_filled(rect, 6., theme::HOVER.gamma_multiply(0.72));
        ui.painter().rect_filled(
            Rect::from_center_size(col + vec2(4., 0.), vec2(2., 20.)),
            1.,
            FOCUS,
        );
    }
    widgets::plate(ui, &r, 6., false);
    let (icon, tint, kind) = if matches!(var.default, Value::Flag(_)) {
        (Icon::Flag, OK, "Флаг")
    } else {
        (Icon::Hash, BLUE, "Целое число")
    };
    let side = if library { 32. } else { 28. };
    let center = col + vec2(12. + side * 0.5, 0.);
    ui.painter().rect_filled(
        Rect::from_center_size(center, Vec2::splat(side)),
        8.,
        tint.gamma_multiply(0.1),
    );
    icon::paint(ui, icon, tint, center, 16.);
    let right = if library { 36. } else { 12. };
    let name = col + vec2(side + 22., 0.);
    let label = var.default.label();
    let value_width = widgets::width(ui, &label, 14.);
    let title = Rect::from_min_max(
        name - vec2(0., 18.),
        pos2(rect.right() - right - value_width, col.y + 2.),
    );
    widgets::clipped(ui, title, &var.name, if library { 15. } else { 14. }, TEXT);
    widgets::label(
        ui,
        name + vec2(0., 10.),
        Align2::LEFT_CENTER,
        kind,
        12.,
        MUTED,
    );
    widgets::label(
        ui,
        rect.right_center() - vec2(right, 0.),
        Align2::RIGHT_CENTER,
        label,
        14.,
        TEXT,
    );
    if library {
        icon::paint(
            ui,
            Icon::Forward,
            MUTED,
            rect.right_center() - vec2(18., 0.),
            14.,
        );
    }
    r.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            r.enabled(),
            format!("{} · {kind} · {}", var.name, var.default.label()),
        )
    });
    r.on_hover_text(&var.name)
}
fn list(ui: &mut Ui, state: &mut State, catalog: &Catalog, library: bool) {
    if library && catalog.variables.is_empty() {
        small(ui, "В проекте пока нет переменных.", 14., MUTED);
        if widgets::action(ui, "Создать переменную", true).clicked() {
            state.form = Some(Form::empty(String::new()));
            state.focus = true;
        }
        return;
    }
    let mut new = false;
    let input = ui.id().with("filter");
    let [up, down, enter] = widgets::list_keys(ui, input);
    ui.horizontal(|ui| {
        let extra = if library {
            widgets::width(ui, "Создать", 13.) + 30.
        } else {
            0.
        };
        let (_, rect) = ui.allocate_space(vec2((ui.available_width() - extra).max(90.), 36.));
        let search = widgets::search(ui, input, rect, &mut state.query, "Найти переменную");
        if state.focus {
            search.request_focus();
            state.focus = false;
        }
        if search.changed() {
            state.cursor = 0;
            state.keyboard = !state.query.is_empty();
        }
        if library {
            new = widgets::command(ui, Icon::Plus, "Создать", "Создать переменную", true).clicked();
        }
    });
    let norm = widgets::normalized;
    let query = norm(&state.query);
    let mut rows: Vec<_> = catalog
        .variables
        .iter()
        .filter(|(_, var)| {
            query
                .split_whitespace()
                .all(|word| norm(&var.name).contains(word))
        })
        .collect();
    rows.sort_by_cached_key(|(id, v)| (norm(&v.name), **id));
    if up || down {
        state.keyboard = true;
        state.cursor = if up {
            state.cursor.saturating_sub(1)
        } else {
            state.cursor + 1
        };
    }
    if ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
        state.keyboard = false;
    }
    state.cursor = state.cursor.min(rows.len().saturating_sub(1));
    let mut chosen = None;
    let height = (ui.available_height() - if library { 43. } else { 58. })
        .clamp(54., if library { 290. } else { 216. });
    Frame::new()
        .fill(WELL)
        .inner_margin(4)
        .stroke(Stroke::new(1.0_f32, EDGE))
        .corner_radius(10.)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.;
            if library {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
                widgets::label(
                    ui,
                    r.left_center() + vec2(12., 0.),
                    Align2::LEFT_CENTER,
                    "Переменная",
                    12.,
                    MUTED,
                );
                widgets::label(
                    ui,
                    r.right_center() - vec2(14., 0.),
                    Align2::RIGHT_CENTER,
                    "По умолчанию",
                    12.,
                    MUTED,
                );
            }
            if rows.is_empty() {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 57.), Sense::hover());
                widgets::label(
                    ui,
                    r.center(),
                    Align2::CENTER_CENTER,
                    "Переменные не найдены",
                    13.,
                    MUTED,
                );
            }
            egui::ScrollArea::vertical()
                .id_salt(("results", &state.query))
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (i, &(&id, var)) in rows.iter().enumerate() {
                        let selected = state.cursor == i;
                        let r = result_row(ui, var, library, state.keyboard && selected);
                        if selected && (up || down) {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() || selected && enter {
                            chosen = Some(id);
                        }
                    }
                });
        });
    if !library {
        ui.horizontal_wrapped(|ui| {
            new = widgets::action(ui, "Создать переменную", false).clicked();
            if widgets::action(ui, "Назад к условию", false).clicked() {
                state.chooser = None;
            }
        });
    }
    if new {
        state.form = Some(Form::empty(if rows.is_empty() {
            state.query.trim().into()
        } else {
            String::new()
        }));
        state.focus = true;
    }
    if let Some(id) = chosen {
        state.select(id, catalog);
    }
}

fn flag_control(ui: &mut Ui, flag: &mut bool, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 36.), Sense::hover());
    ui.painter().rect(
        rect,
        7.,
        WELL,
        Stroke::new(1.0_f32, EDGE),
        StrokeKind::Inside,
    );
    for (i, (val, label)) in [(false, "Нет"), (true, "Да")].into_iter().enumerate() {
        let w = (width - 6.) * 0.5;
        let cell = Rect::from_min_size(rect.min + vec2(3. + i as f32 * w, 3.), vec2(w, 30.));
        let r = ui.interact(cell, ui.id().with(("flag", val)), Sense::click());
        let ink = widgets::selection(ui, &r, *flag == val, 1.);
        widgets::label(ui, cell.center(), Align2::CENTER_CENTER, label, 13., ink);
        r.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                r.enabled(),
                *flag == val,
                label,
            )
        });
        if r.clicked() {
            *flag = val;
        }
    }
}

fn dropdown(ui: &mut Ui, width: f32, symbol: Option<(Icon, Color32)>, value: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 36.), Sense::click());
    ui.painter().rect(
        rect,
        7.,
        WELL,
        Stroke::new(1.0_f32, EDGE),
        StrokeKind::Inside,
    );
    widgets::plate(ui, &r, 7., false);
    if let Some((symbol, ink)) = symbol {
        icon::paint(ui, symbol, ink, rect.left_center() + vec2(17., 0.), 15.);
        widgets::clipped(
            ui,
            rect.with_min_x(rect.left() + 32.)
                .with_max_x(rect.right() - 24.),
            value,
            13.,
            TEXT,
        );
    } else {
        widgets::label(
            ui,
            rect.center() - vec2(7., 0.),
            Align2::CENTER_CENTER,
            value,
            16.,
            TEXT,
        );
    }
    icon::paint(
        ui,
        Icon::Down,
        MUTED,
        rect.right_center() - vec2(14., 0.),
        13.,
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, r.enabled(), value));
    r.on_hover_text(value)
}

fn condition(ui: &mut Ui, state: &mut State, catalog: &Catalog) -> bool {
    let mut choose = None;
    let mut remove = None;
    if state.draft.rules.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            for (any, label) in [(false, "Все условия"), (true, "Хотя бы одно")]
            {
                if widgets::toggle(ui, label, any == state.draft.any).clicked() {
                    state.draft.any = any;
                }
            }
        });
    }
    if state.draft.rules.is_empty() {
        small(ui, "Без проверок условие всегда выполняется.", 13., MUTED);
    }
    let mut valid = true;
    let max_height = (ui.available_height() - 55.).max(54.);
    egui::ScrollArea::vertical()
        .id_salt("rules")
        .auto_shrink([false, true])
        .max_height(max_height)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6., 8.);
            let value_width = (ui.available_width() * 0.26).clamp(92., 136.);
            let name_width = (ui.available_width() - value_width - 60. - 30. - 18.).max(82.);
            for (i, rule) in state.draft.rules.iter_mut().enumerate() {
                let var = catalog.variables.get(&rule.variable);
                let compatible = var.is_some_and(|var| {
                    std::mem::discriminant(&var.default) == std::mem::discriminant(&rule.value)
                });
                let symbol = if !compatible {
                    (Icon::Alert, AMBER)
                } else if matches!(rule.value, Value::Flag(_)) {
                    (Icon::Flag, OK)
                } else {
                    (Icon::Hash, BLUE)
                };
                valid &= compatible;
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        let name = var.map_or_else(
                            || format!("Переменная #{}", rule.variable),
                            |v| v.name.clone(),
                        );
                        if dropdown(ui, name_width, Some(symbol), &name).clicked() {
                            choose = Some(i);
                        }
                        if dropdown(ui, 60., None, rule.operator.label()).clicked() {
                            state.operator = (state.operator != Some(i)).then_some(i);
                        }
                        match &mut rule.value {
                            Value::Flag(flag) => flag_control(ui, flag, value_width),
                            Value::Number(n) => {
                                let input = state.numbers.entry(i).or_insert_with(|| n.to_string());
                                let (id, rect) = ui.allocate_space(vec2(value_width, 36.));
                                widgets::field(ui, id.with("number"), rect, input, "0", 1., false);
                                if let Ok(number) = input.trim().parse() {
                                    *n = number;
                                } else {
                                    valid = false;
                                }
                            }
                        }
                        let (rect, r) = ui.allocate_exact_size(vec2(30., 32.), Sense::click());
                        widgets::plate(ui, &r, 6., false);
                        widgets::label(
                            ui,
                            rect.center(),
                            Align2::CENTER_CENTER,
                            "×",
                            18.,
                            if r.hovered() { theme::ERROR } else { MUTED },
                        );
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                r.enabled(),
                                "Убрать проверку",
                            )
                        });
                        if r.on_hover_text("Убрать проверку").clicked() {
                            remove = Some(i);
                        }
                    });
                    if !compatible {
                        small(
                            ui,
                            "Переменная удалена или сменила тип. Выберите её заново.",
                            12.,
                            AMBER,
                        );
                    }
                    if state
                        .numbers
                        .get(&i)
                        .is_some_and(|s| s.trim().parse::<i64>().is_err())
                    {
                        small(ui, "Введите целое число.", 12., AMBER);
                    }
                    if state.operator == Some(i) {
                        let count = if matches!(rule.value, Value::Flag(_)) {
                            2
                        } else {
                            6
                        };
                        ui.horizontal_wrapped(|ui| {
                            small(ui, "Сравнение", 12., MUTED);
                            for (op, hint) in Operator::ALL
                                .into_iter()
                                .zip([
                                    "Равно",
                                    "Не равно",
                                    "Меньше",
                                    "Меньше или равно",
                                    "Больше",
                                    "Больше или равно",
                                ])
                                .take(count)
                            {
                                if widgets::toggle(ui, op.label(), rule.operator == op)
                                    .on_hover_text(hint)
                                    .clicked()
                                {
                                    rule.operator = op;
                                    state.operator = None;
                                }
                            }
                        });
                    }
                });
            }
        });
    if let Some(i) = remove {
        state.draft.rules.remove(i);
        state.operator = None;
        state.numbers = std::mem::take(&mut state.numbers)
            .into_iter()
            .filter_map(|(j, s)| {
                if i == j {
                    None
                } else {
                    Some((j - usize::from(j > i), s))
                }
            })
            .collect();
    }
    let mut apply = false;
    ui.horizontal(|ui| {
        if widgets::command(ui, Icon::Plus, "Проверка", "Добавить проверку", false).clicked()
        {
            choose = Some(state.draft.rules.len());
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            apply = ui
                .add_enabled_ui(valid, |ui| widgets::action(ui, "Применить", true).clicked())
                .inner;
        });
    });
    if let Some(index) = choose {
        state.choose(index, catalog);
    }
    apply
}
