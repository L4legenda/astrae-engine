use astrae_assets::project::{PlayerWindow, WindowMode};
use egui::{Align2, FontId, Sense, Ui, vec2};
use std::path::Path;

use super::controls::{self, caption, hint, input, number, segments, toggle};
use crate::{
    components::{button::Button, focus, input::TextInput, menu},
    editor::{
        Editor,
        settings::{ProjectDialog, Section},
    },
    mcp::inspect,
    project_manifest::settings::{Shading, SnapSteps, Viewport},
    theme::{Icon, TEXT},
};

pub(super) fn show(ui: &mut Ui, editor: &Editor, draft: &mut ProjectDialog) {
    let (title, resettable) = match draft.section {
        Section::General => ("Общие", false),
        Section::Startup => ("Запуск", false),
        Section::Window => ("Окно игры", true),
        Section::Viewport => ("3D-вид", true),
        Section::Translations => return,
    };
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.), Sense::hover());
    ui.painter().text(
        header.left_center(),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(18.),
        TEXT,
    );
    if resettable {
        let reset = Button::action("Сбросить")
            .tooltip("Вернуть стандартные значения в этом разделе")
            .show_at(ui, header.with_min_x(header.right() - 90.), "reset");
        inspect::response(ui, "modal.settings.reset", "button", &reset);
        if reset.clicked() {
            match draft.section {
                Section::Window => draft.settings.window = PlayerWindow::default(),
                Section::Viewport => draft.settings.viewport = Viewport::default(),
                _ => {}
            }
        }
    }
    ui.add_space(5.);
    match draft.section {
        Section::General => general(ui, editor, draft),
        Section::Startup => startup(ui, editor, draft),
        Section::Window => window(ui, draft, editor.player_override()),
        Section::Viewport => viewport(ui, &mut draft.settings.viewport),
        Section::Translations => {}
    }
}

fn general(ui: &mut Ui, editor: &Editor, draft: &mut ProjectDialog) {
    input(
        ui,
        "title",
        "Название проекта",
        &mut draft.title,
        "Введите название",
    );
    hint(
        ui,
        "Это название видно в редакторе и в списке недавних проектов.",
    );
    ui.add_space(12.);
    let root = editor.manifest_path.parent().unwrap();
    controls::path(ui, "copy_project", "Папка проекта", root);
    ui.add_space(7.);
    controls::path(
        ui,
        "copy_assets",
        "Папка ресурсов",
        &root.join(&draft.original.asset_root),
    );
    hint(
        ui,
        "Пути доступны для копирования. Смена названия не переименует папки.",
    );
}

fn startup(ui: &mut Ui, editor: &Editor, draft: &mut ProjectDialog) {
    toggle(
        ui,
        "restore_tabs",
        "Восстанавливать открытые вкладки",
        &mut draft.settings.restore_tabs,
    );
    hint(
        ui,
        if draft.settings.restore_tabs {
            "Стартовая сцена откроется, если ещё нет сохранённого набора вкладок."
        } else {
            "При открытии проекта редактор загрузит только стартовую сцену."
        },
    );
    ui.add_space(6.);
    caption(ui, "Стартовая сцена");
    scene_selector(
        ui,
        editor.active_scene().and_then(|tab| tab.source_path()),
        draft,
    );
    ui.add_space(7.);
    input(
        ui,
        "game",
        "Идентификатор игры для F5",
        &mut draft.game,
        "Встроенный плеер Astrae",
    );
    if editor.player_override() {
        hint(ui, "Сейчас плеер задан параметром --player.");
    } else if draft.game.trim().is_empty() {
        hint(
            ui,
            "Оставьте поле пустым для встроенного плеера. F5 запускает активную сцену.",
        );
    } else if astrae_assets::project::valid_game_id(draft.game.trim()) {
        toggle(
            ui,
            "play_from_menu",
            "F5 · Начинать с главного меню",
            &mut draft.settings.play_from_menu,
        );
        hint(
            ui,
            "F5 и F6 запускают готовую игру. После изменения кода нажмите «Собрать игру». F6 открывает активную сцену в обход меню.",
        );
    }
}

fn scene_selector(ui: &mut Ui, current: Option<&Path>, draft: &mut ProjectDialog) {
    let Some(chosen) = draft.startup.as_deref() else {
        hint(
            ui,
            "Сохраните сцену в проекте, чтобы выбрать её для запуска.",
        );
        return;
    };
    let current = current.filter(|p| *p != chosen && draft.original.scene_paths().any(|f| f == *p));
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
    let mut slot = r;
    if let Some(path) = current {
        let button = r.with_min_x(r.right() - 94.).shrink2(vec2(0., 2.));
        let choose = Button::action("Текущая")
            .tooltip("Сделать текущую сцену стартовой")
            .show_at(ui, button, "use-current");
        inspect::response(ui, "modal.settings.use_current", "button", &choose);
        if choose.clicked() {
            draft.startup = Some(path.to_owned());
        }
        slot.max.x = button.left() - 8.;
    }
    let resp = controls::field_button(
        ui,
        slot,
        "scene",
        &draft.startup.as_ref().unwrap().to_string_lossy(),
        Icon::Layer,
    );
    if resp.clicked() {
        draft.scene_filter.clear();
    }
    menu::popup(&resp)
        .width(slot.width())
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width((slot.width() - 14.).max(140.));
            ui.spacing_mut().item_spacing.y = 2.;
            let filter = draft.original.scene_paths().nth(6).is_some();
            if filter {
                let search = ui.add(TextInput::new(&mut draft.scene_filter, "Найти сцену"));
                focus::ring(ui, &search);
                inspect::response(ui, "modal.settings.scene_search", "input", &search);
            }
            let query = draft.scene_filter.trim().to_lowercase();
            let paths: Vec<_> = draft
                .original
                .scene_paths()
                .enumerate()
                .filter(|(_, p)| {
                    query.is_empty() || p.to_string_lossy().to_lowercase().contains(&query)
                })
                .collect();
            if paths.is_empty() {
                hint(ui, "Сцены не найдены");
                return;
            }
            let max_height = (ui.ctx().content_rect().height() * 0.34).clamp(72., 228.);
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .show_rows(ui, 30., paths.len(), |ui, range| {
                    for &(i, path) in &paths[range] {
                        if controls::item(
                            ui,
                            ui.scope_id().with(("scene", i)),
                            &path.to_string_lossy(),
                            draft.startup.as_deref() == Some(path),
                            format_args!("modal.settings.scene.{i}"),
                        ) {
                            draft.startup = Some(path.to_owned());
                            ui.close();
                        }
                    }
                });
        });
}

fn window(ui: &mut Ui, draft: &mut ProjectDialog, overridden: bool) {
    let window = &mut draft.settings.window;
    hint(
        ui,
        if overridden || !draft.game.trim().is_empty() {
            "Эти параметры действуют во встроенном плеере. Отдельная игра управляет окном сама."
        } else {
            "Изменения вступят в силу при следующем запуске встроенного плеера."
        },
    );
    ui.add_space(2.);
    caption(ui, "Режим окна");
    segments(
        ui,
        "mode",
        &mut window.mode,
        &[
            (WindowMode::Windowed, "Оконный", Icon::Monitor),
            (WindowMode::Maximized, "Развёрнутый", Icon::Maximize),
            (WindowMode::Fullscreen, "На весь экран", Icon::Fit),
        ],
    );
    ui.add_enabled_ui(window.mode == WindowMode::Windowed, |ui| {
        ui.columns(2, |cols| {
            number(
                &mut cols[0],
                "width",
                "Ширина",
                &mut window.width,
                PlayerWindow::WIDTH,
                1.,
                0,
            );
            number(
                &mut cols[1],
                "height",
                "Высота",
                &mut window.height,
                PlayerWindow::HEIGHT,
                1.,
                0,
            );
        });
        toggle(
            ui,
            "resizable",
            "Разрешить изменение размера окна",
            &mut window.resizable,
        );
    });
    toggle(
        ui,
        "vsync",
        "Вертикальная синхронизация (VSync)",
        &mut window.vsync,
    );
}

fn viewport(ui: &mut Ui, vp: &mut Viewport) {
    caption(ui, "Отображение сцены");
    segments(
        ui,
        "shading",
        &mut vp.shading,
        &[
            (Shading::Wire, "Каркас", Icon::Globe),
            (Shading::Solid, "Сплошной", Icon::Solid),
            (Shading::Material, "Материал", Icon::Material),
            (Shading::Lit, "Свет сцены", Icon::Rendered),
        ],
    );
    toggle(ui, "grid", "Показывать сетку", &mut vp.grid);
    toggle(ui, "local", "Локальные оси объектов", &mut vp.local_space);
    toggle(ui, "snap", "Привязка к шагу", &mut vp.snap);
    ui.columns(3, |cols| {
        number(
            &mut cols[0],
            "movement",
            "Перемещение",
            &mut vp.steps.movement,
            SnapSteps::MOVEMENT,
            0.01,
            3,
        );
        number(
            &mut cols[1],
            "rotation",
            "Поворот, °",
            &mut vp.steps.rotation,
            SnapSteps::ROTATION,
            0.5,
            1,
        );
        number(
            &mut cols[2],
            "scale",
            "Масштаб",
            &mut vp.steps.scale,
            SnapSteps::SCALE,
            0.01,
            3,
        );
    });
    hint(
        ui,
        "Шаг перемещения действует и при перетаскивании моделей в сцену.",
    );
}
