use egui::{
    Align, Color32, Frame, Layout, Rect, Ui, UiBuilder, Vec2,
    scroll_area::{ScrollBarVisibility, ScrollSource},
};
use winit::window::Window;

use crate::{
    components::{
        icon, menu,
        surface::{Effect, HoverFill, Surface},
        text::{self, TextWrap},
        title_bar::{self, BrandStyle, ControlStyle, WindowAction},
    },
    editor::{Dialog, Editor, Tab},
    theme::{self, EDGE, FOCUS, GOLD, Icon, MUTED, PANEL, TEXT},
    view::View,
};

pub(super) fn title_bar(
    ui: &mut Ui,
    editor: &mut Editor,
    view: &mut View,
    window: &Window,
    placement: &mut crate::project_manager::window::Placement,
    logo: egui::TextureId,
) -> [Rect; 2] {
    let (regions, action) = title_contents(ui, editor, view, logo, placement.maximized(window));
    match action {
        Some(_) if crate::mcp::inspect::synthetic() => {
            crate::mcp::inspect::block("Из теста нельзя управлять системным окном")
        }
        Some(WindowAction::Close) => {
            view.finish_editing(editor);
            editor.request_exit();
        }
        Some(WindowAction::ToggleMaximize) => placement.toggle(window),
        Some(WindowAction::Minimize) => window.set_minimized(true),
        None => {}
    }
    regions
}

pub(super) fn title_contents(
    ui: &mut Ui,
    editor: &mut Editor,
    view: &mut View,
    logo: egui::TextureId,
    maximized: bool,
) -> ([Rect; 2], Option<WindowAction>) {
    let (header, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.), egui::Sense::hover());
    let controls = Rect::from_min_max(
        header.right_top() - egui::vec2(111., 0.),
        header.right_bottom(),
    );
    // Keep the full options row available for Pastrae's active tool.
    let title_end = if editor.images.active.is_some() {
        super::settings::toolbar_button(
            ui,
            header
                .with_min_x(controls.left() - 50.)
                .with_max_x(controls.left() - 8.),
            editor,
            true,
        )
        .right()
    } else {
        controls.left()
    };
    let brand = Rect::from_min_size(
        header.min,
        egui::vec2(
            (title_end - header.left() - 211.).clamp(75., 190.),
            header.height(),
        ),
    );
    let tabs = Rect::from_min_max(
        brand.right_top() + egui::vec2(8., -3.),
        egui::pos2(title_end - 8., header.bottom() - 3.),
    );
    title_bar::brand(
        ui,
        brand,
        logo,
        &editor.project,
        "РЕДАКТОР СЦЕН",
        BrandStyle::Editor,
    );
    let tabs_end = ui
        .scope_builder(
            UiBuilder::new()
                .max_rect(tabs)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(tabs.expand2(egui::vec2(0., 4.))));
                let tabs_content = egui::ScrollArea::horizontal()
                    .id_salt("tabs")
                    .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                    .scroll_source(ScrollSource::MOUSE_WHEEL)
                    .show(ui, |ui| {
                        let mut close = None;
                        let mut action = None;
                        let mut activate = None;
                        if editor.tabs.is_empty()
                            && editor.stories.tabs.is_empty()
                            && editor.images.tabs.is_empty()
                        {
                            let (rect, response) =
                                ui.allocate_exact_size(egui::vec2(150., 30.), egui::Sense::click());
                            text::paint(
                                ui,
                                rect,
                                "Нет открытых вкладок",
                                12.,
                                MUTED,
                                TextWrap::SingleLine,
                            );
                            if let Some(command) = scene_menu(&response, false) {
                                action = Some((editor.active, command));
                            }
                        }
                        for (i, tab) in editor.tabs.iter().enumerate() {
                            let (open, dismiss) = scene_tab(
                                ui,
                                tab,
                                editor.stories.active.is_none()
                                    && editor.images.active.is_none()
                                    && editor.active == i,
                            );
                            if let Some(command) = scene_menu(&open, !tab.is_preview()) {
                                action = Some((i, command));
                            }
                            if open.clicked() {
                                activate = Some(i);
                            }
                            if dismiss.clicked()
                                || open.clicked_by(egui::PointerButton::Middle)
                                || dismiss.clicked_by(egui::PointerButton::Middle)
                            {
                                close = Some(i);
                            }
                        }
                        let mut story_action = None;
                        for tab in &editor.stories.tabs {
                            let glyph = match &tab.content {
                                crate::documents::Content::Dialogue(_) => Icon::Dialogue,
                                crate::documents::Content::Dataset(_) => Icon::Dataset,
                                _ => Icon::Character,
                            };
                            let (open, dismiss) = document_tab(
                                ui,
                                tab.id,
                                &tab.path.file_name().unwrap_or_default().to_string_lossy(),
                                glyph,
                                tab.dirty(),
                                editor.stories.active == Some(tab.id),
                            );
                            if dismiss.clicked()
                                || dismiss.middle_clicked()
                                || open.middle_clicked()
                            {
                                story_action = Some((tab.id, true));
                            } else if open.clicked() {
                                story_action = Some((tab.id, false));
                            }
                            open.on_hover_text(tab.path.display().to_string());
                        }
                        let mut image_action = None;
                        for tab in &editor.images.tabs {
                            let (open, dismiss) = document_tab(
                                ui,
                                tab.id,
                                &tab.path.file_name().unwrap_or_default().to_string_lossy(),
                                Icon::Picture,
                                tab.dirty(),
                                editor.images.active == Some(tab.id),
                            );
                            if dismiss.clicked()
                                || dismiss.middle_clicked()
                                || open.middle_clicked()
                            {
                                image_action = Some((tab.id, true));
                            } else if open.clicked() {
                                image_action = Some((tab.id, false));
                            }
                            open.on_hover_text(tab.path.display().to_string());
                        }
                        if (image_action.is_some()
                            || story_action.is_some()
                            || close.is_some()
                            || activate.is_some())
                            && !crate::mcp::inspect::allow_tab_change()
                        {
                            return ui.min_rect().right();
                        }
                        if let Some((id, close)) = image_action {
                            view.clear_interaction(editor);
                            if close {
                                editor.close_image(id)
                            } else {
                                editor.activate_image(id)
                            }
                        } else if let Some((id, close)) = story_action {
                            view.clear_interaction(editor);
                            if close {
                                editor.close_story(id);
                            } else {
                                editor.images.active = None;
                                editor.stories.active = Some(id);
                            }
                        } else if let Some(index) = close {
                            if index == editor.active || editor.tabs[index].dirty() {
                                view.finish_editing(editor);
                            }
                            editor.ask_close(index);
                        } else if let Some((index, action)) = action {
                            view.finish_editing(editor);
                            action.apply(editor, index);
                        } else if let Some(index) = activate {
                            editor.activate(index);
                        }
                        ui.min_rect().right()
                    });
                tabs_content.inner + 4.
            },
        )
        .inner;
    ui.painter().vline(
        controls.left(),
        (controls.top() + 3.)..=(controls.bottom() - 3.),
        egui::Stroke::new(1.0_f32, EDGE),
    );
    let action = title_bar::window_controls(ui, controls, maximized, ControlStyle::Editor);
    (
        [
            Rect::from_min_max(header.min, egui::pos2(tabs.left(), header.bottom())),
            Rect::from_min_max(
                egui::pos2(tabs_end.clamp(tabs.left(), title_end), header.top()),
                egui::pos2(title_end, header.bottom()),
            ),
        ],
        action,
    )
}

pub(crate) fn scene_tab(ui: &mut Ui, tab: &Tab, active: bool) -> (egui::Response, egui::Response) {
    document_tab(
        ui,
        tab.id,
        &tab.document.name,
        if tab.is_model {
            Icon::Box
        } else if tab.is_image() {
            Icon::Picture
        } else {
            Icon::Layer
        },
        tab.dirty_for_display(),
        active,
    )
}

fn document_tab(
    ui: &mut Ui,
    id: u64,
    name: &str,
    glyph: Icon,
    dirty: bool,
    active: bool,
) -> (egui::Response, egui::Response) {
    ui.push_id(id, |ui| {
        let frame = Frame::new()
            .corner_radius(10.)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .stroke(egui::Stroke::new(
                1.0_f32,
                if active {
                    GOLD.gamma_multiply(0.7)
                } else {
                    EDGE
                },
            ))
            .fill(if active {
                Color32::from_rgb(42, 35, 32)
            } else {
                PANEL
            });
        frame
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let font = egui::FontId::proportional(13.);
                    let width = ui.fonts_mut(|fonts| {
                        fonts.layout_no_wrap(name.to_owned(), font, TEXT).size().x
                    });
                    let (rect, open) = ui.allocate_exact_size(
                        egui::vec2(
                            (width + 31.)
                                .clamp(120., 240.)
                                .min((ui.clip_rect().width() - 48.).max(100.)),
                            26.,
                        ),
                        egui::Sense::click(),
                    );
                    let (close_rect, close) =
                        ui.allocate_exact_size(egui::vec2(24., 26.), egui::Sense::click());
                    crate::mcp::inspect::response(ui, format_args!("tabs.{id}"), "tab", &open);
                    crate::mcp::inspect::response(
                        ui,
                        format_args!("tabs.{id}.close"),
                        "button",
                        &close,
                    );
                    let background = ui.interact(
                        frame.fill_rect(rect.union(close_rect)),
                        ui.scope_id().with("tab_background"),
                        egui::Sense::hover(),
                    );
                    let tab = open.union(close.clone()).union(background);
                    // Reveal the active document on a switch or resize, then
                    // leave horizontal scrolling under the user's control.
                    if active {
                        let key = egui::Id::unique("visible_document_tab");
                        let state = (open.id, ui.clip_rect().width(), tab.rect.width());
                        let changed = ui.data_mut(|d| {
                            let previous = d.get_temp(key);
                            d.insert_temp(key, state);
                            previous != Some(state)
                        });
                        if changed {
                            tab.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
                        }
                    }
                    Surface::new(9.)
                        .effect(Effect::Editor { strength: 1. })
                        .paint(ui, &tab);
                    let tile = Rect::from_center_size(
                        egui::pos2(rect.left() + 13., rect.center().y),
                        Vec2::splat(20.),
                    );
                    if matches!(glyph, Icon::Picture) {
                        icon::paint_rect(ui, glyph, theme::OK, tile.shrink(1.));
                    } else if matches!(glyph, Icon::Dialogue | Icon::Character) {
                        icon::paint_rect(
                            ui,
                            Icon::Layer,
                            if matches!(glyph, Icon::Dialogue) {
                                theme::BLUE
                            } else {
                                theme::OK
                            },
                            tile.shrink(1.),
                        );
                    } else {
                        ui.painter().rect(
                            tile,
                            5.,
                            theme::ACTIVE,
                            egui::Stroke::new(1.0_f32, EDGE),
                            egui::StrokeKind::Inside,
                        );
                        icon::paint_rect(ui, glyph, FOCUS, tile.shrink(3.));
                    }
                    text::paint(
                        ui,
                        Rect::from_min_max(rect.min + egui::vec2(29., 0.), rect.max),
                        name,
                        13.,
                        if active { TEXT } else { MUTED },
                        TextWrap::SingleLine,
                    );
                    open.widget_info(|| {
                        let label = if dirty {
                            format!("{name} · есть несохранённые изменения")
                        } else {
                            name.to_owned()
                        };
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            open.enabled(),
                            active,
                            label,
                        )
                    });

                    if !dirty || tab.hovered() || close.has_focus() {
                        Surface::new(6.)
                            .hover_fill(HoverFill::None)
                            .paint(ui, &close);
                        let tint = if close.hovered() || close.has_focus() {
                            TEXT
                        } else {
                            MUTED
                        };
                        icon::paint(ui, Icon::Close, tint, close_rect.center(), 12.);
                    } else {
                        ui.painter_at(close_rect)
                            .circle_filled(close_rect.center(), 2.5, FOCUS);
                    }
                    close.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            close.enabled(),
                            format!("Закрыть вкладку «{name}»"),
                        )
                    });
                    (open, close.on_hover_text("Закрыть вкладку"))
                })
                .inner
            })
            .inner
    })
    .inner
}

enum SceneAction {
    New,
    Save,
    SaveAs,
    Undo,
    Redo,
    Import,
}

impl SceneAction {
    fn apply(self, editor: &mut Editor, index: usize) {
        match self {
            Self::New => editor.create(),
            Self::Save | Self::SaveAs => {
                let result = editor.begin_save(index, matches!(self, Self::SaveAs));
                editor.report(result);
            }
            Self::Undo => editor.tabs[index].undo(),
            Self::Redo => editor.tabs[index].redo(),
            Self::Import => editor.dialog = Some(Dialog::Import(String::new())),
        }
    }
}

fn scene_menu(response: &egui::Response, has_scene: bool) -> Option<SceneAction> {
    menu::context(response)
        .show(|ui| {
            let mut action = None;
            for (command, icon, label, shortcut) in [
                (SceneAction::New, Icon::Layer, "Новая сцена", "Ctrl+N"),
                (SceneAction::Save, Icon::File, "Сохранить", "Ctrl+S"),
                (SceneAction::SaveAs, Icon::Copy, "Сохранить как…", ""),
                (SceneAction::Undo, Icon::Back, "Отменить", "Ctrl+Z"),
                (SceneAction::Redo, Icon::Forward, "Повторить", "Ctrl+Y"),
                (SceneAction::Import, Icon::Open, "Импорт из Bevy…", ""),
            ] {
                if !has_scene && !matches!(command, SceneAction::New | SceneAction::Import) {
                    continue;
                }
                if menu::item(ui, icon, label, shortcut) {
                    action = Some(command);
                }
            }
            action
        })
        .and_then(|popup| popup.inner)
}
