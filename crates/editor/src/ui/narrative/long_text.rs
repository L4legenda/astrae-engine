//! Full text editor. Edits only reach the graph through Apply.
mod color;
mod tools;
use super::*;
use crate::editor::narrative::text::{Input, Session, matches, toggle_list};
use egui::{
    Align2, Context, Id, Key, Modifiers, Response, Sense, StrokeKind, TextEdit, Vec2,
    text::{CCursor, CCursorRange},
    vec2,
};

#[derive(Clone, Copy, PartialEq)]
enum ResultAction {
    Keep,
    Apply,
    Discard,
    Close,
}

pub(super) fn show(ctx: &Context, tab: &mut StoryTab, mut session: Session) -> bool {
    let screen = ctx.content_rect().size();
    let tight = screen.y < 480. || screen.x < 660.;
    let margin = if tight { 10 } else { 20 };
    let outer = (screen - Vec2::splat(if tight { 16. } else { 44. })).min(vec2(1100., 850.));
    let inner = (outer - Vec2::splat(2. + 2. * f32::from(margin))).max(vec2(180., 100.));
    let id = Id::unique(("dialogue-text", tab.id, session.node));
    let picking = session.color.is_some();
    let confirming = session.confirm;
    let modal = egui::Modal::new(id)
        .area(
            egui::Modal::default_area(id)
                .default_size(outer)
                .fade_in(false),
        )
        .backdrop_color(Color32::from_rgba_unmultiplied(2, 3, 6, 227))
        .frame(
            Frame::new()
                .stroke(Stroke::new(1.0_f32, widgets::accent(FOCUS, 0.65)))
                .corner_radius(16.)
                .inner_margin(margin),
        )
        .show(ctx, |ui| {
            ui.set_width(inner.x);
            ui.set_height(inner.y);
            let card = Rect::from_min_size(ui.next_widget_position(), inner);
            widgets::gradient(ui, card.expand(f32::from(margin)), 15., theme::PANEL_STOPS);
            if picking || confirming {
                ui.disable();
                ui.set_opacity(1.);
            }
            editor(ui, &mut session, card)
        });
    let mut action = modal.inner;
    if picking {
        color::show(ctx, id.with("color"), &mut session);
    } else if confirming {
        action = confirmation(ctx, id.with("confirm"), &mut session);
    }
    if modal.backdrop_response.clicked() && !picking && !modal.any_popup_open && !confirming {
        action = ResultAction::Close;
    }
    let exit = session.exiting;
    match action {
        ResultAction::Apply => {
            tab.apply_text(session);
            exit
        }
        ResultAction::Discard => exit,
        ResultAction::Close if !session.dirty() => exit,
        _ => {
            if action == ResultAction::Close {
                session.confirm = true;
            }
            tab.text_edit = Some(session);
            false
        }
    }
}

fn key(ui: &Ui, m: Modifiers, k: Key) -> bool {
    ui.is_enabled() && !egui::Popup::is_any_open(ui.ctx()) && ui.input_mut(|i| i.consume_key(m, k))
}

fn tool(ui: &mut Ui, label: &str, on: bool, enabled: bool) -> Response {
    let (id, r) = ui.allocate_space(vec2(widgets::width(ui, label, 12.), 30.));
    let response = ui.interact(
        r,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let color = if enabled {
        widgets::selection(ui, &response, on, 1.)
    } else {
        theme::DISABLED_TEXT
    };
    widgets::label(ui, r.center(), Align2::CENTER_CENTER, label, 12., color);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response
}

fn input(
    ui: &mut Ui,
    id: Id,
    value: &mut String,
    hint: &str,
    width: f32,
    enabled: bool,
) -> Response {
    let (_, rect) = ui.allocate_space(vec2(width, 30.));
    let mut field = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(id));
    if !enabled {
        field.disable();
    }
    widgets::field(&mut field, id, rect, value, hint, 1., false)
}

fn confirmation(ctx: &Context, id: Id, s: &mut Session) -> ResultAction {
    let mut result = ResultAction::Keep;
    let width = (ctx.content_rect().width() - 48.).clamp(260., 460.);
    let dialog = egui::Modal::new(id)
        .area(
            egui::Modal::default_area(id)
                .default_width(width + 34.)
                .fade_in(false),
        )
        .frame(
            Frame::new()
                .fill(PANEL)
                .inner_margin(16)
                .corner_radius(14.)
                .stroke(Stroke::new(1.0_f32, widgets::accent(FOCUS, 0.4))),
        )
        .backdrop_color(Color32::from_black_alpha(180))
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(6., 12.);
            widgets::heading(ui, "Применить изменения текста?");
            ui.label(
                RichText::new("Если их сбросить, в ноде останется прежний текст.")
                    .size(14.)
                    .color(MUTED),
            );
            ui.horizontal_wrapped(|ui| {
                if widgets::action(ui, "К тексту", false).clicked() {
                    s.confirm = false;
                }
                if widgets::action(ui, "Сбросить изменения", false).clicked() {
                    result = ResultAction::Discard;
                }
                if widgets::action(ui, "Применить", true).clicked()
                    || key(ui, Modifiers::CTRL, Key::Enter)
                {
                    result = ResultAction::Apply;
                }
            });
        });
    if dialog.should_close() || !s.confirm {
        s.confirm = false;
        s.exiting = false;
        s.rewrite_fields = true;
        return ResultAction::Keep;
    }
    result
}

fn editor(ui: &mut Ui, s: &mut Session, card: Rect) -> ResultAction {
    let now = ui.input(|i| i.time);
    let tight = card.height() < 420.;
    let gap = if tight { 5. } else { 10. };
    ui.spacing_mut().item_spacing = vec2(6., gap);
    let mut action = ResultAction::Keep;
    if key(ui, Modifiers::NONE, Key::Escape) {
        if s.find_open {
            s.find_open = false;
            s.rewrite_fields = true;
        } else if s.preview {
            s.preview = false;
            s.rewrite_fields = true;
        } else {
            action = ResultAction::Close;
        }
    }
    let mut find = key(ui, Modifiers::CTRL, Key::F) || key(ui, Modifiers::CTRL, Key::H);
    if find {
        s.find_open = true;
        s.preview = false;
    }
    let text_id = ui.scope_id().with("rich-text");
    let shortcuts = !ui.ctx().text_edit_focused() || ui.memory(|m| m.has_focus(text_id));
    if tools::header(ui, s, now, &mut find, shortcuts) {
        action = ResultAction::Close;
    }
    let valid_size =
        s.preview || (tight && s.find_open) || tools::formatting(ui, s, now, shortcuts);
    if valid_size && key(ui, Modifiers::CTRL, Key::Enter) {
        action = ResultAction::Apply;
    }
    if s.find_open {
        search(ui, s, now, find);
    }
    let foot = card.with_min_y(card.bottom() - 30.);
    let area = card
        .with_min_y(ui.next_widget_position().y)
        .with_max_y(foot.top() - gap);
    let pad = if tight { 8. } else { 18. };
    let inside = area.shrink(pad);
    let focused = ui.memory(|m| m.has_focus(text_id));
    ui.painter().rect(
        area,
        10.,
        WELL,
        Stroke::new(
            1.0_f32,
            if focused {
                widgets::accent(FOCUS, 0.48)
            } else {
                EDGE
            },
        ),
        StrokeKind::Inside,
    );
    if inside.is_positive() {
        let background = ui.interact(area, text_id.with("background"), Sense::CLICK);
        let mut field = ui.new_child(UiBuilder::new().id_salt("body").max_rect(inside));
        field.set_clip_rect(inside.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt(s.preview)
            .auto_shrink([false, false])
            .max_height(inside.height())
            .show(&mut field, |ui| {
                if s.preview {
                    ui.add(
                        egui::Label::new(formatted(
                            &s.draft.text,
                            &s.draft.format,
                            &s.draft.spans,
                            1.,
                            usize::MAX,
                        ))
                        .wrap(),
                    );
                } else {
                    if background.on_hover_cursor(egui::CursorIcon::Text).clicked() {
                        ui.memory_mut(|m| m.request_focus(text_id));
                    }
                    body(ui, s, now, text_id);
                }
            });
    }
    let mut buttons = ui.new_child(
        UiBuilder::new()
            .id_salt("footer")
            .max_rect(foot)
            .layout(Layout::right_to_left(Align::Center)),
    );
    if buttons
        .add_enabled_ui(valid_size, |ui| {
            widgets::action(ui, "Применить · Ctrl+Enter", true)
        })
        .inner
        .clicked()
    {
        action = ResultAction::Apply;
    }
    if widgets::action(&mut buttons, "Отмена", false).clicked() {
        action = ResultAction::Close;
    }
    let notice = foot.with_max_x(buttons.next_widget_position().x - 4.);
    let mut color = MUTED;
    let summary = if !valid_size {
        color = theme::ERROR;
        "Размер от 8 до 72".into()
    } else if !s.draft.selection.is_empty() && !s.preview {
        color = FOCUS;
        format!(
            "Выделено {}",
            s.draft.text[s.draft.selection.clone()].chars().count()
        )
    } else if notice.width() < 300. {
        format!("Символов {}", s.draft.text.chars().count())
    } else {
        format!(
            "Символов {}    ·    Слов {}    ·    Строк {}",
            s.draft.text.chars().count(),
            s.draft.text.split_whitespace().count(),
            s.draft.text.split('\n').count()
        )
    };
    widgets::clipped(ui, notice, &summary, 12., color);
    action
}

fn search(ui: &mut Ui, s: &mut Session, now: f64, focus: bool) {
    let narrow = ui.available_width() < 800.;
    let input_width = if narrow {
        (ui.available_width() - 237.).max(100.)
    } else {
        ((ui.available_width() - 456.) * 0.5).min(295.)
    };
    let query = ui.scope_id().with("query");
    let replace = ui.scope_id().with("replacement");
    let enter_find = ui.memory(|m| m.has_focus(query)) && key(ui, Modifiers::NONE, Key::Enter);
    let enter_replace = ui.memory(|m| m.has_focus(replace)) && key(ui, Modifiers::NONE, Key::Enter);
    let mut count = 0;
    let replacement = |ui: &mut Ui, s: &mut Session, count: usize| {
        let w = if narrow {
            ui.available_width() - 212.
        } else {
            input_width
        };
        input(ui, replace, &mut s.replacement, "Заменить на", w, true);
        if tool(ui, "Заменить", false, count > 0).clicked() || enter_replace && count > 0 {
            s.replace_matches(false, now);
        }
        if tool(ui, "Заменить все", false, count > 0).clicked() {
            s.replace_matches(true, now);
        }
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let rect = ui.allocate_space(vec2(input_width, 30.)).1;
        let find = widgets::search(ui, query, rect, &mut s.search, "Найти в тексте");
        if focus {
            find.request_focus();
        }
        let hits = matches(&s.draft.text, &s.search, s.match_case);
        count = hits.len();
        let current = hits.iter().position(|range| range == &s.draft.selection);
        let label = current.map_or_else(
            || format!("Всего {count}"),
            |i| format!("{} / {count}", i + 1),
        );
        let (r, _) = ui.allocate_exact_size(vec2(68., 30.), Sense::hover());
        widgets::clipped(
            ui,
            r,
            &label,
            12.,
            if count == 0 && !s.search.is_empty() {
                AMBER
            } else {
                MUTED
            },
        );
        if tool(ui, "↑", false, count > 0)
            .on_hover_text("Предыдущее совпадение · Shift+F3")
            .clicked()
            || key(ui, Modifiers::SHIFT, Key::F3)
        {
            s.find(true);
        }
        if tool(ui, "↓", false, count > 0)
            .on_hover_text("Следующее совпадение · F3")
            .clicked()
            || key(ui, Modifiers::NONE, Key::F3)
            || enter_find
        {
            s.find(false);
        }
        if tool(ui, "Aa", s.match_case, true)
            .on_hover_text("Учитывать регистр")
            .clicked()
        {
            s.match_case = !s.match_case;
        }
        if !narrow {
            replacement(ui, s, count);
        }
        if widgets::icon_button(ui, Icon::Close, "Закрыть поиск · Esc").clicked() {
            s.find_open = false;
            s.rewrite_fields = true;
        }
    });
    if narrow && s.find_open {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            replacement(ui, s, count);
        });
    }
}

fn body(ui: &mut Ui, s: &mut Session, now: f64, id: Id) {
    let mut next = s.draft.clone();
    let align = match next.format.alignment {
        TextAlign::Right => Align::RIGHT,
        TextAlign::Center => Align::Center,
        _ => Align::LEFT,
    };
    let background = ui.painter().add(egui::Shape::Noop);
    let mut unselected = None;
    // Keep markup visible while editing, so egui cursor indices stay aligned.
    let mut layout = |ui: &Ui, buffer: &dyn egui::TextBuffer, width: f32| {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = width;
        job.halign = align;
        job.justify = s.draft.format.alignment == TextAlign::Justified;
        let value = buffer.as_str();
        for span in text::runs(value, &s.draft.format, &s.draft.spans) {
            job.append(
                &value[span.start..span.end],
                0.,
                run_format(&span.format, &s.draft.format, 1.),
            );
        }
        let galley = ui.painter().layout_job(job);
        unselected = Some(galley.clone());
        galley
    };
    let mut field = TextEdit::multiline(&mut next.text)
        .layouter(&mut layout)
        .id(id)
        .frame(Frame::NONE)
        .align(Align2([align, Align::Min]))
        .min_size(vec2(ui.available_width(), ui.available_height().max(20.)))
        .desired_rows(1)
        .desired_width(f32::INFINITY)
        .show(ui);
    if next.text != s.draft.text {
        next.spans = text::remap(&s.draft.text, &next.text, &next.format, &next.spans);
        s.rewrite_fields = false;
    }
    if s.rewrite_fields {
        let cursor = |byte| CCursor::new(next.text[..byte].chars().count());
        let start = cursor(next.selection.start);
        let end = cursor(next.selection.end);
        field
            .state
            .cursor
            .set_char_range(Some(CCursorRange::two(start, end)));
        field.state.store(ui.ctx(), field.response.id);
        if ui.is_enabled() && !s.find_open && !ui.ctx().text_edit_focused() {
            field.response.request_focus();
        }
        let rect = field
            .galley
            .pos_from_cursor(end)
            .translate(field.galley_pos.to_vec2());
        ui.scroll_to_rect(rect, None);
        ui.ctx().request_repaint();
        s.rewrite_fields = false;
    } else if field.response.has_focus()
        && let Some(range) = field.cursor_range
    {
        let chars = range.as_sorted_char_range();
        let byte = |at| {
            next.text
                .char_indices()
                .nth(at)
                .map_or(next.text.len(), |(i, _)| i)
        };
        next.selection = byte(chars.start.0)..byte(chars.end.0);
    }
    if !next.selection.is_empty()
        && let Some(original) = unselected
    {
        // TextEdit tints all selected glyphs with one colour. Keep its native
        // editing, IME and cursor, but use the original coloured glyphs.
        let layer = ui.layer_id();
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(layer);
            for index in background.0 + 1..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(index), |item| {
                    if let egui::Shape::Text(t) = &mut item.shape
                        && std::sync::Arc::ptr_eq(&t.galley, &field.galley)
                    {
                        t.galley = original.clone();
                    }
                });
            }
        });
        // Keep the selection visible when focus moves to search or a colour input.
        let origin = field.galley_pos.to_vec2() - vec2(original.rect.left(), 0.);
        let at =
            |byte| original.layout_from_cursor(CCursor::new(next.text[..byte].chars().count()));
        let (from, to) = (at(next.selection.start), at(next.selection.end));
        let mut shapes = vec![];
        for index in from.row..=to.row {
            let Some(row) = original.rows.get(index) else {
                continue;
            };
            let r = row.rect().translate(origin);
            let x0 = if index == from.row {
                r.left() + row.x_offset(from.column)
            } else {
                r.left()
            };
            let x1 = if index == to.row {
                r.left() + row.x_offset(to.column)
            } else {
                r.right()
            };
            let selection = r
                .with_min_x(x0)
                .with_max_x(x1)
                .intersect(field.text_clip_rect);
            if selection.is_positive() {
                shapes.push(egui::Shape::rect_filled(
                    selection,
                    0.,
                    Color32::from_rgb(115, 94, 65),
                ));
            }
        }
        ui.painter().set(background, egui::Shape::Vec(shapes));
    }
    s.edit(next, Some(Input::Body), now);
}
