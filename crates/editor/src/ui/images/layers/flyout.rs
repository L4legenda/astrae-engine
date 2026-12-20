use super::*;
use crate::components::button::Button;
use LayerAction::*;

fn item(
    ui: &mut Ui,
    doc: &PhotoDocument,
    name: &str,
    action: LayerAction,
    next: &mut Option<LayerAction>,
) {
    let enabled = ux::enabled(action, doc);
    let size = vec2(ui.available_width(), 25.);
    let response = ui.add_enabled(enabled, egui::Button::new(name).frame(false).min_size(size));
    if response.clicked() {
        *next = Some(action);
    }
    response.on_hover_text(ux::action_help(action));
}

impl Inspector {
    pub(super) fn flyout(
        &mut self,
        ui: &Ui,
        panel: Rect,
        doc: &mut PhotoDocument,
        clip: &mut Clipboard,
        notice: &mut Option<String>,
    ) {
        let form = self.form.is_some();
        let category = self.panel.unwrap_or("");
        let options = category == "Параметры слоя";
        let mask = category == "Добавить маску";
        let width: f32 = if form {
            388.
        } else if mask {
            274.
        } else {
            350.
        };
        let width = width.min(ui.ctx().content_rect().width() - 16.);
        let top = panel.top() + 10.;
        let x = panel.right() - 16. - width;
        let point = if mask {
            pos2(x, panel.bottom() - 192.)
        } else if category.is_empty() && !form {
            pos2(
                x,
                self.anchor
                    .unwrap_or(top)
                    .min(panel.bottom() - 414.)
                    .max(top),
            )
        } else {
            pos2(x, top)
        };
        let ctx = ui.ctx();
        let id = ui.scope_id().with((
            "layer-inspector",
            category,
            self.form.as_ref().map(|f| f.command),
        ));
        let mut next = None;
        let picking = self.picking.is_some();
        let any_menu = egui::Popup::is_any_open(ctx);
        let area = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .movable(false)
            .fixed_pos(point)
            .default_width(width)
            .fade_in(false)
            .show(ctx, |ui| {
                let slot = ui.painter().add(egui::Shape::Noop);
                let content = egui::Frame::NONE.inner_margin(17.).show(ui, |ui| {
                    ui.set_width(width - 34.);
                    ui.spacing_mut().item_spacing = vec2(5., if form { 9. } else { 2. });
                    ui.spacing_mut().interact_size.y = 24.;
                    ui.style_mut().override_font_id = Some(FontId::proportional(13.));
                    if let Some(form) = &self.form {
                        ui.label(egui::RichText::new(&form.title).size(16.).color(TEXT));
                    } else {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(if category.is_empty() {
                                    "Действия со слоем"
                                } else {
                                    category
                                })
                                .size(16.)
                                .color(TEXT),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(egui::Button::new("Закрыть · Esc").frame(false))
                                        .clicked()
                                    {
                                        next = Some(Cancel);
                                    }
                                },
                            );
                        });
                        if !category.is_empty() && !mask {
                            item(ui, doc, "Назад к действиям", Category(""), &mut next);
                            ui.add_space(5.);
                        }
                    }
                    let height =
                        (panel.bottom() - point.y - if form { 129. } else { 110. }).max(90.);
                    egui::ScrollArea::vertical()
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if form {
                                if let Some(action) = self.fields(ui) {
                                    next = Some(action);
                                }
                            } else if options {
                                self.properties(ui, doc, &mut next, notice);
                            } else if category == "Вид панели" {
                                ui.label("Размер миниатюр");
                                ui.horizontal_wrapped(|ui| {
                                    for (size, label) in [
                                        (0, "Нет"),
                                        (22, "Мелкие"),
                                        (32, "Средние"),
                                        (48, "Крупные"),
                                    ] {
                                        if ui
                                            .selectable_label(self.tree.pixels == size, label)
                                            .clicked()
                                        {
                                            self.tree.size(size, self.tree.content);
                                        }
                                    }
                                });
                                let mut on = self.tree.content;
                                if ui.checkbox(&mut on, "По границам содержимого").changed()
                                {
                                    self.tree.size(self.tree.pixels, on);
                                }
                            } else if category == "Дополнительно" {
                                self.advanced_menu(ui, doc, &mut next);
                            } else {
                                for (name, cmd) in ux::menu(category) {
                                    let cmd = if matches!(cmd, Command("layer.renameLayer")) {
                                        Rename(doc.active)
                                    } else {
                                        cmd
                                    };
                                    item(ui, doc, name, cmd, &mut next);
                                }
                                if category.is_empty() {
                                    ui.separator();
                                    ui.horizontal(|ui| {
                                        if ui.button("Копировать").clicked() {
                                            next = Some(Copy);
                                        }
                                        if ui
                                            .add_enabled(
                                                !clip.layers.is_empty(),
                                                egui::Button::new("Вставить"),
                                            )
                                            .clicked()
                                        {
                                            next = Some(Paste);
                                        }
                                        if ui.button("Свойства").clicked() {
                                            next = Some(Properties);
                                        }
                                    });
                                }
                            }
                        });
                    if let Some(error) = &self.error {
                        ui.colored_label(ERROR, error);
                    }
                    if let Some(form) = &self.form {
                        ui.horizontal(|ui| {
                            if ux::can_preview(form.command)
                                && ui
                                    .button(if self.preview_enabled {
                                        "Показать до"
                                    } else {
                                        "Показать после"
                                    })
                                    .on_hover_text(ux::action_help(Preview))
                                    .clicked()
                            {
                                next = Some(Preview);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(Button::dialog("Применить", true).size(vec2(94., 28.)))
                                        .clicked()
                                    {
                                        next = Some(Apply);
                                    }
                                    if ui.add(egui::Button::new("Отмена").frame(false)).clicked()
                                    {
                                        next = Some(Cancel);
                                    }
                                },
                            );
                        });
                    }
                });
                let now = ctx.input(|i| i.time);
                let frame = ctx.cumulative_frame_nr();
                let (start, _) = ctx.data_mut(|m| {
                    let (start, last) = m.get_temp::<(f64, u64)>(id).unwrap_or((now, frame));
                    let timing = (if frame > last + 1 { now } else { start }, frame);
                    m.insert_temp(id, timing);
                    timing
                });
                let reveal = ((now - start) as f32 / 0.22).min(1.);
                if reveal < 1. {
                    ctx.request_repaint();
                }
                photo::controls::flyout(ui.painter(), content.response.rect, reveal, slot);
            });
        if let Some((index, picker, original)) = &mut self.picking {
            let mut colors = [*original, [1.; 4]];
            if clip.samples.is_empty() {
                clip.samples = controls::samples();
            }
            if picker.show(ctx, &mut colors, &mut clip.samples) {
                if colors[0] != *original
                    && let Some(field) = self
                        .form
                        .as_mut()
                        .and_then(|form| form.fields.get_mut(*index))
                {
                    field.text = color_hex(colors[0]);
                    field.enabled = true;
                }
                self.picking = None;
            }
        } else if !picking && !any_menu && !egui::Popup::is_any_open(ctx) {
            if ctx.input(|i| {
                i.key_pressed(Key::Escape)
                    || i.pointer.any_pressed()
                        && i.pointer
                            .interact_pos()
                            .is_some_and(|pt| !area.response.rect.contains(pt))
            }) {
                next = Some(Cancel);
            } else if !ctx.text_edit_focused() && form && ctx.input(|i| i.key_pressed(Key::Enter)) {
                next = Some(Apply);
            }
        }
        if let Some(action) = next {
            self.action(ui, doc, clip, action, notice);
            ctx.request_repaint();
        }
        if self.form.is_some() {
            self.update_preview(doc);
        }
    }
    fn advanced_menu(
        &mut self,
        ui: &mut Ui,
        doc: &mut PhotoDocument,
        next: &mut Option<LayerAction>,
    ) {
        ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Поиск по командам")
                .desired_width(f32::INFINITY),
        );
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            for (caption, cmd) in [
                ("Связать или разъединить слои", Quick("layer.linkLayers")),
                ("Выбрать связанные слои", Quick("layer.selectLinkedLayers")),
                ("Сгруппировать выделенные", Quick("layer.groupLayers")),
                ("Разгруппировать", Quick("layer.ungroupLayers")),
                (
                    "Создать смарт-объект",
                    Quick("layer.smartObjects.convertToSmartObject"),
                ),
                (
                    "Редактировать содержимое",
                    Quick("layer.smartObjects.editContents"),
                ),
                ("Растрировать", Quick("layer.rasterize.layer")),
                (
                    "Скопировать стиль",
                    Quick("layer.layerStyle.copyLayerStyle"),
                ),
                ("Вставить стиль", Quick("layer.layerStyle.pasteLayerStyle")),
            ] {
                item(ui, doc, caption, cmd, next);
            }
            ui.separator();
        }
        let sections = [
            ("Коррекция", "layer.newAdjustmentLayer."),
            ("Заливки", "layer.newFillLayer."),
            ("Эффекты слоя", "layer.layerStyle."),
            ("Растровые маски", "layer.layerMask."),
            ("Векторные маски", "layer.vectorMask."),
            ("Смарт-объекты", "layer.smartObjects."),
            ("Смарт-фильтры", "layer.smartFilter."),
            ("Фильтры", "filter."),
            ("Стили", "style.presets."),
            ("Узоры", "pattern."),
            ("Градиенты", "gradient.presets."),
            ("Фигуры", "shape."),
            ("Текст", "type."),
            ("Остальные команды", ""),
        ];
        let mut groups = vec![Vec::new(); sections.len()];
        for spec in catalog::catalog() {
            let name = title(spec.id);
            if !q.is_empty()
                && !name.to_lowercase().contains(&q)
                && !spec.id.to_lowercase().contains(&q)
            {
                continue;
            }
            let n = sections
                .iter()
                .position(|(_, prefix)| spec.id.starts_with(prefix))
                .unwrap();
            groups[n].push((name, spec.id));
        }
        for ((heading, _), items) in sections.into_iter().zip(groups) {
            if items.is_empty() {
                continue;
            }
            let show = |ui: &mut Ui| {
                for (name, id) in items {
                    item(ui, doc, &name, Command(id), next);
                }
            };
            if !q.is_empty() {
                show(ui);
            } else {
                ui.collapsing(heading, show);
            }
        }
    }

    fn properties(
        &mut self,
        ui: &mut Ui,
        doc: &mut PhotoDocument,
        next: &mut Option<LayerAction>,
        notice: &mut Option<String>,
    ) {
        let Some(layer) = doc.active_layer() else {
            ui.label("Выберите слой");
            return;
        };
        let locks = layer.locks;
        ui.horizontal_wrapped(|ui| {
            for (name, key, value) in [
                ("Всё", "all", locks.all),
                ("Прозрачность", "transparency", locks.transparency),
                ("Пиксели", "pixels", locks.pixels),
                ("Положение", "position", locks.position),
            ] {
                if ui
                    .selectable_label(value, format!("{} {name}", if value { "●" } else { "○" }))
                    .on_hover_text(ux::action_help(Lock(key)))
                    .clicked()
                {
                    *next = Some(Lock(key));
                }
            }
        });
        let opacity = layer.opacity;
        let fill = layer.fill_opacity;
        let mut dragging = false;
        for (name, key, value) in [
            ("Непрозрачность", "opacity", opacity),
            ("Заливка", "fill", fill),
        ] {
            let mut current = value * 100.;
            let r = ui.add(
                egui::Slider::new(&mut current, 0.0..=100.)
                    .text(name)
                    .suffix("%")
                    .fixed_decimals(0),
            );
            dragging |= r.dragged() || r.is_pointer_button_down_on();
            if r.changed() {
                let mut params =
                    json!({"layers":doc.selected.iter().map(|id|id.0).collect::<Vec<_>>()});
                params[key] = json!(current / 100.);
                let p = self.property.get_or_insert_with(|| super::Preview {
                    command: "layer.setProps",
                    params: Value::Null,
                    original: doc.begin_move(),
                    revision: doc.revision,
                });
                *notice = doc
                    .preview_layer_command(&mut p.original, p.command, params)
                    .err();
                p.revision = doc.revision;
            }
        }
        if !dragging {
            self.property = None;
        }
        let Some(layer) = doc.active_layer() else {
            return;
        };
        let index = doc.active;
        if matches!(layer.content, LayerContent::Raster(_)) {
            ui.colored_label(MUTED, "Слой рисунка");
        } else if matches!(layer.content, LayerContent::Smart(_)) {
            item(
                ui,
                doc,
                "Изменить содержимое…",
                Quick("layer.smartObjects.editContents"),
                next,
            );
        } else if layer.children().is_none() {
            item(ui, doc, "Параметры содержимого…", Properties, next);
        }
        ui.separator();
        ui.label("Маска · скрыть часть рисунка");
        if layer.mask.is_some() {
            ui.horizontal_wrapped(|ui| {
                for (label, action) in [
                    ("Рисунок", Select(index, false, false)),
                    ("Рисовать по маске", Mask(index)),
                    ("Настроить", Command("layer.layerMask.edit")),
                    ("Показать маску", MaskPreview(false)),
                    ("Наложение", MaskPreview(true)),
                    ("Вкл / выкл", Quick("layer.layerMask.enabled")),
                ] {
                    if ui.button(label).clicked() {
                        *next = Some(action);
                    }
                }
            });
        } else {
            item(ui, doc, "Добавить маску…", Category("Добавить маску"), next);
        }
        ui.separator();
        ui.label("Эффекты");
        for (i, effect) in layer.effects.items.iter().enumerate() {
            let kind = engine::layer_style::kind_of(effect);
            ui.horizontal(|ui| {
                let mut visible = effect.enabled();
                if ui.checkbox(&mut visible, "").changed() {
                    *next = Some(EffectToggle(index, i));
                }
                if ui
                    .button(title(&format!("layer.layerStyle.{kind}")))
                    .clicked()
                {
                    *next = Some(EffectEdit(index, i));
                }
                if ui
                    .small_button("×")
                    .on_hover_text("Удалить эффект")
                    .clicked()
                {
                    *next = Some(EffectRemove(index, i));
                }
            });
        }
        item(ui, doc, "Добавить эффект…", Category("Эффекты"), next);
        ui.separator();
        ui.label("Свет и цвет");
        item(ui, doc, "Добавить коррекцию…", Category("Коррекция"), next);
        item(
            ui,
            doc,
            "Параметры смешивания…",
            Command("layer.layerStyle.blendingOptions"),
            next,
        );
        ui.horizontal(|ui| {
            let mut set = None;
            for value in doc::LabelColor::ALL {
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(16.), Sense::click());
                ui.painter()
                    .circle_filled(rect.center(), 6., tree::mark(value));
                if layer.label == value {
                    ui.painter()
                        .circle_stroke(rect.center(), 7., Stroke::new(1.0_f32, TEXT));
                }
                if response.clicked() {
                    set = Some(value);
                }
            }
            if let Some(value) = set {
                *next = Some(LayerAction::Label(value));
            }
        });
    }
}
