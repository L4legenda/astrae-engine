use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use egui::{
    Align, Align2, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2,
    scroll_area::{ScrollBarVisibility, ScrollSource},
    vec2,
};

mod actions;
mod card;
mod context_menu;
mod drag;
use actions::{Action, file_shortcuts};
use context_menu::menu;
use drag::{DropHint, draw_drop_hint, drop_hint, external_drop, folder_drop, hint_id};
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
    editor::{Browser, Editor, deletion::CardEffect},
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
    search_terms: Vec<[String; 4]>,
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
                    let title = browser
                        .describe(&entry.path)
                        .map_or_else(String::new, |meta| meta.name.to_lowercase());
                    [
                        entry
                            .path
                            .to_string_lossy()
                            .replace('\\', "/")
                            .to_lowercase(),
                        label,
                        category,
                        title,
                    ]
                }));
            self.catalog_revision = Some(browser.catalog_revision);
        }
        let mut query_changed = false;
        if self.raw_query != browser.query {
            self.raw_query.clone_from(&browser.query);
            let query = self.raw_query.trim().replace('\\', "/").to_lowercase();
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
mod tests;

#[cfg(test)]
mod drag_tests;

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
        editor.browser.bounds = clip;
        if !clip.is_positive() {
            return;
        }
        editor.browser.sync_live(&editor.tabs, &editor.stories.tabs);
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

        ui.ctx().data_mut(|d| d.remove::<DropHint>(hint_id()));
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
        let lost = &editor.browser.missing;
        let missing_width = if lost.is_empty() {
            0.
        } else {
            168_f32.min(content.width() * 0.48)
        };
        let filter = Rect::from_min_size(
            content.min + vec2(12., 8.),
            vec2((content.width() - 24. - missing_width).clamp(0., 480.), 29.),
        );
        if !lost.is_empty() {
            let rect = Rect::from_min_size(
                filter.right_top() + vec2(8., 0.),
                vec2((missing_width - 8.).max(0.), 29.),
            );
            let mut bar = region_ui::region(
                ui,
                "missing_assets",
                rect,
                Layout::left_to_right(Align::Center),
            );
            let label = format!("Не найдено · {}", lost.len());
            let missing = bar.menu_button(egui::RichText::new(label).color(theme::AMBER), |ui| {
                ui.set_max_width(380.);
                menu::header(ui, "Указать файл");
                egui::ScrollArea::vertical()
                    .max_height(240.)
                    .show(ui, |ui| {
                        for (uid, path) in lost {
                            let name = path.display().to_string();
                            if ui
                                .add(
                                    egui::Button::new(egui::RichText::new(&name).size(13.))
                                        .truncate()
                                        .frame(false),
                                )
                                .on_hover_text(&name)
                                .clicked()
                            {
                                action = Some(Action::Relink(uid.clone(), path.clone()));
                                ui.close();
                            }
                        }
                    });
            });
            crate::mcp::inspect::response(&bar, "browser.missing", "button", &missing.response);
        }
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
            let reveal = std::mem::take(&mut editor.browser.scroll_to_selection);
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
                        if folder_row(
                            ui,
                            browser,
                            listing.children.contains_key(path),
                            path,
                            *depth,
                            &mut action,
                        ) {
                            hovered_path = Some(path.clone());
                        }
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
                    "Перетащите файлы сюда или нажмите ПКМ для создания"
                } else {
                    "Попробуйте другое название или расширение файла"
                };
                EmptyState::new(message)
                    .hint(detail)
                    .title_size(16.)
                    .hint_size(12.)
                    .top(((grid_rect.height() - 48.) * 0.5).clamp(4., 42.))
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
            // A short drawer should still show one complete row and its labels.
            let card_height = (grid_rect.height() - 6.).clamp(90., CARD_HEIGHT);
            let mut scroll = egui::ScrollArea::vertical()
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                .scroll_source(ScrollSource::MOUSE_WHEEL);
            // Off-screen virtual rows have no egui response to scroll to yet.
            if reveal
                && let Some(path) = &browser.selected
                && let Some(i) = entries
                    .iter()
                    .position(|&id| &browser.entries[id].path == path)
            {
                let top = (i / columns) as f32 * (card_height + GAP);
                let margin = ((grid_rect.height() - card_height) * 0.5).max(0.);
                scroll = scroll.vertical_scroll_offset((top - margin).max(0.));
            }
            scroll.show_rows(
                &mut grid,
                card_height,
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
                                let hidden = hidden_path.as_deref() == Some(entry.path.as_path());
                                let response = card(
                                    ui,
                                    &mut self.thumbnails,
                                    editor,
                                    entry,
                                    card_height,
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
            if !matches!(action, Some(Action::DropIn(..) | Action::ImportFiles(..)))
                && background.contains_pointer()
                && ui
                    .ctx()
                    .data(|d| d.get_temp::<DropHint>(hint_id()).is_none())
            {
                folder_drop(&background, &path, &mut action);
                if background.clicked() {
                    action = Some(Action::ClearSelection);
                }
            }
            if hovered_path.is_none() && ui.rect_contains_pointer(grid_rect) {
                hovered_path = browser
                    .selected
                    .as_ref()
                    .filter(|path| entries.iter().any(|&i| &browser.entries[i].path == *path))
                    .cloned();
            }
            let dir_count = listing.folder_count;
            let detail = hovered_entry.or_else(|| {
                let selected = browser.selected.as_ref()?;
                entries
                    .iter()
                    .map(|&index| &browser.entries[index])
                    .find(|entry| &entry.path == selected)
            });
            let info = editor.imports.progress.clone().unwrap_or_else(|| {
                detail.map_or_else(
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
                )
            });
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
        if action.is_none() && ui.is_enabled() {
            file_shortcuts(ui.ctx(), editor, hovered_path);
        }
        if editor.browser.visible
            && editor.dialog.is_none()
            && ui
                .ctx()
                .data(|d| d.get_temp::<DropHint>(hint_id()).is_none())
            && external_drop(ui.ctx(), clip, &editor.browser.folder, &mut action)
        {
            drop_hint(ui.ctx(), &editor.browser.folder, true, None);
            painter.rect_stroke(
                clip,
                4.,
                Stroke::new(1.5_f32, theme::FOCUS),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(hint) = ui.ctx().data(|d| d.get_temp::<DropHint>(hint_id())) {
            draw_drop_hint(ui, &editor.root, hint);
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
        format!(
            "Ассеты / {}",
            path.to_string_lossy().replace(['/', '\\'], " / ")
        )
    }
}

fn shown_in_browser(entry: &Entry) -> bool {
    !astrae_assets::files::is_ignored(&entry.path)
        && (entry.directory || !crate::files::pair::sidecar(&entry.path))
}

fn filename(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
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
