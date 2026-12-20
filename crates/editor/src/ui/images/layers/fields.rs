//! Native inspector controls generated from the layer engine schema.
use super::*;
fn caption(form: &Form, field: &forms::Field) -> String {
    if let Some((_, axis)) = ux::balance_axis(form, &field.key) {
        return ["Голубой ↔ красный", "Пурпурный ↔ зелёный", "Жёлтый ↔ синий"][axis].into();
    }
    if form.adjustment() == Some("levels") {
        match field.key.as_str() {
            "/inBlack" => return "Чёрная точка".into(),
            "/inWhite" => return "Белая точка".into(),
            "/outBlack" => return "Выходной чёрный".into(),
            "/outWhite" => return "Выходной белый".into(),
            _ => {}
        }
    }
    if field.key.rsplit('/').next() == Some("angle")
        && (form.command.ends_with("Shadow")
            || form.command.ends_with("bevelEmboss")
            || form.effect.is_some_and(|i| {
                matches!(
                    form.params["effects"][i]["kind"].as_str(),
                    Some("dropShadow" | "innerShadow" | "bevelEmboss")
                )
            }))
    {
        return "Направление света, °".into();
    }
    if field.key.rsplit('/').next() == Some("size") {
        let kind = form
            .effect
            .and_then(|index| form.params["effects"][index]["kind"].as_str())
            .unwrap_or_else(|| form.command.rsplit('.').next().unwrap_or_default());
        match kind {
            "stroke" => return "Толщина обводки, пикс.".into(),
            "dropShadow" | "innerShadow" | "outerGlow" | "innerGlow" => {
                return "Размытие края, пикс.".into();
            }
            _ => {}
        }
    }
    if form.effect.is_some() {
        field
            .label
            .split_once(" · ")
            .map_or(field.label.as_str(), |(_, label)| label)
            .into()
    } else {
        field.label.clone()
    }
}

fn parameter(
    ui: &mut Ui,
    name: &str,
    field: &mut forms::Field,
    (lo, hi, step): (f64, f64, f64),
    axis: Option<usize>,
) {
    let Ok(mut value) = field.text.parse::<f64>() else {
        ui.horizontal(|ui| {
            ui.label(name).on_hover_text(ux::field_help(&field.key));
            if ui
                .add(egui::TextEdit::singleline(&mut field.text).desired_width(104.))
                .changed()
            {
                field.enabled = true;
            }
        });
        return;
    };
    let original = value;
    let width = ui.available_width();
    let (header, _) = ui.allocate_exact_size(vec2(width, 23.), Sense::hover());
    let text = Rect::from_min_max(header.min, header.max - vec2(101., 0.));
    label(
        &ui.painter_at(text),
        text.left_center(),
        Align2::LEFT_CENTER,
        name,
        12.,
        TEXT,
    );
    ui.interact(text, ui.scope_id().with("name"), Sense::hover())
        .on_hover_text(ux::field_help(&field.key));
    let end = header.right_top();
    if button(
        ui,
        Rect::from_min_size(end - vec2(101., 0.), Vec2::splat(22.)),
        "minus",
        "−",
        false,
    )
    .clicked()
    {
        value -= step;
    }
    let rect = Rect::from_min_size(end - vec2(77., 0.), vec2(51., 23.));
    ui.put(
        rect,
        egui::DragValue::new(&mut value)
            .speed(step)
            .range(lo..=hi)
            .max_decimals(if step < 1. { 3 } else { 1 }),
    );
    if button(
        ui,
        Rect::from_min_size(end - vec2(23., 0.), Vec2::splat(22.)),
        "plus",
        "+",
        false,
    )
    .clicked()
    {
        value += step;
    }
    let (rect, r) = ui.allocate_exact_size(vec2(width, 18.), Sense::click_and_drag());
    let bar = rect.shrink2(vec2(7., 6.5));
    let span = (hi - lo).max(1e-7);
    if r.has_focus() {
        lock_arrows(ui, &r);
        value += ui.input(|i| {
            let plus = i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::ArrowUp);
            let minus = i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::ArrowDown);
            (f64::from(plus) - f64::from(minus)) * step * if i.modifiers.shift { 10. } else { 1. }
        });
    }
    if (r.is_pointer_button_down_on() || r.clicked() || r.drag_stopped())
        && let Some(pt) = r.interact_pointer_pos()
    {
        let t = ((pt.x - bar.left()) / bar.width()).clamp(0., 1.);
        value = ((lo + span * t as f64) / step).round() * step;
    }
    value = value.clamp(lo, hi);
    if (value - original).abs() > 0.00000001 {
        field.text = format!("{value:.4}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string();
        field.enabled = true;
    }
    let p = ui.painter();
    let neutral = bar.left() + bar.width() * (-lo / span).clamp(0., 1.) as f32;
    let x = bar.left() + bar.width() * ((value - lo) / span) as f32;
    let short = field.key.rsplit('/').next().unwrap_or_default();
    let colors = if let Some(axis) = axis {
        Some(
            [
                [
                    Color32::from_rgb(20, 222, 221),
                    Color32::from_rgb(234, 48, 46),
                ],
                [
                    Color32::from_rgb(222, 36, 213),
                    Color32::from_rgb(34, 196, 89),
                ],
                [
                    Color32::from_rgb(243, 228, 32),
                    Color32::from_rgb(48, 95, 250),
                ],
            ][axis],
        )
    } else if matches!(
        short,
        "inBlack" | "inWhite" | "outBlack" | "outWhite" | "brightness" | "lightness"
    ) {
        Some([Color32::BLACK, Color32::WHITE])
    } else {
        None
    };
    photo::controls::parameter(
        p,
        bar.expand2(vec2(0., 5.)),
        (x - bar.left()) / bar.width(),
        (neutral - bar.left()) / bar.width(),
        short == "hue",
        colors,
    );
    p.circle(
        pos2(x, bar.center().y),
        6.,
        WELL,
        Stroke::new(2.0_f32, if r.hovered() { TEXT } else { FOCUS }),
    );
    r.widget_info(|| egui::WidgetInfo::slider(r.enabled(), value, name));
    keyboard_ring(ui, &r);
    r.on_hover_text(ux::field_help(&field.key));
}

enum ListEdit {
    Expand(usize),
    Size(usize, bool),
    Reorder(usize, i8),
}

impl Inspector {
    pub(super) fn fields(&mut self, ui: &mut Ui) -> Option<LayerAction> {
        let form = self.form.as_mut()?;
        let mut next = None;
        let mut change = None;
        let has_primary = form.fields.iter().any(|f| ux::primary(form, &f.key));
        if form.adjustment() == Some("colorBalance") {
            ui.horizontal(|ui| {
                for (i, (_, label)) in ux::TONES.iter().enumerate() {
                    ui.selectable_value(&mut self.balance_tone, i, *label);
                }
            });
        }
        let mut hidden = false;
        for index in 0..form.fields.len() {
            let field = &form.fields[index];
            if !form.stroke_field_visible(&field.key)
                || form
                    .effect
                    .is_some_and(|n| !field.key.starts_with(&format!("/effects/{n}/")))
            {
                continue;
            }
            let axis = ux::balance_axis(form, &field.key);
            if axis.is_some_and(|(tone, _)| tone != self.balance_tone) {
                continue;
            }
            if has_primary && !ux::primary(form, &field.key) {
                hidden = true;
                if !self.advanced {
                    continue;
                }
            }
            let name = caption(form, field);
            let range = ux::number(form, index);
            let field = &mut form.fields[index];
            ui.push_id(("field", index), |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                let hint = ux::field_help(&field.key);
                match &field.kind {
                    FieldKind::Number => {
                        if let Some(range) = range {
                            parameter(ui, &name, field, range, axis.map(|a| a.1));
                        }
                    }
                    FieldKind::Choice(choices) => {
                        let mut choice = None;
                        if choices.iter().all(Value::is_boolean) {
                            let mut checked = field.text == "true";
                            if ui
                                .checkbox(&mut checked, name)
                                .on_hover_text(hint)
                                .changed()
                            {
                                choice = choices.iter().position(|v| v.as_bool() == Some(checked));
                            }
                        } else {
                            ui.label(name).on_hover_text(hint);
                            egui::ComboBox::from_id_salt(index)
                                .width(ui.available_width() - 3.)
                                .selected_text(ux::choice(&field.text))
                                .show_ui(ui, |ui| {
                                    for (i, opt) in choices.iter().enumerate() {
                                        let text = opt
                                            .as_str()
                                            .map(str::to_string)
                                            .unwrap_or_else(|| opt.to_string());
                                        if ui
                                            .selectable_label(text == field.text, ux::choice(&text))
                                            .clicked()
                                        {
                                            choice = Some(i);
                                        }
                                    }
                                });
                        }
                        if let Some(n) = choice {
                            field.choose(n);
                        }
                    }
                    FieldKind::Text => {
                        ui.label(name).on_hover_text(hint);
                        let response = if field.key == "text" || field.key == "/text" {
                            ui.add(
                                egui::TextEdit::multiline(&mut field.text)
                                    .desired_rows(3)
                                    .desired_width(f32::INFINITY),
                            )
                        } else {
                            ui.add(
                                egui::TextEdit::singleline(&mut field.text)
                                    .desired_width(f32::INFINITY),
                            )
                        };
                        if response.changed() {
                            field.enabled = true;
                        }
                    }
                    FieldKind::Color => {
                        ui.label(name).on_hover_text(hint);
                        let rgba = parse_color(&field.text).unwrap_or([0., 0., 0., 1.]);
                        let (area, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
                        let r = box_at(ui, area, "field-color", false);
                        ui.painter().rect(
                            Rect::from_min_size(area.min + vec2(7., 4.), vec2(27., 22.)),
                            3.,
                            palette::color(rgba),
                            Stroke::new(1.0_f32, TEXT),
                            StrokeKind::Inside,
                        );
                        label(
                            ui.painter(),
                            area.left_center() + vec2(42., 0.),
                            Align2::LEFT_CENTER,
                            &color_hex(rgba),
                            12.,
                            TEXT,
                        );
                        icon::paint(
                            ui,
                            Icon::Down,
                            MUTED,
                            area.right_center() - vec2(14., 0.),
                            14.,
                        );
                        if r.clicked() {
                            self.picking = Some((index, palette::Picker::new(0, rgba), rgba));
                        }
                    }
                    FieldKind::List(_) => {
                        ui.horizontal(|ui| {
                            ui.label(name);
                            for (button, add) in [("+", true), ("−", false)] {
                                if ui.small_button(button).clicked() {
                                    change = Some(ListEdit::Size(index, add));
                                }
                            }
                        });
                    }
                    FieldKind::Item { .. } => {
                        ui.horizontal(|ui| {
                            ui.colored_label(FOCUS, name);
                            for (caption, step) in [("↑", -1), ("↓", 1), ("Удалить", 0)]
                            {
                                if ui.small_button(caption).clicked() {
                                    change = Some(ListEdit::Reorder(index, step));
                                }
                            }
                        });
                    }
                    FieldKind::Compound(_) => {
                        if ui.button(format!("Настроить · {name}")).clicked() {
                            change = Some(ListEdit::Expand(index));
                        }
                    }
                }
            });
        }
        if let Some(edit) = change {
            self.error = match edit {
                ListEdit::Expand(i) => form.complex(i),
                ListEdit::Size(i, add) => form.array(i, add),
                ListEdit::Reorder(i, step) => form.list_edit(i, step),
            }
            .err();
        }
        if (hidden || form.command.starts_with("layer.layerStyle."))
            && ui
                .selectable_label(self.advanced, "Дополнительные настройки")
                .on_hover_text(ux::action_help(LayerAction::Advanced))
                .clicked()
        {
            next = Some(LayerAction::Advanced);
        }
        if self.advanced
            && form
                .command
                .strip_prefix("layer.layerStyle.")
                .is_some_and(|s| engine::layer_style::effect_from_params(s, &json!({})).is_some())
        {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Сделать стандартными").clicked() {
                    next = Some(LayerAction::SaveEffectDefault);
                }
                if ui.button("Вернуть значения").clicked() {
                    next = Some(LayerAction::ResetEffectDefault);
                }
            });
        }
        next
    }
}
