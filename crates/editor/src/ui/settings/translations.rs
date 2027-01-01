//! Full-width translation editor, accessible from the settings rail or the asset browser.
mod detail;
mod forms;
mod list;
mod preview;

use super::controls;
use crate::{
    components::{
        button::Button,
        focus, icon,
        input::TextInput,
        menu,
        modal::{self, Modal},
        region,
        text::{self, TextWrap},
    },
    editor::{
        Editor,
        translations::{Filter, Form, Workspace},
    },
    mcp::inspect,
    theme::{ACTIVE, AMBER, CHROME, EDGE, ERROR, FOCUS, HOVER, Icon, MUTED, OK, TEXT, WELL},
};
use astrae_assets::localization::{Kind, Status};
use egui::{
    Align, Align2, Color32, FontId, Id, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, Ui,
    vec2,
};

const COMPACT: f32 = 780.;
const SINGLE_PANE: f32 = 662.;
const STACK_FOOTER: f32 = 495.;

fn status(status: Status) -> (&'static str, Color32) {
    match status {
        Status::Ready => ("Готово", OK),
        Status::Missing => ("Без перевода", MUTED),
        Status::Review => ("Требует проверки", AMBER),
        Status::Invalid => ("Ошибка в переменных", ERROR),
    }
}

fn kind(kind: Kind) -> (&'static str, Icon) {
    match kind {
        Kind::Interface => ("Интерфейс", Icon::Monitor),
        Kind::Dialogue => ("Диалоги", Icon::Dialogue),
        Kind::Answer => ("Ответы", Icon::Branch),
        Kind::Character => ("Персонажи", Icon::Character),
        Kind::Data => ("Таблицы", Icon::Dataset),
    }
}

fn action(ui: &Ui, r: Rect, key: &str, button: Button<'_>) -> bool {
    let resp = button.show_at(ui, r, key);
    inspect::response(ui, format_args!("translations.{key}"), "button", &resp);
    resp.clicked()
}

fn selector<'a>(
    ui: &mut Ui,
    r: Rect,
    key: &str,
    glyph: Icon,
    current: usize,
    labels: impl Iterator<Item = &'a str>,
) -> Option<usize> {
    let options: Vec<_> = labels.collect();
    let label = options.get(current).copied().unwrap_or("—");
    let response = controls::field_button(ui, r, key, label, (r.width() > 157.).then_some(glyph));
    let mut selected = None;
    menu::popup(&response)
        .width(r.width().max(166.))
        .show(|ui| {
            ui.set_width(r.width().max(166.) - 14.);
            ui.spacing_mut().item_spacing.y = 2.;
            egui::ScrollArea::vertical()
                .max_height((ui.ctx().content_rect().height() * 0.45).clamp(100., 320.))
                .show(ui, |ui| {
                    for (i, &name) in options.iter().enumerate() {
                        let id = ui.scope_id().with((key, i));
                        if controls::item(ui, id, name, i == current, format_args!("{key}.{i}")) {
                            selected = Some(i);
                            ui.close();
                        }
                    }
                });
        });
    selected
}

fn start_language(ws: &mut Workspace) {
    let (code, name) = forms::PRESETS
        .iter()
        .find(|(code, _)| ws.catalog.language(code).is_none())
        .copied()
        .unwrap_or_default();
    ws.form = Some(Form::Language {
        source: false,
        code: code.into(),
        name: name.into(),
    });
    ws.error = None;
}

fn header(ui: &mut Ui, r: Rect, ws: &mut Workspace, editor: &Editor, extension: &str) -> bool {
    let compact = r.width() < COMPACT;
    let single = r.width() < SINGLE_PANE;
    let pad = if compact { 10. } else { 18. };
    let r = r.shrink2(vec2(pad, 0.));
    let mut x = r.right();
    let mut right = |width| {
        let rect =
            Rect::from_center_size(egui::pos2(x - width * 0.5, r.center().y), vec2(width, 32.));
        x -= width + 6.;
        rect
    };
    let new = right(if r.width() < 535. { 32. } else { 181. });
    ui.painter().rect_filled(new, 6., CHROME);
    if action(
        ui,
        new,
        "add_ui",
        Button::new("Строка интерфейса")
            .icon(Icon::Plus, new.width() > 32.)
            .tooltip("Добавить надпись игрового интерфейса"),
    ) {
        ws.form = Some(Form::Interface {
            edit: false,
            key: String::new(),
            original: String::new(),
        });
        ws.error = None;
    }
    if action(
        ui,
        right(32.),
        "refresh",
        Button::flat_icon(Icon::Refresh, "Обновить строки диалогов и таблиц"),
    ) {
        ws.collect(editor, extension);
    }
    let source = &ws.catalog.source;
    if compact
        && action(
            ui,
            right(32.),
            "source",
            Button::flat_icon(Icon::Globe, "Исходный язык"),
        )
    {
        ws.form = Some(Form::Language {
            source: true,
            code: source.code.clone(),
            name: source.name.clone(),
        });
        ws.error = None;
    }
    let back = Rect::from_center_size(r.left_center() + vec2(16., 0.), vec2(32., 32.));
    let close = action(
        ui,
        back,
        "back",
        if single && ws.compact_detail {
            Button::flat_icon(Icon::Back, "К списку строк")
        } else if ws.direct {
            Button::flat_icon(Icon::Close, "Закрыть переводы")
        } else {
            Button::flat_icon(Icon::Back, "Назад к настройкам")
        },
    );
    let title = r.with_min_x(back.right() + 9.).with_max_x(x);
    text::paint(ui, title, "Переводы", 19., TEXT, TextWrap::SingleLine);
    if title.width() > 200. {
        let count = (0..ws.rows.len())
            .filter(|&i| ws.status(i) == Status::Ready)
            .count();
        let total = ws.rows.len();
        let progress = (count as f32 / total.max(1) as f32).clamp(0., 1.);
        let mut x = title.left() + 122.;
        if title.width() > 307. {
            let bar = Rect::from_center_size(title.left_center() + vec2(177., 0.), vec2(110., 5.));
            ui.painter().rect_filled(bar, 3., EDGE);
            if count > 0 {
                ui.painter().rect_filled(
                    bar.with_max_x(bar.left() + progress * bar.width()),
                    3.,
                    OK,
                );
            }
            x = bar.right() + 10.;
        }
        text::paint(
            ui,
            title.with_min_x(x),
            &format!("{count} / {total}"),
            13.,
            MUTED,
            TextWrap::SingleLine,
        );
    }
    close
}

fn languages(ui: &mut Ui, area: Rect, ws: &mut Workspace) {
    let compact = area.width() < COMPACT;
    let r = area.shrink2(vec2(if compact { 10. } else { 18. }, 0.));
    let gap = if compact { 8. } else { 16. };
    let width = if compact {
        ((r.width() - gap) * 0.5).max(174.)
    } else {
        (r.width() - 2. * gap) / 3.
    };
    let slot = |index: usize, caption: &str| {
        let top = r.min + vec2(index as f32 * (width + gap), 0.);
        let width = width.min(r.right() - top.x);
        let label = Rect::from_min_size(top, vec2(width, 20.));
        text::paint(ui, label, caption, 12., MUTED, TextWrap::SingleLine);
        Rect::from_min_size(top + vec2(0., 23.), vec2(width, 34.))
    };
    let source = &ws.catalog.source;
    if !compact
        && controls::field_button(
            ui,
            slot(0, "Исходный язык"),
            "translations.source",
            &source.name,
            Icon::Pencil,
        )
        .on_hover_text("Указать язык исходных текстов")
        .clicked()
    {
        ws.form = Some(Form::Language {
            source: true,
            code: source.code.clone(),
            name: source.name.clone(),
        });
        ws.error = None;
    }
    let target = slot(usize::from(!compact), "Перевожу на");
    let game = slot(if compact { 1 } else { 2 }, "Язык игры и F5");
    if ws.catalog.languages.is_empty() {
        if action(
            ui,
            target,
            "add_language",
            Button::new("Добавить язык")
                .icon(Icon::Plus, true)
                .primary(),
        ) {
            start_language(ws);
        }
    } else {
        let select = target.with_max_x(target.right() - 78.);
        if let Some(i) = selector(
            ui,
            select,
            "translations.target",
            Icon::Globe,
            ws.target,
            ws.catalog.languages.iter().map(|l| l.name.as_str()),
        ) {
            ws.set_target(i);
        }
        let edit = target
            .with_min_x(select.right() + 5.)
            .with_max_x(target.right() - 39.);
        if action(
            ui,
            edit,
            "edit_language",
            Button::flat_icon(Icon::Pencil, "Изменить язык перевода"),
        ) {
            let lang = &ws.catalog.languages[ws.target];
            ws.form = Some(Form::EditLanguage {
                code: lang.code.clone(),
                name: lang.name.clone(),
            });
            ws.error = None;
        }
        let add = target.with_min_x(target.right() - 34.);
        ui.painter().rect_filled(add, 6., CHROME);
        if action(
            ui,
            add,
            "add_language",
            Button::icon_only(Icon::Plus, "Добавить язык").tint(FOCUS),
        ) {
            start_language(ws);
        }
    }
    let active = ws
        .catalog
        .all()
        .position(|l| l.code.eq_ignore_ascii_case(&ws.catalog.default_language))
        .unwrap_or(0);
    if let Some(i) = selector(
        ui,
        game,
        "translations.default",
        Icon::Globe,
        active,
        ws.catalog.all().map(|l| l.name.as_str()),
    ) && i != active
    {
        let code = ws.catalog.all().nth(i).unwrap().code.clone();
        ws.catalog.default_language = code;
        ws.changed();
    }
}

fn footer(ui: &mut Ui, area: Rect, ws: &mut Workspace, show_detail: bool, shortcut: bool) -> bool {
    ui.painter()
        .hline(area.x_range(), area.top(), Stroke::new(1., EDGE));
    let inner = area.shrink2(vec2(14., 0.));
    let stacked = area.width() < STACK_FOOTER;
    let buttons = if stacked {
        inner.with_min_y(inner.top() + 22.)
    } else {
        inner
    };
    let mut footer = region::region(
        ui,
        "translation-footer",
        buttons,
        Layout::right_to_left(Align::Center),
    );
    footer.spacing_mut().item_spacing.x = 8.;
    let edit = show_detail && ws.selected.is_some() && ws.language().is_some();
    let next = edit && ws.next_index().is_some();
    let invalid = ws.selected.is_some_and(|i| ws.status(i) == Status::Invalid);
    let mut advance = false;
    if edit {
        let tooltip = if ws.filter == Filter::Review {
            "Следующая строка для проверки · Ctrl+Enter"
        } else {
            "Следующая незаполненная строка · Ctrl+Enter"
        };
        let enabled = next && !invalid;
        let button =
            footer.add_enabled(enabled, Button::dialog("Дальше", enabled).tooltip(tooltip));
        inspect::response(&footer, "translations.next", "button", &button);
        advance = enabled && (shortcut || button.clicked());
    }
    let save = footer.add_enabled(
        ws.dirty,
        Button::dialog("Сохранить", ws.dirty && !next).tooltip("Сохранить переводы · Ctrl+S"),
    );
    inspect::response(&footer, "translations.save", "button", &save);
    let note = ws.selected.filter(|_| edit).and_then(|i| {
        if let Some(issue) = ws.variable_issue(i) {
            return Some((issue, ERROR));
        }
        if ws.correcting(&ws.rows[i]) {
            return Some((
                "Проверка завершится при переходе или сохранении".into(),
                FOCUS,
            ));
        }
        if !next && ws.status(i) == Status::Ready {
            return match ws.filter {
                Filter::Review => Some(("Проверка завершена".into(), OK)),
                Filter::All | Filter::Missing => Some(("В выборке нет пропусков".into(), OK)),
                Filter::Ready => None,
            };
        }
        None
    });
    let (state, state_color) = if ws.dirty {
        ("Не сохранено", FOCUS)
    } else if ws.saved {
        ("Переводы сохранены", OK)
    } else {
        (astrae_assets::localization::FILE, MUTED)
    };
    let (label, color, append_state) = if let Some(error) = ws.error.as_deref() {
        (error.to_owned(), ERROR, false)
    } else if let Some(warning) = ws.warning.as_deref() {
        (warning.to_owned(), AMBER, false)
    } else if let Some((note, color)) = note {
        (note, color, ws.dirty || ws.saved)
    } else {
        (state.to_owned(), state_color, false)
    };
    let r = if stacked {
        inner.with_max_y(buttons.top())
    } else {
        footer.available_rect_before_wrap()
    };
    text::paint(ui, r, &label, 13., color, TextWrap::SingleLine);
    if append_state {
        let suffix = format!("·   {state}");
        let rest = r.with_min_x(r.left() + text::size(ui, &label, 13.).x + 11.);
        if rest.width() >= text::size(ui, &suffix, 13.).x {
            text::paint(ui, rest, &suffix, 13., state_color, TextWrap::SingleLine);
        }
    }
    ui.interact(r, footer.scope_id().with("status"), Sense::hover())
        .on_hover_text(label);
    if advance {
        ws.next();
        ui.ctx().request_repaint();
    }
    save.clicked()
}

pub(super) fn show(
    ctx: &egui::Context,
    editor: &mut Editor,
    ws: &mut Workspace,
    extension: &str,
) -> bool {
    let space = ctx.content_rect().size() - vec2(24., 24.);
    let size = vec2(space.x.clamp(310., 1160.), space.y.clamp(300., 828.));
    let compact = size.x < SINGLE_PANE;
    let has_form = ws.form.is_some();
    if compact && !has_form && ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
        ws.compact_detail = false;
    }
    let modal = Modal::new(Id::unique("translations"), size.x)
        .margin(0)
        .spacing(0.)
        .backdrop_alpha(166)
        .show(ctx, |ui| {
            let (_, frame) = ui.allocate_space(size);
            inspect::target(ui, "translations", "panel", frame);
            let short = frame.height() < 580.;
            let head = frame.with_max_y(frame.top() + if short || compact { 46. } else { 58. });
            let back = header(ui, head, ws, editor, extension);
            let lang = frame
                .with_min_y(head.bottom())
                .with_max_y(head.bottom() + if short { 65. } else { 70. });
            languages(ui, lang, ws);
            let foot_height = if frame.width() < STACK_FOOTER {
                66.
            } else if short {
                46.
            } else {
                54.
            };
            let body = frame
                .with_min_y(lang.bottom())
                .with_max_y(frame.bottom() - foot_height);
            ui.painter()
                .hline(body.x_range(), body.top(), Stroke::new(1., EDGE));
            let left = if compact {
                body
            } else {
                body.with_max_x(body.left() + (body.width() * 0.36).clamp(282., 416.))
            };
            if !compact || !ws.compact_detail {
                list::show(ui, left, ws);
            }
            let show_detail = !compact || ws.compact_detail;
            // Consume this before the multiline editor can insert a newline.
            let shortcut = show_detail
                && ws.form.is_none()
                && !egui::Popup::is_any_open(ctx)
                && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Enter));
            if show_detail {
                let detail = if compact {
                    body
                } else {
                    body.with_min_x(left.right())
                };
                detail::show(ui, detail, ws, compact);
            }
            let save = footer(
                ui,
                frame.with_min_y(body.bottom()),
                ws,
                show_detail,
                shortcut,
            );
            (back, save)
        });
    if ws.form.is_some() {
        return forms::show(ctx, editor, ws);
    }
    if !has_form {
        if modal.inner.0 || modal::key(ctx, &modal, Modifiers::NONE, Key::Escape) {
            if compact && ws.compact_detail {
                ws.compact_detail = false;
            } else if ws.dirty {
                ws.form = Some(Form::Leave);
            } else {
                return false;
            }
        }
        if (modal.inner.1 || modal::key(ctx, &modal, Modifiers::COMMAND, Key::S))
            && ws.dirty
            && let Err(error) = ws.save(editor)
        {
            ws.error = Some(format!("{error:#}"));
        }
    }
    true
}
