use super::*;

pub(super) fn fit(ui: &Ui, bounds: Rect, tex: &egui::TextureHandle) {
    let size = tex.resolution_vec2();
    let dest = Rect::from_center_size(bounds.center(), size * (bounds.size() / size).min_elem());
    egui::Image::new((tex.id(), size)).paint_at(ui, dest);
}

fn caption(ui: &mut Ui, field: &Field) {
    let suffix = if field.required { " *" } else { "" };
    ui.label(
        RichText::new(format!("{}{suffix}", field.label))
            .size(14.)
            .color(MUTED),
    )
    .on_hover_text(&field.key);
}

fn choose(
    response: egui::Response,
    row: &mut Record,
    index: usize,
    field: &Field,
    popup: &mut Option<Popup>,
) {
    if let Some(path) = response.dnd_release_payload::<PathBuf>()
        && (field.kind == FieldKind::Asset || files::is_image(&path))
    {
        row.set(&field.key, Value::String(portable(&path)));
    }
    if response.clicked() {
        *popup = Some(Popup::DataAsset(index));
    }
}

fn picture(
    ui: &mut Ui,
    row: &mut Record,
    field: &Field,
    index: usize,
    state: &mut Picture,
    popup: &mut Option<Popup>,
    preview: bool,
) {
    let path = row.text(&field.key).unwrap_or_default().to_owned();
    let width = ui.available_width();
    if !preview {
        caption(ui, field);
    }
    let ratio = state.texture.as_ref().map_or(1., |texture| {
        let size = texture.resolution_vec2();
        size.y / size.x
    });
    let max = if ui.clip_rect().height() < 390. {
        200.
    } else {
        486.
    };
    let h = (width * ratio.clamp(0.65, 1.4)).clamp(144., max);
    let (r, response) = ui.allocate_exact_size(
        vec2(width, h),
        if preview {
            Sense::hover()
        } else {
            Sense::click()
        },
    );
    let painter = ui.painter();
    let empty = path.is_empty();
    if let Some(texture) = &state.texture {
        if ratio > 1.15 {
            widgets::gradient(
                ui,
                r,
                10.,
                [
                    Color32::from_rgb(248, 242, 226),
                    Color32::from_rgb(225, 218, 201),
                    Color32::from_rgb(208, 200, 184),
                ],
            );
            fit(ui, r.shrink(14.), texture);
        } else {
            painter.rect_filled(r, 10., WELL);
            fit(ui, r.shrink(8.), texture);
        }
    } else {
        painter.rect_filled(r, 10., WELL);
        if empty || state.error.is_some() {
            icon::paint(ui, Icon::Picture, MUTED, r.center() - vec2(0., 12.), 30.);
            widgets::label(
                ui,
                r.center() + vec2(0., 22.),
                Align2::CENTER_CENTER,
                if empty {
                    "Нет изображения"
                } else {
                    "Нет файла"
                },
                13.,
                if empty { MUTED } else { theme::ERROR },
            );
        } else {
            egui::Spinner::new().paint_at(ui, Rect::from_center_size(r.center(), Vec2::splat(24.)));
        }
    }
    if preview {
        return;
    }
    let hot = response.hovered()
        || theme::keyboard_focused(ui, &response)
        || response.dnd_hover_payload::<PathBuf>().is_some();
    painter.rect_stroke(
        r,
        10.,
        Stroke::new(if hot { 2. } else { 1. }, if hot { FOCUS } else { EDGE }),
        StrokeKind::Inside,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), &field.label)
    });
    choose(
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Выберите изображение или перетащите файл из проекта"),
        row,
        index,
        field,
        popup,
    );
    ui.horizontal(|ui| {
        let label = if empty {
            "Выбрать"
        } else {
            "Заменить"
        };
        if widgets::command(ui, Icon::Picture, label, "Выбрать изображение", false).clicked()
        {
            *popup = Some(Popup::DataAsset(index));
        }
        if !empty {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_button(ui, Icon::Close, "Убрать изображение из записи").clicked()
                {
                    row.set(&field.key, json!(""));
                }
            });
        }
    });
    if !empty {
        let name = Path::new(&path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        ui.add(egui::Label::new(RichText::new(name).size(12.).color(MUTED)).truncate())
            .on_hover_text(&path);
    }
    if let Some(error) = &state.error {
        ui.colored_label(theme::ERROR, "Выберите другой файл")
            .on_hover_text(error);
    }
}

fn preview(ui: &mut Ui, fields: &[Field], row: &Record, picture: Option<usize>) {
    let heading = fields.iter().position(|f| {
        f.kind == FieldKind::Text && row.text(&f.key).is_some_and(|v| !v.trim().is_empty())
    });
    ui.label(
        RichText::new(title(row, fields))
            .font(widgets::strong(25.))
            .color(TEXT),
    );
    ui.add_space(4.);
    let mut description = false;
    for (i, field) in fields.iter().enumerate() {
        if Some(i) == picture || Some(i) == heading {
            continue;
        }
        let Some(v) = row.values.get(&field.key) else {
            continue;
        };
        if v.as_str() == Some("") {
            continue;
        }
        if field.kind == FieldKind::Multiline && !description {
            description = true;
            ui.label(
                RichText::new(v.as_str().unwrap_or_default())
                    .size(17.)
                    .color(TEXT),
            );
            ui.add_space(12.);
            continue;
        }
        widgets::divider(ui);
        let label = RichText::new(&field.label).size(14.).color(MUTED);
        if let Some(s) = v.as_str() {
            ui.label(label);
            ui.label(RichText::new(s).size(16.).color(TEXT));
        } else {
            ui.horizontal(|ui| {
                ui.set_min_height(26.);
                let width = (ui.available_width() - 128.).max(60.);
                ui.allocate_ui_with_layout(
                    vec2(width, 24.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(egui::Label::new(label).truncate())
                            .on_hover_text(&field.label);
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match field.kind {
                        FieldKind::Color => {
                            let [r, g, b] = rgb(v);
                            ui.monospace(format!("#{r:02X}{g:02X}{b:02X}"));
                            let swatch = ui.allocate_space(Vec2::splat(14.)).1;
                            ui.painter()
                                .rect_filled(swatch, 3., Color32::from_rgb(r, g, b));
                        }
                        FieldKind::Bool => {
                            let yes = v.as_bool().unwrap_or_default();
                            ui.colored_label(
                                if yes { OK } else { TEXT },
                                if yes { "Да" } else { "Нет" },
                            );
                        }
                        _ => {
                            ui.label(
                                RichText::new(v.to_string())
                                    .font(widgets::strong(16.))
                                    .color(FOCUS),
                            );
                        }
                    }
                });
            });
        }
    }
}

fn rgb(value: &Value) -> [u8; 3] {
    std::array::from_fn(|i| value[i].as_u64().unwrap_or_default() as u8)
}

fn cell(ui: &mut Ui, field: &Field, row: &mut Record, index: usize, popup: &mut Option<Popup>) {
    let mut value = row
        .values
        .get(&field.key)
        .cloned()
        .unwrap_or_else(|| field.kind.initial());
    caption(ui, field);
    let id = ui.scope_id().with(&field.key);
    let changed = match field.kind {
        FieldKind::Text | FieldKind::Multiline => {
            let Value::String(s) = &mut value else { return };
            let multiline = field.kind == FieldKind::Multiline;
            let height = if multiline { 156. } else { 38. };
            let r = ui.allocate_space(vec2(ui.available_width(), height)).1;
            let edit = widgets::field(ui, id, r, s, &field.label, 1., multiline);
            crate::mcp::inspect::response(
                ui,
                format_args!("dataset.cell.{}", field.key),
                "field",
                &edit,
            );
            edit.changed()
        }
        FieldKind::Image | FieldKind::Asset => {
            let path = value.as_str().unwrap_or_default();
            ui.horizontal(|ui| {
                let (rect, response) = ui.allocate_exact_size(
                    vec2((ui.available_width() - 38.).max(50.), 34.),
                    Sense::click(),
                );
                widgets::plate(ui, &response, 6., false);
                icon::paint(
                    ui,
                    if field.kind == FieldKind::Image {
                        Icon::Picture
                    } else {
                        Icon::File
                    },
                    FOCUS,
                    rect.left_center() + vec2(14., 0.),
                    16.,
                );
                widgets::clipped(
                    ui,
                    rect.with_min_x(rect.left() + 30.),
                    if path.is_empty() {
                        "Выбрать файл"
                    } else {
                        path
                    },
                    14.,
                    TEXT,
                );
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), &field.label)
                });
                choose(
                    response.on_hover_text(if path.is_empty() {
                        "Выбрать файл"
                    } else {
                        path
                    }),
                    row,
                    index,
                    field,
                    popup,
                );
                if !path.is_empty()
                    && widgets::icon_button(ui, Icon::Close, "Убрать ссылку").clicked()
                {
                    row.set(&field.key, json!(""));
                }
            });
            false
        }
        FieldKind::Integer => {
            let mut n = value.as_i64().unwrap_or_default();
            let response = ui.add_sized(
                [ui.available_width(), 34.],
                egui::DragValue::new(&mut n).speed(1),
            );
            if response.changed() {
                value = json!(n);
            }
            response.changed()
        }
        FieldKind::Number => {
            let mut n = value.as_f64().unwrap_or_default();
            let response = ui.add_sized(
                [ui.available_width(), 34.],
                egui::DragValue::new(&mut n).speed(0.1),
            );
            if response.changed() && n.is_finite() {
                value = json!(n);
            }
            response.changed()
        }
        FieldKind::Bool => {
            let Value::Bool(b) = &mut value else { return };
            ui.horizontal(|ui| {
                let before = *b;
                for (value, name) in [(false, "Нет"), (true, "Да")] {
                    if widgets::toggle(ui, name, *b == value).clicked() {
                        *b = value;
                    }
                }
                before != *b
            })
            .inner
        }
        FieldKind::Color => {
            let mut color = rgb(&value);
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size = vec2(54., 30.);
                let result = ui.color_edit_button_srgb(&mut color);
                let [r, g, b] = color;
                ui.monospace(format!("  #{r:02X}{g:02X}{b:02X}"));
                if result.changed() {
                    value = json!(color);
                }
                result.changed()
            })
            .inner
        }
    };
    if changed {
        row.set(&field.key, value);
    }
    if field.required
        && row
            .values
            .get(&field.key)
            .is_none_or(|v| v.as_str().is_some_and(|s| s.trim().is_empty()))
    {
        ui.colored_label(theme::ERROR, "Заполните обязательное поле");
    }
    ui.add_space(6.);
}

fn form(
    ui: &mut Ui,
    fields: &[Field],
    row: &mut Record,
    picture: Option<usize>,
    popup: &mut Option<Popup>,
) {
    ui.label(RichText::new("ID").color(MUTED).size(14.))
        .on_hover_text("По этому ключу игра находит запись независимо от её места в списке");
    let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
    let r = widgets::field(
        ui,
        ui.scope_id().with("record-id"),
        rect,
        &mut row.id,
        "Уникальный ID",
        1.,
        false,
    );
    crate::mcp::inspect::response(ui, "dataset.id", "field", &r);
    if !astrae_assets::dataset::valid_key(&row.id) {
        ui.colored_label(
            theme::ERROR,
            "Используйте буквы, цифры, точку, дефис или подчёркивание",
        );
    }
    ui.add_space(6.);
    let mut i = 0;
    let small = |k| {
        matches!(
            k,
            FieldKind::Number | FieldKind::Integer | FieldKind::Color | FieldKind::Bool
        )
    };
    while let Some(field) = fields.get(i) {
        if picture == Some(i) {
            i += 1;
        } else if small(field.kind)
            && fields.get(i + 1).is_some_and(|f| small(f.kind))
            && ui.available_width() > 370.
        {
            ui.columns(2, |cols| {
                for (offset, column) in cols.iter_mut().enumerate() {
                    let j = i + offset;
                    column.push_id(&fields[j].key, |ui| cell(ui, &fields[j], row, j, popup));
                }
            });
            i += 2;
        } else {
            ui.push_id(&field.key, |ui| cell(ui, field, row, i, popup));
            i += 1;
        }
    }
}

pub(super) fn show(
    ui: &mut Ui,
    fields: &[Field],
    row: &mut Record,
    state: &mut State,
    assets: &mut Assets,
    popup: &mut Option<Popup>,
) {
    let previewing = state.mode == Mode::Preview;
    let image = picture_field(fields)
        .filter(|&i| !previewing || row.text(&fields[i].key).is_some_and(|s| !s.is_empty()));
    let width = ui.available_width();
    let gap = if width > 720. { 30. } else { 16. };
    let wide = width >= 470.;
    let left = if wide {
        (width * 0.34).clamp(150., 380.)
    } else {
        width
    };
    let right = if image.is_some() && wide {
        width - left - gap
    } else {
        width
    };
    if let Some(i) = image {
        let path = row.text(&fields[i].key).unwrap_or_default();
        state
            .picture
            .request(ui.ctx(), assets.root, path, assets.revision);
    }
    let layout = if wide {
        Layout::left_to_right(Align::Min)
    } else {
        Layout::top_down(Align::Min)
    };
    ui.with_layout(layout, |ui| {
        ui.spacing_mut().item_spacing = vec2(gap, 14.);
        if let Some(i) = image {
            ui.allocate_ui_with_layout(vec2(left, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing = vec2(6., 8.);
                picture(
                    ui,
                    row,
                    &fields[i],
                    i,
                    &mut state.picture,
                    popup,
                    previewing,
                );
            });
        }
        ui.allocate_ui_with_layout(vec2(right, 0.), Layout::top_down(Align::Min), |ui| {
            ui.set_width(right);
            ui.spacing_mut().item_spacing = vec2(8., 8.);
            if previewing {
                preview(ui, fields, row, image);
            } else {
                form(ui, fields, row, image, popup);
            }
        });
    });
}
