use egui::{Align, Color32, Frame, Layout, Rect, RichText, Ui, UiBuilder};

use crate::{
    components::{
        button::Button,
        icon,
        surface::{Effect, Surface},
        toggle::Toggle,
    },
    editor::Editor,
    project_manifest::settings::Shading,
    theme::{self, EDGE, Icon, MUTED, TEXT},
    view::{Tool, View, shading_rect},
};

pub(super) fn shading_buttons(
    ui: &mut Ui,
    view: &mut View,
    outer: Rect,
    choice: &mut Option<Shading>,
) {
    egui::Area::new(egui::Id::unique("shading"))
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
                            (Shading::Wire, Icon::Globe, "Каркас — видны все рёбра"),
                            (Shading::Solid, Icon::Solid, "Сплошной — форма без текстур"),
                            (
                                Shading::Material,
                                Icon::Material,
                                "Предпросмотр материалов — студийный свет",
                            ),
                            (
                                Shading::Lit,
                                Icon::Rendered,
                                "Рендер — свет и окружение сцены",
                            ),
                        ] {
                            let id = match mode {
                                Shading::Wire => "scene.shading.wire",
                                Shading::Solid => "scene.shading.solid",
                                Shading::Material => "scene.shading.material",
                                Shading::Lit => "scene.shading.rendered",
                            };
                            if Toggle::shading(icon, view.shading == mode.into(), hint).show(ui, id)
                            {
                                view.shading = mode.into();
                                *choice = Some(mode);
                            }
                        }
                    });
                });
        });
}

pub(super) fn reveal_button(ui: &mut Ui, id: &str) -> bool {
    let label = "Показать в файловом менеджере";
    let button = if ui.available_width() > 350. {
        Button::action("К файлу")
            .icon(Icon::Folder, true)
            .tooltip(label)
    } else {
        Button::icon_only(Icon::Folder, label).size([29., 29.])
    };
    let reveal = ui.add(button);
    crate::mcp::inspect::response(ui, id, "button", &reveal);
    reveal.clicked()
}

fn model_toolbar(ui: &mut Ui, editor: &mut Editor, view: &View, model: &mut View) {
    let Some(path) = editor.active_tab().and_then(|t| t.path.clone()) else {
        return;
    };
    ui.spacing_mut().item_spacing.x = 6.;
    let compact = ui.available_width() < 715.;
    let reset = ui.add(if compact {
        Button::icon_only(Icon::Fit, "Сбросить вид · F").size([29., 29.])
    } else {
        Button::action("Сбросить вид")
            .icon(Icon::Fit, true)
            .tooltip("Сбросить вид · F")
    });
    crate::mcp::inspect::response(ui, "model.reset", "button", &reset);
    if reset.clicked() {
        model.reset_model_camera();
    }
    if reveal_button(ui, "model.reveal") {
        editor.browser.reveal(path.clone());
    }
    if let Some(index) = editor.placement_scene() {
        let hint = format!("Добавить в сцену «{}»", editor.tabs[index].document.name);
        let place = ui.add(if compact {
            Button::icon_only(Icon::Layer, &hint).size([29., 29.])
        } else {
            Button::action("Добавить в сцену")
                .icon(Icon::Layer, true)
                .tooltip(&hint)
        });
        crate::mcp::inspect::response(ui, "model.place", "button", &place);
        if place.clicked() {
            let result = editor.place_asset(path.clone(), view.placement());
            editor.report(result);
        }
    }
    crate::sidebar::environment::model_picker(ui, editor);
    ui.add_space(4.);
    let name = path.to_string_lossy().replace('\\', "/");
    let note = "Вращение ПКМ · Масштаб колесом";
    let title = if ui.available_width() >= 430. {
        format!("{name}     ·     {note}")
    } else {
        name.clone()
    };
    ui.add(egui::Label::new(RichText::new(title).size(12.).color(MUTED)).truncate())
        .on_hover_text(format!("{name}\n{note}"));
}

fn web_menu(ui: &mut Ui, editor: &mut Editor) {
    use crate::{components::menu, editor::WebOpen, mcp::inspect};

    let (rect, _) = ui.allocate_exact_size(egui::vec2(34., 30.), egui::Sense::hover());
    let button = Button::flat_icon(Icon::Globe, "Веб-версия")
        .tooltip("Собрать и открыть игру в браузере")
        .icon_size(17.)
        .tint(if editor.building_game() { MUTED } else { TEXT })
        .show_at(ui, rect, "scene.web");
    inspect::response(ui, "scene.web", "button", &button);
    menu::popup(&button).width(242.).show(|ui| {
        ui.spacing_mut().item_spacing.y = 2.;
        menu::header(ui, "ВЕБ-ВЕРСИЯ");
        let path = editor.web_directory();
        let ready = path.join("index.html").is_file() && path.join("game.json").is_file();
        let build = ui
            .add_enabled(
                !editor.playing() && !editor.building_game(),
                Button::menu(Icon::Hammer, "Собрать для браузера", ""),
            )
            .on_hover_text("Собрать сохранённые файлы проекта в dist/web")
            .on_disabled_hover_text("Дождитесь завершения сборки или остановите игру");
        inspect::response(ui, "scene.web.build", "button", &build);
        if build.clicked() {
            ui.close();
            let result = editor.build_web();
            editor.report(result);
        }
        for (id, icon, label, mode, tip) in [
            (
                "scene.web.open",
                Icon::Play,
                "Открыть в браузере",
                WebOpen::Play,
                "Запустить готовую сборку на локальном сервере",
            ),
            (
                "scene.web.stats",
                Icon::Monitor,
                "Открыть со счётчиком FPS",
                WebOpen::Stats,
                "Показать частоту кадров, разрешение и время кадра",
            ),
            (
                "scene.web.folder",
                Icon::Folder,
                "Показать в папке",
                WebOpen::Folder,
                "Открыть папку dist/web",
            ),
        ] {
            let action = ui
                .add_enabled(
                    ready && !editor.building_game(),
                    Button::menu(icon, label, ""),
                )
                .on_hover_text(tip)
                .on_disabled_hover_text(if ready {
                    "Дождитесь завершения сборки"
                } else {
                    "Сначала соберите игру для браузера"
                });
            inspect::response(ui, id, "button", &action);
            if action.clicked() {
                ui.close();
                let result = editor.open_web(mode);
                editor.report(result);
            }
        }
    });
}

pub(super) fn toolbar(
    ui: &mut Ui,
    top: f32,
    editor: &mut Editor,
    view: &mut View,
    model: &mut View,
) {
    let rect = Rect::from_min_size(
        egui::pos2(ui.max_rect().left(), top),
        egui::vec2(ui.available_width(), 37.),
    );
    let rect = super::settings::toolbar_button(ui, rect, editor, false);
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect.expand2(egui::vec2(0., 4.))));
            if editor.active_tab().is_some_and(|tab| tab.is_model) && !editor.playing() {
                model_toolbar(ui, editor, view, model);
                return;
            }
            ui.spacing_mut().item_spacing.x = 12.;
            let has_scene = editor.active_scene().is_some();
            Frame::new()
                .fill(Color32::from_rgb(26, 27, 34))
                .stroke(egui::Stroke::new(1.0_f32, EDGE))
                .corner_radius(7.)
                .show(ui, |ui| {
                    ui.spacing_mut().interact_size.y = 29.;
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
                    ui.spacing_mut().interact_size.y = 29.;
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
                        if Toggle::toolbar(Icon::Magnet, view.snap, "Привязка к шагу")
                            .show_with_tooltip(ui, "scene.snap", |ui| {
                                let steps = view.steps;
                                ui.label(
                                    format!(
                                        "Привязка · {} / {}° / {}",
                                        steps.movement, steps.rotation, steps.scale
                                    )
                                    .replace('.', ","),
                                );
                                ui.small("Настройки проекта → 3D-вид");
                            })
                        {
                            view.snap = !view.snap;
                        }
                    });
                });
            let playing = editor.playing();
            if !has_scene && !playing {
                web_menu(ui, editor);
                ui.label(
                    RichText::new("Откройте сцену в файловом менеджере")
                        .size(12.)
                        .color(MUTED),
                );
                return;
            }
            let busy = editor.building_game();
            let (bounds, _) = ui.allocate_exact_size(egui::Vec2::splat(30.), egui::Sense::hover());
            if busy {
                egui::Spinner::new()
                    .size(17.)
                    .color(theme::GOLD)
                    .paint_at(ui, bounds);
            } else {
                let build = Button::flat_icon(Icon::Hammer, "Собрать игру")
                    .tooltip("Собрать игру из сохранённых файлов проекта")
                    .icon_size(18.)
                    .tint(if playing { MUTED } else { theme::GOLD })
                    .show_at(ui, bounds, "scene.build");
                crate::mcp::inspect::response(ui, "scene.build", "button", &build);
                if build.clicked() {
                    let result = editor.build_game();
                    editor.report(result);
                }
            }
            if busy {
                ui.disable();
            }
            web_menu(ui, editor);
            let (glyph, label, tint) = if playing {
                (Icon::Stop, "Остановить", Color32::from_rgb(255, 112, 94))
            } else {
                (
                    Icon::Play,
                    "Запустить игру",
                    Color32::from_rgb(115, 219, 102),
                )
            };
            let reserve = if playing {
                0.
            } else {
                ui.spacing().item_spacing.x + 32.
            };
            let play = play_button(ui, "scene.play", glyph, label, tint, reserve);
            if play.on_hover_text(format!("{label} · F5")).clicked() {
                view.cancel_gesture(editor);
                let result = editor.toggle_play();
                editor.report(result);
            } else if !playing && let Some(tab) = editor.active_scene() {
                let hint = format!(
                    "Запустить сцену «{}» без главного меню · F6",
                    tab.document.name
                );
                let scene = play_button(
                    ui,
                    "scene.play_active",
                    Icon::PlayScene,
                    "Запустить сцену",
                    theme::GOLD,
                    0.,
                );
                if scene.on_hover_text(hint).clicked() {
                    view.cancel_gesture(editor);
                    let result = editor.toggle_active_scene();
                    editor.report(result);
                }
            }
        },
    );
}

fn play_button(
    ui: &mut Ui,
    id: &str,
    glyph: Icon,
    label: &str,
    tint: Color32,
    reserve: f32,
) -> egui::Response {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), egui::FontId::proportional(13.), TEXT);
    let width = galley.size().x + 45.;
    let compact = width + reserve > ui.available_width();
    let size = egui::vec2(if compact { 32. } else { width }, 29.);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    Surface::new(6.)
        .effect(Effect::Editor { strength: 1. })
        .paint(ui, &response);
    let center = if compact {
        rect.center()
    } else {
        rect.left_center() + egui::vec2(19., 0.)
    };
    icon::paint(
        ui,
        glyph,
        if response.enabled() { tint } else { MUTED },
        center,
        18.,
    );
    if !compact {
        ui.painter_at(rect).galley(
            egui::pos2(rect.left() + 34., rect.center().y - galley.size().y * 0.5),
            galley,
            TEXT,
        );
    }
    crate::mcp::inspect::response(ui, id, "button", &response);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), label));
    response
}

#[test]
fn web_menu_opens_and_closes_without_building_or_changing_the_document() {
    use egui::{Event, PointerButton};
    for scale in [1.0, 1.5] {
        let (project, _) = crate::checks::project();
        let mut editor = Editor::new(project.path(), "unused".into()).unwrap();
        let revision = editor.tabs[0].draft_revision();
        let ctx = egui::Context::default();
        theme::style(&ctx);
        ctx.set_pixels_per_point(scale);
        let mut draw = |events| {
            let mut anchor = egui::Pos2::ZERO;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(350., 260.),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                anchor = ui.cursor().min + egui::vec2(16., 15.);
                web_menu(ui, &mut editor);
            });
            // This test exercises input and layout without a GPU renderer.
            output.textures_delta.clear();
            anchor
        };
        draw(vec![]);
        let pos = draw(vec![]);
        for pressed in [true, false] {
            draw(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
        draw(vec![]);
        assert!(egui::Popup::is_any_open(&ctx));
        draw(vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        draw(vec![]);
        assert!(!egui::Popup::is_any_open(&ctx));
        assert!(!editor.building_game());
        assert_eq!(editor.tabs[0].draft_revision(), revision);
    }
}
