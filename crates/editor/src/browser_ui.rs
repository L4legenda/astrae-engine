use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use egui::{
    Align, Align2, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2,
    scroll_area::{ScrollBarVisibility, ScrollSource},
    vec2,
};

mod card;
mod navigation;
mod tree;

use card::{card, card_action};
use navigation::navigation;
use tree::folder_row;

use crate::{
    components::{
        empty::EmptyState,
        input::{self, SearchStyle},
        menu,
        panel::PanelBackground,
        region as region_ui,
    },
    editor::{Dialog, Editor},
    effects::StarPanel,
    files::Entry,
    theme::{
        self, BROWSER_FILTER, BROWSER_SIDEBAR, BROWSER_STATUS, BROWSER_TOOLBAR, CARD,
        CARD_GAP as GAP, CARD_HEIGHT, EDGE, Icon, MUTED, horizon,
    },
    thumbnails::Thumbnails,
    view::View,
};

#[derive(Default)]
pub struct Drawer {
    thumbnails: Thumbnails,
    active_breadcrumb: Option<egui::TextureHandle>,
}

enum Action {
    Enter(PathBuf),
    Back,
    Forward,
    Up,
    Refresh,
    Collapse,
    Expand(PathBuf),
    Choose(PathBuf),
    Open(PathBuf),
    Drag(PathBuf),
    Move(PathBuf),
    DropIn(PathBuf, PathBuf),
    Duplicate(PathBuf),
    Delete(PathBuf),
    NewFolder,
    NewScene,
}

impl Action {
    fn apply(self, editor: &mut Editor, view: &View) {
        match self {
            Self::Enter(path) => editor.browser.enter(path),
            Self::Back => editor.browser.back(),
            Self::Forward => editor.browser.forward(),
            Self::Up => editor.browser.up(),
            Self::Refresh => {
                let result = editor.refresh();
                editor.report(result);
            }
            Self::Collapse => editor.browser.visible = false,
            Self::Expand(path) => {
                if !editor.browser.expanded.remove(&path) {
                    editor.browser.expanded.insert(path);
                }
            }
            Self::Choose(path) => editor.browser.selected = Some(path),
            Self::Open(path) => {
                if astrae_assets::files::is_scene_path(&path) {
                    let result = editor.open(path);
                    editor.report(result);
                } else if astrae_assets::files::is_model(&path) {
                    let result = if editor.active_scene().is_some() {
                        editor.add_model(path, view.placement())
                    } else {
                        editor.open_model(path)
                    };
                    editor.report(result);
                }
            }
            Self::Drag(path) => editor.dragged_model = Some(path),
            Self::Move(path) => {
                editor.dialog = Some(Dialog::Move {
                    path: path.to_string_lossy().into_owned(),
                    old: path,
                })
            }
            Self::DropIn(path, folder) => {
                editor.dragged_model = None;
                if let Some(name) = path.file_name() {
                    let result = editor.move_file(&path, &folder.join(name));
                    editor.report(result);
                }
            }
            Self::Duplicate(path) => {
                let result = editor.duplicate_file(&path);
                editor.report(result);
            }
            Self::Delete(path) => editor.dialog = Some(Dialog::DeleteFile(path)),
            Self::NewFolder => editor.request_new_folder(),
            Self::NewScene => editor.request_new_scene_in_folder(),
        }
    }
}

fn folder_drop(response: &egui::Response, folder: &Path, action: &mut Option<Action>) -> bool {
    let accepts = |path: &Path| !folder.starts_with(path) && path.parent() != Some(folder);
    let hovered = response
        .dnd_hover_payload::<PathBuf>()
        .is_some_and(|path| accepts(&path));
    if hovered && let Some(path) = response.dnd_release_payload::<PathBuf>() {
        *action = Some(Action::DropIn(path.as_ref().clone(), folder.to_owned()));
    }
    hovered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_file_on_a_folder_moves_it() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join("assets");
        std::fs::create_dir_all(root.join("Archive")).unwrap();
        std::fs::write(root.join("notes.txt"), b"test asset").unwrap();
        let mut editor = Editor::new(project.path(), PathBuf::new()).unwrap();
        let ctx = egui::Context::default();
        let position = pos2(24., 24.);
        let frame = |pressed, action: &mut Option<Action>| {
            let events = vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320., 240.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.interact(
                        Rect::from_min_size(egui::Pos2::ZERO, vec2(112., 48.)),
                        ui.id().with("folder"),
                        Sense::click(),
                    );
                    folder_drop(&response, Path::new("Archive"), action);
                },
            );
        };
        let mut action = None;
        frame(true, &mut action);
        assert!(action.is_none());
        egui::DragAndDrop::set_payload(&ctx, PathBuf::from("notes.txt"));
        frame(false, &mut action);
        let action = action.expect("folder drop should produce an action");
        assert!(matches!(action, Action::DropIn(..)));
        action.apply(&mut editor, &View::default());
        assert!(!root.join("notes.txt").exists());
        assert_eq!(
            std::fs::read(root.join("Archive/notes.txt")).unwrap(),
            b"test asset"
        );
    }
}

impl Drawer {
    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor, view: &View) {
        let rect = ui.max_rect();
        let clip = rect.intersect(ui.clip_rect());
        if !clip.is_positive() {
            return;
        }
        let painter = ui.painter_at(clip);
        PanelBackground::panel()
            .stars(StarPanel::Drawer)
            .paint(ui, rect);
        let border = 2.;
        let toolbar = Rect::from_min_size(
            rect.min + vec2(0., border),
            vec2(rect.width(), BROWSER_TOOLBAR),
        );
        let footer =
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - BROWSER_STATUS), rect.max);
        let body = Rect::from_min_max(
            pos2(rect.left(), toolbar.bottom()),
            pos2(rect.right(), footer.top()),
        );
        let folders = Rect::from_min_size(
            body.min,
            vec2(BROWSER_SIDEBAR.min(body.width() * 0.4), body.height()),
        );
        let content = Rect::from_min_max(pos2(folders.right(), body.top()), body.max);
        PanelBackground::chrome().paint(ui, toolbar);
        PanelBackground::well().paint(ui, folders);
        PanelBackground::chrome().paint(ui, footer);
        for y in [toolbar.bottom(), footer.top()] {
            painter.hline(rect.x_range(), y, Stroke::new(1.0_f32, EDGE));
        }
        painter.vline(
            folders.right(),
            folders.y_range(),
            Stroke::new(1.0_f32, EDGE),
        );
        horizon(
            &painter,
            Rect::from_min_size(rect.min, vec2(rect.width(), border)),
        );
        painter.rect_filled(
            Rect::from_center_size(pos2(rect.center().x, rect.top() + 3.), vec2(38., 2.)),
            1.,
            EDGE,
        );

        let mut action = None;
        let path = editor.browser.folder.clone();
        let mut header = region_ui::region(
            ui,
            "drawer_navigation",
            Rect::from_min_max(toolbar.min + vec2(10., 0.), toolbar.max - vec2(10., 1.)),
            Layout::left_to_right(Align::Center),
        );
        let active_breadcrumb = self
            .active_breadcrumb
            .get_or_insert_with(|| theme::active_gradient_texture(ui.ctx()))
            .id();
        navigation(&mut header, &editor.browser, active_breadcrumb, &mut action);
        let filter = Rect::from_min_size(
            content.min + vec2(12., 8.),
            vec2((content.width() - 24.).clamp(0., 480.), 29.),
        );
        input::search(
            ui,
            filter,
            &mut editor.browser.query,
            "Поиск файлов и папок…",
            ui.id().with("asset_search"),
            SearchStyle::Compact,
        );

        let browser = &editor.browser;
        let browsable = browser
            .entries
            .iter()
            .filter(|entry| shown_in_browser(entry));
        let query = browser.query.trim().to_lowercase();
        let entries: Vec<&Entry> = browsable
            .clone()
            .filter(|entry| {
                if query.is_empty() {
                    entry.path.parent() == Some(path.as_path())
                } else {
                    entry.path.starts_with(&path)
                        && (filename(&entry.path).to_lowercase().contains(&query)
                            || browser.catalog_item(&entry.path).is_some_and(|item| {
                                item.label.to_lowercase().contains(&query)
                                    || item.category.to_lowercase().contains(&query)
                            }))
                }
            })
            .collect();
        let mut children = HashMap::<&Path, Vec<&Path>>::new();
        for entry in browsable.filter(|entry| entry.directory) {
            if let Some(parent) = entry.path.parent() {
                children.entry(parent).or_default().push(&entry.path);
            }
        }

        painter.text(
            folders.min + vec2(14., 21.),
            Align2::LEFT_CENTER,
            "ПАПКИ ПРОЕКТА",
            FontId::proportional(10.),
            MUTED,
        );
        let tree_rect = Rect::from_min_max(folders.min + vec2(6., 41.), folders.max - vec2(6., 0.));
        let mut tree =
            region_ui::region(ui, "drawer_tree", tree_rect, Layout::top_down(Align::Min));
        egui::ScrollArea::vertical()
            .id_salt("paths")
            .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
            .scroll_source(ScrollSource::MOUSE_WHEEL)
            .show(&mut tree, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                folder_row(ui, browser, &children, Path::new(""), 0, &mut action);
            });

        self.thumbnails.update(ui.ctx(), browser.revision);
        let grid_rect = Rect::from_min_max(
            content.min + vec2(12., BROWSER_FILTER),
            content.max - vec2(12., 0.),
        );
        let mut hovered = None;
        if entries.is_empty() {
            let message = if query.is_empty() {
                "Папка пуста"
            } else {
                "Ничего не найдено"
            };
            let detail = if query.is_empty() {
                "ПКМ — создать папку"
            } else {
                "Попробуйте другое название или расширение файла"
            };
            EmptyState::new(message)
                .hint(detail)
                .title_size(16.)
                .hint_size(12.)
                .top(42.)
                .show(ui, grid_rect);
        }
        let mut grid = region_ui::region(
            ui,
            ("drawer_grid", &path, &query),
            grid_rect,
            Layout::top_down(Align::Min),
        );
        grid.spacing_mut().item_spacing = Vec2::splat(GAP);
        let background = grid.interact(grid_rect, grid.id().with("empty_area"), Sense::click());
        menu(&background, &path, None, &mut action);
        let columns = ((grid_rect.width() + GAP) / (CARD + GAP)).floor().max(1.) as usize;
        egui::ScrollArea::vertical()
            .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
            .scroll_source(ScrollSource::MOUSE_WHEEL)
            .show_rows(
                &mut grid,
                CARD_HEIGHT,
                entries.len().div_ceil(columns),
                |ui, rows| {
                    for row in rows {
                        ui.horizontal(|ui| {
                            let end = ((row + 1) * columns).min(entries.len());
                            for &entry in &entries[row * columns..end] {
                                let response =
                                    card(ui, &mut self.thumbnails, &editor.root, browser, entry);
                                if response.hovered() {
                                    hovered = Some(entry);
                                }
                                card_action(ui, response, entry, &mut action);
                            }
                        });
                    }
                },
            );
        let dir_count = entries.iter().filter(|entry| entry.directory).count();
        let detail = hovered.or_else(|| {
            entries
                .iter()
                .copied()
                .find(|entry| browser.selected.as_ref() == Some(&entry.path))
        });
        let info = detail.map_or_else(
            || "Перетащите модель в сцену · ПКМ — создать папку".to_owned(),
            |entry| {
                format!(
                    "{}    {}",
                    entry.path.to_string_lossy().replace('\\', "/"),
                    if entry.directory {
                        "Папка".into()
                    } else {
                        file_size(entry.bytes)
                    }
                )
            },
        );
        let mut bar = region_ui::region(
            ui,
            "drawer_status",
            footer.shrink2(vec2(12., 0.)),
            Layout::left_to_right(Align::Center),
        );
        bar.add(egui::Label::new(
            RichText::new(format!(
                "Папок: {dir_count}   ·   Файлов: {}",
                entries.len() - dir_count
            ))
            .size(11.)
            .color(MUTED),
        ));
        bar.add_space(6.);
        bar.add(egui::Label::new(RichText::new(info).size(11.).color(MUTED)).truncate());
        if let Some(action) = action {
            action.apply(editor, view);
        }
    }
}

pub fn asset_location(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        "Ассеты".into()
    } else {
        format!("Ассеты / {}", path.to_string_lossy().replace('\\', " / "))
    }
}

fn menu(
    response: &egui::Response,
    folder: &Path,
    entry: Option<(&Path, bool)>,
    action: &mut Option<Action>,
) {
    menu::context(response).show(|ui| {
        let heading = entry.map_or_else(
            || asset_location(folder),
            |(path, _)| filename(path).into_owned(),
        );
        menu::header(ui, &heading);
        if let Some((path, directory)) = entry {
            if (directory
                || astrae_assets::files::is_scene_path(path)
                || astrae_assets::files::is_model(path))
                && menu::item(ui, Icon::Open, "Открыть", "")
            {
                *action = Some(if directory {
                    Action::Enter(path.to_owned())
                } else {
                    Action::Open(path.to_owned())
                });
            }
            if menu::item(ui, Icon::Pencil, "Переименовать / переместить…", "")
            {
                *action = Some(Action::Move(path.to_owned()));
            }
            if !directory {
                if menu::item(ui, Icon::Copy, "Дублировать", "") {
                    *action = Some(Action::Duplicate(path.to_owned()));
                }
                if menu::item(ui, Icon::Close, "Удалить…", "") {
                    *action = Some(Action::Delete(path.to_owned()));
                }
            }
        }
        if menu::item(ui, Icon::Folder, "Создать папку", "Ctrl+Shift+N") {
            *action = Some(Action::NewFolder);
        }
        if menu::item(ui, Icon::Layer, "Создать сцену", "") {
            *action = Some(Action::NewScene);
        }
    });
}

fn shown_in_browser(entry: &Entry) -> bool {
    !astrae_assets::files::is_ignored(&entry.path)
}

fn filename(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

fn stem(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_stem().unwrap_or_default().to_string_lossy()
}

fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} КБ", bytes as f64 / 1024.)
    } else {
        format!("{:.1} МБ", bytes as f64 / (1024. * 1024.))
    }
}
