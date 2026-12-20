use astrae_render::EditorShading;
use egui::{Align, Color32, Frame, Layout, Rect, RichText, Ui, UiBuilder};

use crate::{
    components::{
        icon,
        surface::{Effect, Surface},
        toggle::Toggle,
    },
    editor::Editor,
    theme::{self, EDGE, Icon, MUTED, TEXT},
    view::{Tool, View, shading_rect},
};

pub(super) fn shading_buttons(ui: &mut Ui, view: &mut View, outer: Rect) {
    egui::Area::new(egui::Id::new("shading"))
        .fixed_pos(shading_rect(outer).min)
        .movable(false)
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(Color32::from_rgb(12, 13, 17))
                .corner_radius(6.)
                .stroke(egui::Stroke::new(1.0_f32, EDGE))
                .inner_margin(2)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.;
                        for (mode, icon, hint) in [
                            (EditorShading::Wire, Icon::Globe, "Каркас — видны все рёбра"),
                            (
                                EditorShading::Solid,
                                Icon::Solid,
                                "Сплошной — форма без текстур",
                            ),
                            (
                                EditorShading::Material,
                                Icon::Material,
                                "Предпросмотр материалов — студийный свет",
                            ),
                            (
                                EditorShading::Lit,
                                Icon::Rendered,
                                "Рендер — свет и окружение сцены",
                            ),
                        ] {
                            let id = match mode {
                                EditorShading::Wire => "scene.shading.wire",
                                EditorShading::Solid => "scene.shading.solid",
                                EditorShading::Material => "scene.shading.material",
                                EditorShading::Lit => "scene.shading.rendered",
                            };
                            if Toggle::shading(icon, view.shading == mode, hint).show(ui, id) {
                                view.shading = mode;
                            }
                        }
                    });
                });
        });
}

pub(super) fn toolbar(ui: &mut Ui, top: f32, editor: &mut Editor, view: &mut View) {
    let rect = Rect::from_min_size(
        egui::pos2(ui.max_rect().left(), top),
        egui::vec2(ui.available_width(), 37.),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            let has_scene = editor.active_scene().is_some();
            Frame::new()
                .fill(Color32::from_rgb(26, 27, 34))
                .stroke(egui::Stroke::new(1.0_f32, EDGE))
                .corner_radius(7.)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if !has_scene {
                            ui.disable();
                        }
                        ui.spacing_mut().item_spacing.x = 0.;
                        for (index, (tool, icon, tip)) in [
                            (Tool::Select, Icon::Cursor, "Выделение · Q"),
                            (Tool::Move, Icon::Move, "Двигать · W"),
                            (Tool::Rotate, Icon::Rotate, "Поворот · E"),
                            (Tool::Scale, Icon::Scale, "Масштаб · R"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if index > 0 {
                                let (border, _) = ui
                                    .allocate_exact_size(egui::vec2(1., 29.), egui::Sense::hover());
                                ui.painter().vline(
                                    border.center().x,
                                    border.y_range(),
                                    egui::Stroke::new(1.0_f32, EDGE),
                                );
                            }
                            let id = match tool {
                                Tool::Select => "scene.tool.select",
                                Tool::Move => "scene.tool.move",
                                Tool::Rotate => "scene.tool.rotate",
                                Tool::Scale => "scene.tool.scale",
                            };
                            if Toggle::tool(icon, view.tool == tool, tip).show(ui, id) {
                                view.tool = tool;
                            }
                        }
                    });
                });
            Frame::new()
                .fill(theme::WELL)
                .stroke(egui::Stroke::new(1.0_f32, EDGE))
                .corner_radius(9.)
                .inner_margin(3)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if !has_scene {
                            ui.disable();
                        }
                        ui.spacing_mut().item_spacing.x = 2.;
                        if Toggle::toolbar(Icon::Box, view.local_space, "Локальное пространство")
                            .show(ui, "scene.local")
                        {
                            view.local_space = !view.local_space;
                        }
                        if Toggle::toolbar(
                            Icon::Magnet,
                            view.snap,
                            "Привязка · 0,25 ед. / 15° / 0,1",
                        )
                        .show(ui, "scene.snap")
                        {
                            view.snap = !view.snap;
                        }
                    });
                });
            let playing = editor.playing();
            if !has_scene && !playing {
                ui.label(
                    RichText::new("Откройте сцену в файловом менеджере")
                        .size(12.)
                        .color(MUTED),
                );
                return;
            }
            let (glyph, label, tint) = if playing {
                (Icon::Stop, "Остановить", Color32::from_rgb(255, 112, 94))
            } else {
                (Icon::Play, "Запустить", Color32::from_rgb(115, 219, 102))
            };
            let galley = ui.painter().layout_no_wrap(
                label.to_owned(),
                egui::FontId::proportional(13.),
                TEXT,
            );
            let (rect, play) = ui
                .allocate_exact_size(egui::vec2(galley.size().x + 45., 29.), egui::Sense::click());
            Surface::new(6.)
                .effect(Effect::Editor { strength: 1. })
                .paint(ui, &play);
            icon::paint(
                ui,
                glyph,
                tint,
                egui::pos2(rect.left() + 19., rect.center().y),
                16.,
            );
            ui.painter_at(rect).galley(
                egui::pos2(rect.left() + 34., rect.center().y - galley.size().y * 0.5),
                galley,
                TEXT,
            );
            crate::mcp::inspect::response(ui, "scene.play", "button", &play);
            play.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, play.enabled(), label)
            });
            if play.on_hover_text("F5").clicked() {
                let result = editor.toggle_play();
                editor.report(result);
            }
        },
    );
}
