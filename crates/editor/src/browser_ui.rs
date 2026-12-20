use std::{
    collections::{HashMap, HashSet},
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
use tree::{folder_row, folder_rows};

use crate::{
    components::{
        empty::EmptyState,
        input::{self, SearchStyle},
        menu,
        panel::PanelBackground,
        region as region_ui,
    },
    editor::{Browser, Dialog, Editor, deletion::CardEffect},
    effects::{StarPanel, paint_black_hole, paint_delete_blocked},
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
    listing: Listing,
}

#[derive(Default)]
struct Listing {
    revision: Option<u64>,
    catalog_revision: Option<u64>,
    direct: HashMap<PathBuf, Vec<usize>>,
    descendants: HashMap<PathBuf, Vec<usize>>,
    search_terms: Vec<[String; 3]>,
    raw_query: String,
    folder: PathBuf,
    query: String,
    children: HashMap<PathBuf, Vec<PathBuf>>,
    expanded: HashSet<PathBuf>,
    folders: Vec<(PathBuf, usize)>,
    entries: Vec<usize>,
    folder_count: usize,
}

impl Listing {
    fn update(&mut self, browser: &Browser) {
        let refreshed = self.revision != Some(browser.revision);
        if refreshed {
            self.children.clear();
            self.direct.clear();
            self.descendants.clear();
            for (index, entry) in browser.entries.iter().enumerate() {
                if !shown_in_browser(entry) {
                    continue;
                }
                if let Some(parent) = entry.path.parent() {
                    self.direct
                        .entry(parent.to_owned())
                        .or_default()
                        .push(index);
                    if entry.directory {
                        self.children
                            .entry(parent.to_owned())
                            .or_default()
                            .push(entry.path.clone());
                    }
                }
                // Searching a folder also matches that folder's own name.
                for ancestor in entry.path.ancestors().skip(usize::from(!entry.directory)) {
                    self.descendants
                        .entry(ancestor.to_owned())
                        .or_default()
                        .push(index);
                }
            }
            self.revision = Some(browser.revision);
        }
        if refreshed || self.expanded != browser.expanded {
            self.expanded.clone_from(&browser.expanded);
            self.folders = folder_rows(&self.children, &self.expanded);
        }
        let catalog_changed = self.catalog_revision != Some(browser.catalog_revision);
        if refreshed || catalog_changed {
            let catalog: HashMap<_, _> = browser
                .catalog
                .iter()
                .map(|item| (item.asset.as_path(), item))
                .collect();
            self.search_terms.clear();
            self.search_terms
                .extend(browser.entries.iter().map(|entry| {
                    let (label, category) = catalog.get(entry.path.as_path()).map_or_else(
                        || (String::new(), String::new()),
                        |item| (item.label.to_lowercase(), item.category.to_lowercase()),
                    );
                    [filename(&entry.path).to_lowercase(), label, category]
                }));
            self.catalog_revision = Some(browser.catalog_revision);
        }
        let mut query_changed = false;
        if self.raw_query != browser.query {
            self.raw_query.clone_from(&browser.query);
            let query = self.raw_query.trim().to_lowercase();
            query_changed = self.query != query;
            self.query = query;
        }
        if !refreshed && !catalog_changed && !query_changed && self.folder == browser.folder {
            return;
        }
        self.folder.clone_from(&browser.folder);
        self.entries.clear();
        if self.query.is_empty() {
            self.entries
                .extend(self.direct.get(&self.folder).into_iter().flatten().copied());
        } else {
            self.entries.extend(
                self.descendants
                    .get(&self.folder)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|&index| {
                        self.search_terms[index]
                            .iter()
                            .any(|term| term.contains(&self.query))
                    }),
            );
        }
        self.folder_count = self
            .entries
            .iter()
            .filter(|&&index| browser.entries[index].directory)
            .count();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_search_uses_the_current_subtree_and_catalog_revision() {
        let root = tempfile::tempdir().unwrap();
        for file in ["a/deep/item.glb", "b/item.glb"] {
            let path = root.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, []).unwrap();
        }
        let mut browser = Browser::new(root.path()).unwrap();
        let mut listing = Listing::default();
        browser.enter("a".into());
        browser.query = " ITEM ".into();
        listing.update(&browser);
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(
            browser.entries[listing.entries[0]].path,
            Path::new("a/deep/item.glb")
        );

        browser.query = " Контейнер ".into();
        listing.update(&browser);
        assert!(listing.entries.is_empty());
        browser.catalog.push(crate::project_manifest::CatalogItem {
            asset: "a/deep/item.glb".into(),
            uid: None,
            label: "Контейнер".into(),
            category: "Модели".into(),
        });
        browser.catalog_revision += 1;
        listing.update(&browser);
        assert_eq!(listing.entries.len(), 1);
        browser.enter("b".into());
        listing.update(&browser);
        assert!(listing.entries.is_empty());
    }

    #[test]
    fn listing_updates_after_navigation_search_and_refresh() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("models")).unwrap();
        std::fs::write(root.path().join("models/crate.glb"), []).unwrap();
        let mut browser = Browser::new(root.path()).unwrap();
        let mut listing = Listing::default();
        listing.update(&browser);
        assert_eq!(listing.folder_count, 1);
        assert_eq!(listing.children[Path::new("")], [PathBuf::from("models")]);

        browser.enter("models".into());
        listing.update(&browser);
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(
            browser.entries[listing.entries[0]].path,
            Path::new("models/crate.glb")
        );
        browser.query = "sphere".into();
        listing.update(&browser);
        assert!(listing.entries.is_empty());

        std::fs::write(root.path().join("models/sphere.fbx"), []).unwrap();
        browser.entries = crate::files::scan(root.path()).unwrap();
        browser.revision += 1;
        listing.update(&browser);
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(
            browser.entries[listing.entries[0]].path,
            Path::new("models/sphere.fbx")
        );
    }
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
    EditPicture(PathBuf),
    NewPicture(PathBuf),
    Build,
    Drag(PathBuf),
    Move(PathBuf),
    DropIn(PathBuf, PathBuf),
    ImportFiles(PathBuf, Vec<PathBuf>),
    Duplicate(PathBuf),
    Delete(PathBuf),
    NewFolder,
    NewScene,
    NewStory(bool),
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
            Self::NewPicture(folder) => editor.new_picture(folder),
            Self::Build => {
                let result = editor.build_images(None);
                editor.report(result);
            }
            Self::EditPicture(path) => {
                let result = editor.open_image(path, true);
                editor.report(result);
            }
            Self::Open(path) => {
                if astrae_assets::files::is_scene_path(&path)
                    || astrae_assets::files::is_image(&path)
                    || astrae_assets::files::is_narrative(&path)
                {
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
            Self::ImportFiles(folder, sources) => {
                let result = editor.import_files(folder, sources);
                editor.report(result);
            }
            Self::Duplicate(path) => {
                let result = editor.duplicate_file(&path);
                editor.report(result);
            }
            Self::Delete(path) => editor.dialog = Some(Dialog::DeleteFile(path)),
            Self::NewFolder => editor.request_new_folder(),
            Self::NewStory(character) => {
                let result = editor.create_story(character);
                editor.report(result);
            }
            Self::NewScene => editor.request_new_scene_in_folder(),
        }
    }
}

// Folder targets get first choice. Consume the OS drop once, even if egui repeats layout.
fn external_drop(
    ctx: &egui::Context,
    rect: Rect,
    folder: &Path,
    action: &mut Option<Action>,
) -> bool {
    ctx.input_mut(|input| {
        if !input
            .pointer
            .hover_pos()
            .is_some_and(|pos| rect.contains(pos))
        {
            return false;
        }
        if !input.raw.dropped_files.is_empty() {
            let paths = std::mem::take(&mut input.raw.dropped_files)
                .into_iter()
                .map(|file| file.path().to_owned())
                .collect();
            *action = Some(Action::ImportFiles(folder.to_owned(), paths));
            return true;
        }
        !input.raw.hovered_files.is_empty()
    })
}

fn folder_drop(response: &egui::Response, folder: &Path, action: &mut Option<Action>) -> bool {
    if response.enabled() && external_drop(&response.ctx, response.interact_rect, folder, action) {
        return true;
    }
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
mod drag_tests {
    #[derive(Debug)]
    struct DropPath(PathBuf);
    impl egui::DroppedFile for DropPath {
        fn path(&self) -> &Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    use super::*;

    #[test]
    fn explorer_files_are_copied_once_to_the_open_folder_without_overwriting() {
        let project = tempfile::tempdir().unwrap();
        let assets = project.path().join("assets");
        let folder = assets.join("Архив");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("test.txt"), b"existing").unwrap();
        let source = project.path().join("test.txt");
        let model = project.path().join("Куб.glb");
        std::fs::write(&source, b"new").unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/crate.glb"),
            &model,
        )
        .unwrap();
        let mut editor = Editor::new(project.path(), PathBuf::new()).unwrap();
        editor.browser.visible = true;
        editor.browser.enter("Архив".into());
        editor.browser.query = "hidden".into();
        let ctx = egui::Context::default();
        let mut drawer = Drawer::default();
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900., 400.))),
                events: vec![egui::Event::PointerMoved(pos2(820., 310.))],
                dropped_files: [source.clone(), model.clone()]
                    .into_iter()
                    .map(|path| {
                        std::sync::Arc::new(DropPath(path))
                            as std::sync::Arc<dyn egui::DroppedFile + Send + Sync>
                    })
                    .collect(),
                ..Default::default()
            },
            |ui| drawer.show(ui, &mut editor, &View::default()),
        )
        .drop_without_applying_deltas();
        assert_eq!(std::fs::read(&source).unwrap(), b"new");
        assert_eq!(std::fs::read(folder.join("test.txt")).unwrap(), b"existing");
        assert_eq!(
            std::fs::read(folder.join("test — копия.txt")).unwrap(),
            b"new"
        );
        assert_eq!(
            std::fs::read(folder.join("Куб.glb")).unwrap(),
            std::fs::read(model).unwrap()
        );
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 3);
        assert!(editor.browser.query.is_empty());
        assert_eq!(
            editor.browser.selected.as_deref(),
            Some(Path::new("Архив/Куб.glb"))
        );
        assert!(
            editor
                .browser
                .entries
                .iter()
                .any(|e| e.path == Path::new("Архив/Куб.glb"))
        );
        assert!(
            astrae_assets::registry::index(&editor.root)
                .unwrap()
                .uid("Архив/Куб.glb")
                .is_some()
        );
    }

    #[test]
    fn external_folder_drop_takes_priority_and_reports_invalid_sources() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join("assets");
        std::fs::create_dir_all(root.join("Art")).unwrap();
        let source = project.path().join("notes.txt");
        std::fs::write(&source, b"asset").unwrap();
        let mut editor = Editor::new(project.path(), PathBuf::new()).unwrap();
        let ctx = egui::Context::default();
        let mut action = None;
        ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::PointerMoved(pos2(35., 22.))],
                dropped_files: [source, root.clone()]
                    .into_iter()
                    .map(|path| {
                        std::sync::Arc::new(DropPath(path))
                            as std::sync::Arc<dyn egui::DroppedFile + Send + Sync>
                    })
                    .collect(),
                ..Default::default()
            },
            |ui| {
                let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(100., 50.));
                let response = ui.interact(rect, ui.scope_id().with("folder"), Sense::click());
                folder_drop(&response, Path::new("Art"), &mut action);
                external_drop(ui.ctx(), rect, Path::new(""), &mut action);
            },
        )
        .drop_without_applying_deltas();
        action.unwrap().apply(&mut editor, &View::default());
        assert!(!root.join("notes.txt").exists());
        assert_eq!(std::fs::read(root.join("Art/notes.txt")).unwrap(), b"asset");
        assert_eq!(editor.browser.folder, Path::new("Art"));
        assert!(matches!(&editor.dialog, Some(Dialog::Report(errors)) if errors.len() == 1));
    }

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
            crate::checks::ui_frame(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320., 240.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.interact(
                        Rect::from_min_size(egui::Pos2::ZERO, vec2(112., 48.)),
                        ui.scope_id().with("folder"),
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
    #[cfg(test)]
    pub(crate) fn preview_finished(&self, path: &Path) -> bool {
        self.thumbnails.dimensions(path).is_some() || self.thumbnails.failed(path)
    }

    pub fn suspend_thumbnails(&mut self) {
        self.thumbnails.suspend();
    }

    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor, view: &View) {
        let rect = ui.max_rect();
        let clip = rect.intersect(ui.clip_rect());
        if !clip.is_positive() {
            return;
        }
        editor.browser.hovered_inside = ui
            .input(|input| input.pointer.hover_pos())
            .is_some_and(|point| rect.contains(point));
        let now = ui.input(|input| input.time);
        let overlays = editor.deletion.overlays(now);
        let hidden_path = editor.deletion.hidden_path().map(ToOwned::to_owned);
        let tracked_paths = editor.deletion.tracked_paths();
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
        let mut hovered_path = None;
        let mut hovered_entry = None;
        let mut tracked_rects = Vec::new();
        let mut overlay_rects = Vec::new();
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
        crate::mcp::inspect::target(ui, "browser.search", "text", filter);
        input::search(
            ui,
            filter,
            &mut editor.browser.query,
            "Поиск файлов и папок…",
            ui.scope_id().with("asset_search"),
            SearchStyle::Compact,
        );

        {
            let browser = &editor.browser;
            self.listing.update(browser);
            let listing = &self.listing;
            let entries = &listing.entries;
            let query = &listing.query;

            painter.text(
                folders.min + vec2(14., 21.),
                Align2::LEFT_CENTER,
                "ПАПКИ ПРОЕКТА",
                FontId::proportional(10.),
                MUTED,
            );
            let tree_rect =
                Rect::from_min_max(folders.min + vec2(6., 41.), folders.max - vec2(6., 0.));
            let mut tree =
                region_ui::region(ui, "drawer_tree", tree_rect, Layout::top_down(Align::Min));
            tree.spacing_mut().item_spacing.y = 2.;
            egui::ScrollArea::vertical()
                .id_salt("paths")
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                .scroll_source(ScrollSource::MOUSE_WHEEL)
                .show_rows(&mut tree, 28., listing.folders.len(), |ui, rows| {
                    for (path, depth) in &listing.folders[rows] {
                        folder_row(
                            ui,
                            browser,
                            listing.children.contains_key(path),
                            path,
                            *depth,
                            &mut action,
                        );
                    }
                });

            let grid_rect = Rect::from_min_max(
                content.min + vec2(12., BROWSER_FILTER),
                content.max - vec2(12., 0.),
            );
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
                ("drawer_grid", &path, query),
                grid_rect,
                Layout::top_down(Align::Min),
            );
            grid.spacing_mut().item_spacing = Vec2::splat(GAP);
            let background = grid.interact(
                grid_rect,
                grid.scope_id().with("empty_area"),
                Sense::click(),
            );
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
                        self.thumbnails.focus(
                            ui.ctx(),
                            browser.revision,
                            &path,
                            query,
                            rows.start * columns..(rows.end * columns).min(entries.len()),
                        );
                        for row in rows {
                            ui.horizontal(|ui| {
                                let end = ((row + 1) * columns).min(entries.len());
                                for &entry_index in &entries[row * columns..end] {
                                    let entry = &browser.entries[entry_index];
                                    let overlay = overlays
                                        .iter()
                                        .position(|overlay| overlay.path == entry.path);
                                    let hidden =
                                        hidden_path.as_deref() == Some(entry.path.as_path());
                                    let response = card(
                                        ui,
                                        &mut self.thumbnails,
                                        &editor.root,
                                        browser,
                                        entry,
                                        hidden,
                                    );
                                    if response.hovered() {
                                        hovered_path = Some(entry.path.clone());
                                        hovered_entry = Some(entry);
                                    }
                                    if let Some(index) = overlay {
                                        overlay_rects.push((index, response.rect));
                                    }
                                    if response.rect.intersects(ui.clip_rect())
                                        && tracked_paths.iter().any(|path| path == &entry.path)
                                    {
                                        tracked_rects.push((entry.path.clone(), response.rect));
                                    }
                                    if !hidden {
                                        card_action(ui, response, entry, &mut action);
                                    }
                                }
                            });
                        }
                    },
                );
            for (index, rect) in &overlay_rects {
                match &overlays[*index].effect {
                    CardEffect::BlackHole {
                        snapshot,
                        progress,
                        seed,
                        id,
                    } => {
                        paint_black_hole(ui, *rect, snapshot.clone(), *progress, *seed, *id);
                    }
                    CardEffect::Blocked { age, opacity } => {
                        paint_delete_blocked(ui, *rect, *age, *opacity);
                    }
                }
            }
            let dir_count = listing.folder_count;
            let detail = hovered_entry.or_else(|| {
                let selected = browser.selected.as_ref()?;
                entries
                    .iter()
                    .map(|&index| &browser.entries[index])
                    .find(|entry| &entry.path == selected)
            });
            let info = detail.map_or_else(
                || "Перетащите модели и изображения сюда · ПКМ — создать папку".to_owned(),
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
        }
        editor.note_browser_card_rects(&tracked_rects);
        editor.browser.hovered = hovered_path;
        if editor.browser.visible
            && editor.dialog.is_none()
            && external_drop(ui.ctx(), clip, &editor.browser.folder, &mut action)
        {
            painter.rect_stroke(
                clip,
                4.,
                Stroke::new(1.5_f32, theme::FOCUS),
                egui::StrokeKind::Inside,
            );
        }
        if matches!(action, Some(Action::ImportFiles(..))) {
            ui.ctx().request_repaint();
        }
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
                || astrae_assets::files::is_image(path)
                || astrae_assets::files::is_narrative(path)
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
            if !directory
                && crate::editor::images::editable(path)
                && menu::item(ui, Icon::Pencil, "Редактировать изображение", "")
            {
                *action = Some(Action::EditPicture(path.into()));
            }
            if menu::item(ui, Icon::Pencil, "Переименовать / переместить…", "")
            {
                *action = Some(Action::Move(path.to_owned()));
            }
            if !directory {
                if menu::item(ui, Icon::Copy, "Дублировать", "") {
                    *action = Some(Action::Duplicate(path.to_owned()));
                }
                if menu::item(ui, Icon::Trash, "Удалить…", "") {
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
        if menu::item(ui, Icon::Picture, "Создать изображение…", "") {
            *action = Some(Action::NewPicture(
                entry.filter(|e| e.1).map_or(folder, |e| e.0).into(),
            ));
        }
        if menu::item(ui, Icon::Box, "Собрать ресурсы", "") {
            *action = Some(Action::Build);
        }
        if menu::item(ui, Icon::Dialogue, "Создать диалог", "") {
            *action = Some(Action::NewStory(false));
        }
        if menu::item(ui, Icon::Character, "Создать персонажа", "") {
            *action = Some(Action::NewStory(true));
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

pub(crate) fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} КБ", bytes as f64 / 1024.)
    } else {
        format!("{:.1} МБ", bytes as f64 / (1024. * 1024.))
    }
}

pub(crate) fn images_in_view(browser: &Browser) -> Vec<PathBuf> {
    let mut listing = Listing::default();
    listing.update(browser);
    listing
        .entries
        .into_iter()
        .map(|i| &browser.entries[i])
        .filter(|entry| !entry.directory && astrae_assets::files::is_image(&entry.path))
        .map(|entry| entry.path.clone())
        .collect()
}
