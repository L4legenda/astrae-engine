use egui::{
    Align, Color32, Frame, Layout, Rect, Ui, UiBuilder, Vec2,
    scroll_area::{ScrollBarVisibility, ScrollSource},
};
use winit::window::Window;

use crate::{
    components::{
        icon, menu,
        surface::{Effect, Surface},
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
    let (header, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.), egui::Sense::hover());
    let controls = Rect::from_min_max(
        header.right_top() - egui::vec2(111., 0.),
        header.right_bottom(),
    );
    let brand = Rect::from_min_size(
        header.min,
        egui::vec2(
            (controls.left() - header.left() - 65.).clamp(75., 190.),
            header.height(),
        ),
    );
    let tabs = Rect::from_min_max(
        brand.right_top() + egui::vec2(8., -3.),
        controls.left_bottom() - egui::vec2(8., 3.),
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
                        if editor.tabs.is_empty() {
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
                            let (open, dismiss) = scene_tab(ui, tab, editor.active == i);
                            if let Some(command) = scene_menu(&open, !tab.is_model) {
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
                        if let Some(index) = close {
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
    match title_bar::window_controls(
        ui,
        controls,
        placement.maximized(window),
        ControlStyle::Editor,
    ) {
        Some(WindowAction::Close) => {
            view.finish_editing(editor);
            editor.request_exit();
        }
        Some(WindowAction::ToggleMaximize) => placement.toggle(window),
        Some(WindowAction::Minimize) => window.set_minimized(true),
        None => {}
    }
    [
        Rect::from_min_max(header.min, egui::pos2(tabs.left(), header.bottom())),
        Rect::from_min_max(
            egui::pos2(tabs_end.clamp(tabs.left(), controls.left()), header.top()),
            controls.left_bottom(),
        ),
    ]
}

pub(crate) fn scene_tab(ui: &mut Ui, tab: &Tab, active: bool) -> (egui::Response, egui::Response) {
    let dirty = tab.dirty_for_display();
    ui.push_id(tab.id, |ui| {
        Frame::new()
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
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let name = &tab.document.name;
                    let font = egui::FontId::proportional(13.);
                    let width = ui
                        .fonts_mut(|fonts| fonts.layout_no_wrap(name.clone(), font, TEXT).size().x);
                    let (rect, open) = ui.allocate_exact_size(
                        egui::vec2((width + 31.).clamp(120., 240.), 26.),
                        egui::Sense::click(),
                    );
                    Surface::new(6.)
                        .effect(Effect::Editor { strength: 1. })
                        .paint(ui, &open);
                    let tile = Rect::from_center_size(
                        egui::pos2(rect.left() + 13., rect.center().y),
                        Vec2::splat(20.),
                    );
                    ui.painter().rect(
                        tile,
                        5.,
                        theme::ACTIVE,
                        egui::Stroke::new(1.0_f32, EDGE),
                        egui::StrokeKind::Inside,
                    );
                    icon::paint_rect(
                        ui,
                        if tab.is_model { Icon::Box } else { Icon::Layer },
                        FOCUS,
                        tile.shrink(3.),
                    );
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
                            name.clone()
                        };
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Button,
                            open.enabled(),
                            active,
                            label,
                        )
                    });

                    let (close_rect, close) =
                        ui.allocate_exact_size(egui::vec2(24., 26.), egui::Sense::click());
                    if !dirty || open.hovered() || close.hovered() || close.has_focus() {
                        Surface::new(6.)
                            .effect(Effect::Editor { strength: 1. })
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
                            egui::WidgetType::Button,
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
