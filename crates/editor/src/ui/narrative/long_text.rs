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
use std::ops::Range;

#[derive(Clone, Copy, PartialEq)]
enum ResultAction {
    Keep,
    Apply,
    Discard,
    Close,
}

pub(super) fn show(
    ctx: &Context,
    tab: &mut StoryTab,
    mut session: Session,
    assets: &mut Assets,
) -> bool {
    let Content::Dialogue(doc) = &tab.content else {
        return false;
    };
    let Some(node) = doc.node(session.node) else {
        return false;
    };
    let speaker = node
        .speaker
        .as_deref()
        .and_then(|path| assets.character(path))
        .map(|c| c.name.as_str())
        .unwrap_or_default();
    let screen = ctx.content_rect().size();
    let tight = screen.y < 480. || screen.x < 660.;
    let margin = if tight { 10 } else { 18 };
    let outer = if session.expanded || tight {
        screen - Vec2::splat(16.)
    } else {
        (screen - Vec2::splat(48.)).min(vec2(952., (screen.y * 0.58).clamp(420., 560.)))
    };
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
        .backdrop_color(Color32::from_rgba_unmultiplied(2, 3, 6, 199))
        .frame(
            Frame::new()
                .stroke(Stroke::new(1.0_f32, widgets::accent(FOCUS, 0.23)))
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
            editor(ui, &mut session, card, node.kind, speaker)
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
            tab.graph.text_edit = Some(session);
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

fn editor(ui: &mut Ui, s: &mut Session, card: Rect, kind: NodeKind, speaker: &str) -> ResultAction {
    let now = ui.input(|i| i.time);
    let tight = card.height() < 420.;
    let gap = if tight { 5. } else { 14. };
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
    if tools::header(ui, s, now, &mut find, shortcuts, kind, speaker) {
        action = ResultAction::Close;
    }
    let foot = card.with_min_y(card.bottom() - 30.);
    let page = card
        .with_min_y(ui.next_widget_position().y)
        .with_max_y(foot.top() - gap);
    let focused = ui.memory(|m| m.has_focus(text_id));
    ui.painter().rect_filled(page, 10., WELL);
    let tools_visible = !s.preview && !(tight && s.find_open);
    let mut top = page.top();
    let valid_size = if tools_visible {
        let bar = page.with_max_y(top + if tight { 36. } else { 48. });
        let radius = egui::CornerRadius {
            nw: 10,
            ne: 10,
            ..Default::default()
        };
        ui.painter()
            .rect_filled(bar, radius, Color32::from_rgb(26, 26, 32));
        ui.painter()
            .hline(bar.x_range(), bar.bottom(), Stroke::new(1.0_f32, EDGE));
        let mut tools = ui.new_child(UiBuilder::new().id_salt("format").max_rect(bar.shrink2(
            vec2(if tight { 5. } else { 10. }, (bar.height() - 30.) * 0.5),
        )));
        top = bar.bottom();
        tools::formatting(&mut tools, s, now, shortcuts)
    } else {
        true
    };
    if valid_size && key(ui, Modifiers::CTRL, Key::Enter) {
        action = ResultAction::Apply;
    }
    let mut hits = Vec::new();
    if s.find_open {
        let mut row = ui.new_child(
            UiBuilder::new()
                .id_salt("search")
                .max_rect(page.shrink2(vec2(8., 0.)).with_min_y(top + 6.)),
        );
        row.spacing_mut().item_spacing.y = 4.;
        hits = search(&mut row, s, now, find);
        top = row.min_rect().bottom() + 6.;
        ui.painter()
            .hline(page.x_range(), top, Stroke::new(1.0_f32, EDGE));
    }
    ui.painter().rect_stroke(
        page,
        10.,
        Stroke::new(
            1.0_f32,
            if focused {
                widgets::accent(FOCUS, 0.36)
            } else {
                EDGE
            },
        ),
        StrokeKind::Inside,
    );
    let area = page.with_min_y(top);
    let pad: f32 = if tight { 9. } else { 24. };
    let inside = area.shrink2(vec2(pad.max((area.width() - 800.) * 0.5), pad));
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
                    body(ui, s, now, text_id, &hits);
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
    } else if notice.width() < 260. {
        format!("Символов  {}", s.draft.text.chars().count())
    } else {
        format!(
            "Слов  {}     ·     Символов  {}",
            s.draft.text.split_whitespace().count(),
            s.draft.text.chars().count()
        )
    };
    widgets::clipped(ui, notice, &summary, 12., color);
    action
}

fn search(ui: &mut Ui, s: &mut Session, now: f64, focus: bool) -> Vec<Range<usize>> {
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
    let replacement = |ui: &mut Ui, s: &mut Session, hits: &mut Vec<Range<usize>>| {
        let count = hits.len();
        let w = if narrow {
            ui.available_width() - 212.
        } else {
            input_width
        };
        input(ui, replace, &mut s.replacement, "Заменить на", w, true);
        let one = tool(ui, "Заменить", false, count > 0).clicked() || enter_replace && count > 0;
        let all = tool(ui, "Заменить все", false, count > 0).clicked();
        if one || all {
            s.replace_matches(all, now);
            *hits = matches(&s.draft.text, &s.search, s.match_case);
        }
    };
    let mut hits = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let rect = ui.allocate_space(vec2(input_width, 30.)).1;
            let find = widgets::search(ui, query, rect, &mut s.search, "Найти в тексте");
            if focus {
                find.request_focus();
            }
            let mut hits = matches(&s.draft.text, &s.search, s.match_case);
            let count = hits.len();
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
                hits = matches(&s.draft.text, &s.search, s.match_case);
            }
            if !narrow {
                replacement(ui, s, &mut hits);
            }
            if widgets::icon_button(ui, Icon::Close, "Закрыть поиск · Esc").clicked() {
                s.find_open = false;
                s.rewrite_fields = true;
                hits.clear();
            }
            hits
        })
        .inner;
    if narrow && s.find_open {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            replacement(ui, s, &mut hits);
        });
    }
    hits
}

// Paint hits on the temporary layout only. A match may cross several styles.
fn highlight_hits(
    job: &mut egui::text::LayoutJob,
    hits: &[Range<usize>],
    selection: &Range<usize>,
) {
    let mut hits = hits
        .iter()
        .filter(|r| selection.is_empty() || r.end <= selection.start || r.start >= selection.end)
        .peekable();
    for mut section in std::mem::take(&mut job.sections) {
        while !section.byte_range.is_empty()
            && let Some(hit) = hits.peek()
        {
            if hit.end <= section.byte_range.start.0 {
                hits.next();
                continue;
            }
            if hit.start >= section.byte_range.end.0 {
                break;
            }
            if section.byte_range.start.0 < hit.start {
                let mut before = section.clone();
                before.byte_range.end = hit.start.into();
                job.sections.push(before);
                section.byte_range.start = hit.start.into();
            }
            let mut marked = section.clone();
            marked.byte_range.end = hit.end.min(section.byte_range.end.0).into();
            marked.format.background = Color32::from_rgb(79, 58, 34);
            section.byte_range.start = marked.byte_range.end;
            job.sections.push(marked);
        }
        if !section.byte_range.is_empty() {
            job.sections.push(section);
        }
    }
}

fn body(ui: &mut Ui, s: &mut Session, now: f64, id: Id, hits: &[Range<usize>]) {
    let mut next = s.draft.clone();
    let align = text_align(&next.format);
    let background = ui.painter().add(egui::Shape::Noop);
    let mut unselected = None;
    let mut layout = |ui: &Ui, buffer: &dyn egui::TextBuffer, width: f32| {
        let mut job = edit_layout(buffer.as_str(), &s.draft.format, &s.draft.spans, 1., width);
        if !hits.is_empty() && buffer.as_str() == s.draft.text {
            highlight_hits(&mut job, hits, &s.draft.selection);
        }
        let galley = ui.painter().layout_job(job);
        unselected = Some(galley.clone());
        galley
    };
    let mut field = TextEdit::multiline(&mut next.text)
        .layouter(&mut layout)
        .hint_text(
            RichText::new("Введите текст…")
                .size(next.format.font_size)
                .color(MUTED),
        )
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
    if s.rewrite_fields && ui.is_enabled() {
        let cursor = |byte| CCursor::new(next.text[..byte].chars().count());
        let start = cursor(next.selection.start);
        let end = cursor(next.selection.end);
        field
            .state
            .cursor
            .set_char_range(Some(CCursorRange::two(start, end)));
        field.state.store(ui.ctx(), field.response.id);
        if !s.find_open && !ui.ctx().text_edit_focused() {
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
