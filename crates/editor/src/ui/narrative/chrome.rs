//! Commands and status stay on screen even when a large graph is zoomed out.
use super::*;
use crate::components::{icon, menu};
use egui::{Align2, Sense, vec2};

fn split(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(13., 20.), Sense::hover());
    ui.painter()
        .vline(r.center().x, r.y_range(), Stroke::new(1.0_f32, EDGE));
}

fn history(ui: &mut Ui, tab: &mut StoryTab) {
    for (redo, symbol, hint) in [
        (false, Icon::Undo, "Отменить · Ctrl+Z"),
        (true, Icon::Redo, "Повторить · Ctrl+Shift+Z"),
    ] {
        let enabled = tab.has_history(redo);
        let button = ui
            .add_enabled_ui(enabled, |ui| widgets::icon_button(ui, symbol, hint))
            .inner
            .on_disabled_hover_text(hint);
        crate::mcp::inspect::response(
            ui,
            if redo { "story.redo" } else { "story.undo" },
            "button",
            &button,
        );
        if button.clicked() {
            tab.history(redo);
        }
    }
}

fn add_nodes(ui: &mut Ui, tab: &mut StoryTab, compact: bool) {
    if compact {
        let r = widgets::command(ui, Icon::Plus, "Добавить", "Добавить ноду", false);
        crate::mcp::inspect::response(ui, "graph.add", "button", &r);
        menu::popup(&r).show(|ui| {
            for (kind, title) in ADD {
                if menu::item(ui, graph::symbol(kind), title.trim_start_matches("+ "), "") {
                    tab.add(kind, None);
                    ui.close();
                }
            }
        });
    } else {
        for (kind, title) in ADD {
            let button = widgets::action(ui, title, false);
            let id = match kind {
                NodeKind::Start => "graph.add.start",
                NodeKind::Line => "graph.add.line",
                NodeKind::Jump => "graph.add.jump",
                NodeKind::End => "graph.add.end",
            };
            crate::mcp::inspect::response(ui, id, "button", &button);
            if button.clicked() {
                tab.add(kind, None);
            }
        }
    }
}

pub(crate) fn toolbar(ui: &mut Ui, top: f32, editor: &mut Editor) {
    let blocked = editor.stories.show_variables;
    let area = Rect::from_min_size(
        egui::pos2(ui.max_rect().left(), top),
        vec2(ui.available_width(), TOOLBAR_HEIGHT),
    );
    widgets::gradient(ui, area, 0., theme::CHROME_STOPS);
    ui.painter().hline(
        area.x_range(),
        area.bottom() - 0.5,
        Stroke::new(1.0_f32, EDGE),
    );
    let area = area.shrink2(vec2(12., 0.));
    // Breakpoints describe the whole bar. Reserve the new action from the
    // flexible gap so existing commands keep their labels at the same widths.
    let w = area.width();
    let area = crate::ui::settings::toolbar_button(ui, area, editor, true);
    let Some(tab) = editor.stories.current_mut() else {
        return;
    };
    let graph = matches!(tab.content, Content::Dialogue(_));
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt(("story-tools", tab.id))
            .max_rect(area)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.set_clip_rect(row.clip_rect().intersect(area));
    if editor.dialog.is_some()
        || blocked
        || tab.popup.is_some()
        || tab.preview.is_some()
        || tab.text_edit.is_some()
    {
        row.disable();
        row.set_opacity(1.);
    }
    let gap = if w < 900. { 2. } else { 4. };
    row.spacing_mut().item_spacing.x = gap;
    let mut variables = false;
    if !graph || w >= 1100. {
        let (r, _) =
            row.allocate_exact_size(vec2(if graph { 134. } else { 168. }, 32.), Sense::hover());
        icon::paint(
            &row,
            if graph { Icon::Branch } else { Icon::Person },
            FOCUS,
            r.left_center() + vec2(12., 0.),
            18.,
        );
        widgets::clipped_font(
            &row,
            r.with_min_x(r.left() + 30.),
            if graph {
                "Граф диалога"
            } else {
                "Персонаж"
            },
            widgets::strong(14.),
            TEXT,
        );
        if graph {
            split(&mut row);
        }
    }
    if graph {
        add_nodes(&mut row, tab, w < 850.);
        split(&mut row);
        let library = widgets::command(
            &mut row,
            Icon::Sliders,
            if w >= 640. {
                "Переменные"
            } else {
                ""
            },
            "Переменные диалогов",
            false,
        );
        crate::mcp::inspect::response(&row, "graph.variables", "button", &library);
        variables = library.clicked();
        let search = widgets::command(
            &mut row,
            Icon::Search,
            if w >= 700. { "Поиск" } else { "" },
            "Поиск по графу · Ctrl+F",
            false,
        );
        crate::mcp::inspect::response(&row, "graph.find", "button", &search);
        if search.clicked() {
            tab.popup = Some(if tab.link.is_some() {
                Popup::Targets
            } else {
                Popup::Find
            });
        }
    }
    let play_title = if w >= 600. { "Проверить" } else { "" };
    let save_title = if w >= 440. { "Сохранить" } else { "" };
    let cmd_width = |title: &str| {
        if title.is_empty() {
            30.
        } else {
            widgets::width(&row, title, 13.) + 22.
        }
    };
    let actions = 2. * (30. + gap)
        + 13.
        + gap
        + cmd_width(save_title)
        + if graph {
            cmd_width(play_title) + gap
        } else {
            0.
        };
    row.add_space((row.available_width() - actions).max(0.));
    history(&mut row, tab);
    split(&mut row);
    let play = graph && {
        let button = widgets::command(
            &mut row,
            Icon::Play,
            play_title,
            "Предпросмотр диалога · F5",
            false,
        );
        crate::mcp::inspect::response(&row, "graph.play", "button", &button);
        button.clicked()
    };
    let save = widgets::command(&mut row, Icon::Save, save_title, "Сохранить · Ctrl+S", true);
    crate::mcp::inspect::response(&row, "story.save", "button", &save);
    let id = tab.id;
    if variables {
        editor.stories.show_variables = true;
    }
    if save.clicked() {
        let result = editor.save_story(id);
        editor.report(result);
    }
    if play {
        let result = editor.preview_story();
        editor.report(result);
    }
}

pub(super) fn footer(
    ui: &mut Ui,
    tab: &mut StoryTab,
    canvas: Rect,
    blocked: bool,
    catalog: &astrae_dialogue::conditions::Catalog,
) {
    let area = ui.max_rect().with_min_y(canvas.bottom());
    ui.painter().rect_filled(area, 0., CHROME);
    ui.painter()
        .hline(area.x_range(), area.top(), Stroke::new(1.0_f32, EDGE));
    let bar = area.shrink2(vec2(10., 0.));
    let Content::Dialogue(doc) = &tab.content else {
        let saved = !tab.dirty();
        let status = if saved {
            "Сохранено"
        } else {
            "Есть изменения"
        };
        let width = widgets::width(ui, status, 12.) + 12.;
        widgets::clipped(
            ui,
            bar.with_max_x(bar.right() - width),
            &tab.path.display().to_string(),
            12.,
            MUTED,
        );
        let ink = if saved { OK } else { FOCUS };
        icon::paint(
            ui,
            if saved { Icon::Check } else { Icon::Pencil },
            ink,
            bar.right_center() - vec2(width - 10., 0.),
            14.,
        );
        widgets::label(
            ui,
            bar.right_center(),
            Align2::RIGHT_CENTER,
            status,
            12.,
            ink,
        );
        return;
    };
    let issues = graph::issues(doc, catalog);
    let (note, symbol, ink) = match issues.as_slice() {
        [] => ("Все ветки соединены".to_owned(), Icon::Check, OK),
        [first] => (first.to_string(), Icon::Alert, AMBER),
        [first, rest @ ..] => (
            format!("{first}  ·  ещё {}", rest.len()),
            Icon::Alert,
            AMBER,
        ),
    };
    let mut row = ui.new_child(
        UiBuilder::new()
            .id_salt("graph-footer")
            .max_rect(bar)
            .layout(Layout::left_to_right(Align::Center)),
    );
    if blocked || tab.preview.is_some() || tab.popup.is_some() || tab.text_edit.is_some() {
        row.disable();
        row.set_opacity(1.);
    }
    row.spacing_mut().item_spacing.x = 2.;
    let wide = bar.width() >= 680.;
    let zoom_width = if wide { 246. } else { 166. };
    let note_width =
        (widgets::width(ui, &note, 12.) + 28.).min((bar.width() - zoom_width).max(48.));
    let (r, status) = row.allocate_exact_size(vec2(note_width, 27.), Sense::click());
    widgets::plate(&row, &status, 5., false);
    icon::paint(&row, symbol, ink, r.left_center() + vec2(13., 0.), 15.);
    widgets::clipped(
        &row,
        r.with_min_x(r.left() + 27.).with_max_x(r.right() - 7.),
        &note,
        12.,
        ink,
    );
    status.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, status.enabled(), &note)
    });
    let tooltip = if issues.is_empty() {
        "Найти ноду в графе · Ctrl+F".to_owned()
    } else {
        format!("{note}\nПоказать замечания и перейти к ноде")
    };
    if status.on_hover_text(tooltip).clicked() {
        tab.link = None;
        tab.popup = Some(if issues.is_empty() {
            Popup::Find
        } else {
            Popup::Issues
        });
    }
    let free = row.available_width() - zoom_width;
    if tab.link.is_some() && free >= 270. {
        let hint = "Выберите вход ноды  ·  Esc отменяет связь";
        let rect = row
            .available_rect_before_wrap()
            .with_max_x(bar.right() - zoom_width)
            .shrink2(vec2(8., 0.));
        if widgets::width(ui, hint, 11.) < rect.width() {
            widgets::label(ui, rect.center(), Align2::CENTER_CENTER, hint, 11., MUTED);
        }
    }
    row.add_space(free.max(0.));
    let center = canvas.size() * 0.5;
    let minus = widgets::icon_button(&mut row, Icon::Minimize, "Уменьшить масштаб");
    crate::mcp::inspect::response(&row, "graph.zoom.out", "button", &minus);
    if minus.clicked() {
        tab.zoom_at(center, tab.zoom - 0.1);
    }
    let (_, zoom) = row.allocate_exact_size(vec2(50., 27.), Sense::click());
    crate::mcp::inspect::response(&row, "graph.zoom.reset", "button", &zoom);
    let scale = if tab.zoom < 0.01 {
        "<1%".to_owned()
    } else {
        format!("{:.0}%", tab.zoom * 100.)
    };
    widgets::caption(&row, &zoom, &scale, false, 1.);
    if zoom.on_hover_text("Вернуть масштаб 100%").clicked() {
        tab.zoom_at(center, 1.);
    }
    let plus = widgets::icon_button(&mut row, Icon::Plus, "Увеличить масштаб");
    crate::mcp::inspect::response(&row, "graph.zoom.in", "button", &plus);
    if plus.clicked() {
        tab.zoom_at(center, tab.zoom + 0.1);
    }
    split(&mut row);
    let fit = widgets::command(
        &mut row,
        Icon::Fit,
        if wide { "Весь граф" } else { "" },
        "Показать весь граф · F",
        false,
    );
    crate::mcp::inspect::response(&row, "graph.fit", "button", &fit);
    if fit.clicked() {
        tab.fitted_size = Some(egui::Vec2::ZERO);
    }
}
