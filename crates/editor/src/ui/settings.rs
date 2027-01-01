//! One project-wide modal for scene, model and story workspaces.
mod controls;
mod pages;
mod translations;

use egui::{
    Align, Align2, FontId, Id, Key, Layout, Modifiers, Rect, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, vec2,
};

use crate::{
    components::{
        button::Button,
        icon,
        modal::{self, Modal},
        region,
        surface::{Effect, Surface},
        text::{self, TextWrap},
    },
    editor::{
        Editor,
        settings::{ProjectDialog, Section},
    },
    mcp::inspect,
    theme::{self, ACTIVE, CHROME, EDGE, ERROR, FOCUS, GOLD, Icon, MUTED, TEXT},
    view::View,
};

const TITLE: &str = "Настройки проекта";

/// Reserve the right end of each toolbar before laying out its other tools.
pub(super) fn toolbar_button(ui: &mut Ui, row: Rect, editor: &mut Editor, story: bool) -> Rect {
    let compact = row.width() < if story { 1210. } else { 700. };
    let width = if compact {
        34.
    } else {
        text::size(ui, TITLE, 13.).x + 45.
    };
    let r = Rect::from_center_size(row.right_center() - vec2(width * 0.5, 0.), vec2(width, 31.));
    let blocked = editor.dialog.is_some()
        || editor.stories.show_variables
        || editor.stories.current().is_some_and(|tab| {
            tab.graph.preview.is_some() || tab.graph.text_edit.is_some() || tab.popup.is_some()
        });
    let mut bar = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("settings-button")
            .max_rect(r),
    );
    if blocked {
        bar.disable();
    }
    let response = bar.interact(r, bar.scope_id().with("open"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, response.enabled(), TITLE));
    let p = bar.painter();
    p.rect_filled(r, 7., CHROME);
    Surface::new(7.)
        .effect(Effect::Editor { strength: 1. })
        .paint(&bar, &response);
    p.rect_stroke(
        r,
        7.,
        Stroke::new(
            1.0_f32,
            if response.hovered() || theme::keyboard_focused(&bar, &response) {
                GOLD
            } else {
                EDGE
            },
        ),
        StrokeKind::Inside,
    );
    icon::paint(
        &bar,
        Icon::Settings,
        FOCUS,
        if compact {
            r.center()
        } else {
            r.left_center() + vec2(18., 0.)
        },
        17.,
    );
    if !compact {
        p.text(
            r.left_center() + vec2(33., 0.),
            Align2::LEFT_CENTER,
            TITLE,
            FontId::proportional(13.),
            TEXT,
        );
    }
    inspect::response(&bar, "project.settings", "button", &response);
    let response = if compact {
        response.on_hover_text(TITLE)
    } else {
        response
    };
    if response.clicked() && !blocked {
        editor.open_settings();
    }
    row.with_max_x(r.left() - 10.)
}

const SECTIONS: [(Section, &str, &str, Icon); 5] = [
    (Section::General, "Общие", "general", Icon::Folder),
    (Section::Startup, "Запуск", "startup", Icon::Play),
    (Section::Window, "Окно игры", "window", Icon::Monitor),
    (Section::Viewport, "3D-вид", "viewport", Icon::Box),
    (
        Section::Translations,
        "Переводы",
        "translations",
        Icon::Globe,
    ),
];

fn sections(ui: &mut Ui, r: Rect, draft: &mut ProjectDialog, compact: bool) {
    let inner = r.shrink2(vec2(10., if compact { 6. } else { 16. }));
    let w = if compact {
        (inner.width() + 4.) / SECTIONS.len() as f32 - 4.
    } else {
        inner.width()
    };
    for (i, (section, name, key, glyph)) in SECTIONS.into_iter().enumerate() {
        let offset = if compact {
            vec2(i as f32 * (w + 4.), 0.)
        } else {
            vec2(0., i as f32 * 41.)
        };
        let slot = Rect::from_min_size(inner.min + offset, vec2(w, 36.));
        let selected = draft.section == section;
        let resp = ui.interact(slot, ui.scope_id().with(("settings", key)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Button, resp.enabled(), selected, name));
        inspect::response(ui, format_args!("modal.settings.{key}"), "tab", &resp);
        Surface::new(7.)
            .selected(selected)
            .selected_style(ACTIVE, Stroke::new(1.0_f32, GOLD.gamma_multiply(0.52)))
            .effect(Effect::Editor { strength: 0.85 })
            .paint(ui, &resp);
        if compact {
            if w > text::size(ui, name, 13.).x + 10. {
                ui.painter().text(
                    slot.center(),
                    Align2::CENTER_CENTER,
                    name,
                    FontId::proportional(13.),
                    if selected { FOCUS } else { TEXT },
                );
            } else {
                icon::paint(
                    ui,
                    glyph,
                    if selected { FOCUS } else { TEXT },
                    slot.center(),
                    16.,
                );
            }
        } else {
            icon::paint(
                ui,
                glyph,
                if selected { FOCUS } else { MUTED },
                slot.left_center() + vec2(20., 0.),
                16.,
            );
            ui.painter().text(
                slot.left_center() + vec2(38., 0.),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(14.),
                if selected { FOCUS } else { TEXT },
            );
        }
        if resp.on_hover_text(name).clicked() {
            draft.section = section;
        }
    }
}

fn header(ui: &Ui, r: Rect) -> bool {
    let p = ui.painter();
    let badge = Rect::from_center_size(r.left_center() + vec2(35., 0.), vec2(32., 32.));
    p.rect_filled(badge, 8., ACTIVE);
    icon::paint(ui, Icon::Settings, FOCUS, badge.center(), 19.);
    p.text(
        r.left_center() + vec2(63., 0.),
        Align2::LEFT_CENTER,
        TITLE,
        FontId::proportional(19.),
        TEXT,
    );
    let button = Button::flat_icon(Icon::Close, "Закрыть · Esc")
        .icon_size(16.)
        .show_at(
            ui,
            Rect::from_center_size(r.right_center() - vec2(31., 0.), vec2(30., 30.)),
            "settings-close",
        );
    inspect::response(ui, "modal.settings.close", "button", &button);
    theme::horizon(p, r.with_min_y(r.bottom() - 1.));
    button.clicked()
}

fn footer(ui: &mut Ui, r: Rect, draft: &mut ProjectDialog) -> (bool, bool) {
    ui.painter()
        .hline(r.x_range(), r.top(), Stroke::new(1.0_f32, EDGE));
    let mut footer = region::region(
        ui,
        "settings-footer",
        r.shrink2(vec2(18., 0.)),
        Layout::right_to_left(Align::Center),
    );
    footer.spacing_mut().item_spacing.x = 9.;
    let changed = draft.changed();
    let issue = draft.problem();
    let save = footer.add_enabled(
        changed && issue.is_none(),
        Button::dialog("Сохранить", true).tooltip("Сохранить настройки · Ctrl+S"),
    );
    inspect::response(&footer, "modal.settings.save", "button", &save);
    let cancel = footer.add(Button::dialog("Отмена", false));
    inspect::response(&footer, "modal.settings.cancel", "button", &cancel);
    let message = footer.available_rect_before_wrap();
    let (label, color) = if let Some((_, problem)) = issue {
        (problem, ERROR)
    } else if let Some(error) = draft.error.as_deref() {
        (error, ERROR)
    } else if changed {
        ("Есть несохранённые изменения", FOCUS)
    } else {
        ("project.astraengine", MUTED)
    };
    if message.is_positive() {
        let response = footer.interact(
            message,
            footer.scope_id().with("message"),
            if issue.is_some() {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let body = message.with_min_x(message.left() + 23.);
        icon::paint(
            &footer,
            if color == ERROR {
                Icon::Alert
            } else if changed {
                Icon::Pencil
            } else {
                Icon::File
            },
            color,
            message.left_center() + vec2(8., 0.),
            15.,
        );
        if text::size(&footer, label, 12.).x > body.width() {
            text::paint(
                &footer,
                body.shrink2(vec2(0., 15.)),
                label,
                12.,
                color,
                TextWrap::Lines(2),
            );
        } else {
            text::paint(&footer, body, label, 12., color, TextWrap::SingleLine);
        }
        if response.on_hover_text(label).clicked()
            && let Some((section, _)) = issue
        {
            draft.section = section;
        }
    }
    (save.clicked(), cancel.clicked())
}

pub(super) fn show(
    ctx: &egui::Context,
    editor: &mut Editor,
    view: &mut View,
    draft: &mut ProjectDialog,
) -> bool {
    if let Some(workspace) = draft.translations.as_mut() {
        let extension = draft.original.game.as_deref().unwrap_or("runtime");
        if translations::show(ctx, editor, workspace, extension) {
            return true;
        }
        if workspace.direct {
            return false;
        }
        draft.translations = None;
        draft.section = Section::General;
        return true;
    }
    let space = ctx.content_rect().size() - vec2(24., 24.);
    let size = vec2(space.x.clamp(310., 748.), space.y.clamp(268., 484.));
    let compact = size.x < 622.;
    let modal = Modal::new(Id::unique("project-settings"), size.x)
        .margin(0)
        .spacing(0.)
        .backdrop_alpha(158)
        .fade_in(true)
        .show(ctx, |ui| {
            let (_, frame) = ui.allocate_space(size);
            inspect::target(ui, "modal.settings", "panel", frame);
            let close = header(ui, frame.with_max_y(frame.top() + 60.));
            let main = frame
                .with_min_y(frame.top() + 60.)
                .with_max_y(frame.bottom() - 62.);
            let (rail, content) = if compact {
                (
                    main.with_max_y(main.top() + 48.),
                    main.with_min_y(main.top() + 48.),
                )
            } else {
                (
                    main.with_max_x(main.left() + 172.),
                    main.with_min_x(main.left() + 172.),
                )
            };
            ui.painter().rect_filled(rail, 0., CHROME);
            if compact {
                ui.painter()
                    .hline(rail.x_range(), rail.bottom(), Stroke::new(1.0_f32, EDGE));
            } else {
                ui.painter()
                    .vline(rail.right(), rail.y_range(), Stroke::new(1.0_f32, EDGE));
            }
            sections(ui, rail, draft, compact);
            let mut inner = region::top_down(
                ui,
                "settings-body",
                content.shrink2(vec2(if compact { 14. } else { 23. }, 15.)),
            );
            let page = draft.section;
            egui::ScrollArea::vertical()
                .id_salt(("project-scroll", page as u8))
                .auto_shrink([false, false])
                .show(&mut inner, |ui| {
                    ui.push_id(page as u8, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = vec2(8., 7.);
                        pages::show(ui, editor, draft);
                    });
                });
            let (save, cancel) = footer(ui, frame.with_min_y(main.bottom()), draft);
            (save, cancel || close)
        });
    let (save, cancel) = modal.inner;
    if draft.section == Section::Translations {
        if let Err(e) = draft.open_translations(editor, false) {
            draft.error = Some(format!("Не удалось открыть переводы. {e:#}"));
            draft.section = Section::General;
        }
        return true;
    }
    if cancel || modal::key(ctx, &modal, Modifiers::NONE, Key::Escape) {
        return false;
    }
    if save || modal::key(ctx, &modal, Modifiers::COMMAND, Key::S) {
        if let Some((bad, _)) = draft.problem() {
            draft.section = bad;
        } else if draft.changed() {
            match editor.save_settings(draft) {
                Ok(()) => {
                    view.update_defaults(draft.original.settings.viewport, draft.settings.viewport);
                    return false;
                }
                Err(error) => draft.error = Some(format!("{error:#}")),
            }
        }
    }
    true
}
