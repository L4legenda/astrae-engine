use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use egui::{
    Align, Align2, Button, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2,
    emath::GuiRounding,
    pos2,
    scroll_area::{ScrollBarVisibility, ScrollSource},
    vec2,
};

use crate::{
    editor::{Browser, Dialog, Editor},
    effects::{StarPanel, button_fx, paint_button_fx, paint_regular_button_fx, paint_stars},
    files::{self, Entry},
    theme::{
        self, ACTIVE, AMBER, BLUE, BROWSER_FILTER, BROWSER_SIDEBAR, BROWSER_STATUS,
        BROWSER_TOOLBAR, CARD, CARD_GAP as GAP, CARD_HEIGHT, CARD_PREVIEW as PREVIEW, CHROME_STOPS,
        DISABLED_TEXT, EDGE, FOCUS, FOLDER as GOLD, HOVER, Icon, MUTED, OK as GREEN, PANEL_STOPS,
        TEXT, WELL, WELL_STOPS, control_surface, gradient, horizon, image,
    },
    thumbnails::{Kind, Thumbnails},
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
                if is_scene(&path) {
                    let result = editor.open(path);
                    editor.report(result);
                } else if files::is_glb(&path) {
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
            Self::NewFolder => editor.request_new_folder(),
            Self::NewScene => editor.request_new_scene_in_folder(),
        }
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
        gradient(&painter, rect, PANEL_STOPS);
        paint_stars(
            &painter,
            rect,
            ui.input(|input| input.time as f32),
            StarPanel::Drawer,
        );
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
        gradient(&painter, toolbar, CHROME_STOPS);
        gradient(&painter, folders, WELL_STOPS);
        gradient(&painter, footer, CHROME_STOPS);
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
        let mut header = region(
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
        search_box(ui, filter, &mut editor.browser.query);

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
                        && filename(&entry.path).to_lowercase().contains(&query)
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
        let mut tree = region(ui, "drawer_tree", tree_rect, Layout::top_down(Align::Min));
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
            painter.text(
                pos2(grid_rect.center().x, grid_rect.top() + 42.),
                Align2::CENTER_TOP,
                message,
                FontId::proportional(16.),
                TEXT,
            );
            painter.text(
                pos2(grid_rect.center().x, grid_rect.top() + 68.),
                Align2::CENTER_TOP,
                detail,
                FontId::proportional(12.),
                MUTED,
            );
        }
        let mut grid = region(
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
        let mut bar = region(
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

fn region(ui: &mut Ui, id: impl std::hash::Hash, rect: Rect, layout: Layout) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect).layout(layout));
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child
}

fn navigation(
    ui: &mut Ui,
    browser: &Browser,
    active_breadcrumb: egui::TextureId,
    action: &mut Option<Action>,
) {
    const HEIGHT: f32 = 29.;
    const LABEL_PADDING: f32 = 10.;
    const ACTION_ICON_WIDTH: f32 = 14.;
    const ACTION_ICON_GAP: f32 = 4.;
    ui.spacing_mut().item_spacing.x = 6.;
    for (icon, enabled, hint, handler) in [
        (
            Icon::Back,
            browser.can_back(),
            "Предыдущая папка",
            Action::Back,
        ),
        (
            Icon::Forward,
            browser.can_forward(),
            "Следующая папка",
            Action::Forward,
        ),
        (
            Icon::Up,
            !browser.folder.as_os_str().is_empty(),
            "На уровень выше",
            Action::Up,
        ),
    ] {
        let response = ui
            .add_enabled_ui(enabled, |ui| {
                ui.allocate_exact_size(vec2(30., HEIGHT), Sense::click()).1
            })
            .inner;
        navigation_surface(ui, &response, hint, None);
        navigation_icon(
            ui,
            icon,
            if enabled { TEXT } else { DISABLED_TEXT },
            Rect::from_center_size(response.rect.center(), Vec2::splat(16.)),
        );
        if response.on_hover_text(hint).clicked() {
            *action = Some(handler);
        }
    }

    let right_actions = [
        (Icon::Down, "Свернуть", Action::Collapse),
        (Icon::Refresh, "Обновить", Action::Refresh),
    ]
    .map(|(icon, label, handler)| {
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), FontId::proportional(13.), TEXT);
        let width = galley.size().x + LABEL_PADDING * 2. + ACTION_ICON_GAP + ACTION_ICON_WIDTH;
        (icon, label, galley, width, handler)
    });
    let actions_width = right_actions.iter().map(|item| item.3).sum::<f32>() + 12.;
    let width = (ui.available_width() - actions_width).max(0.);
    let (_, crumbs) = ui.allocate_space(vec2(width, HEIGHT));
    let mut path_ui = region(
        ui,
        "breadcrumbs",
        crumbs,
        Layout::left_to_right(Align::Center),
    );
    path_ui.spacing_mut().item_spacing.x = 2.;
    for (index, path) in browser
        .folder
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .enumerate()
    {
        if index != 0 {
            let (_, separator) = path_ui.allocate_space(Vec2::splat(14.));
            navigation_icon(&path_ui, Icon::Forward, MUTED, separator);
        }
        let name = if path.as_os_str().is_empty() {
            "Ассеты".into()
        } else {
            filename(path)
        };
        let galley =
            path_ui
                .painter()
                .layout_no_wrap(name.to_string(), FontId::proportional(13.), TEXT);
        let (_, rect) = path_ui.allocate_space(vec2(galley.size().x + 2. * LABEL_PADDING, HEIGHT));
        let response = path_ui.interact(rect, path_ui.id().with(path), Sense::click());
        navigation_surface(
            &path_ui,
            &response,
            &name,
            (path == browser.folder).then_some(active_breadcrumb),
        );
        path_ui.painter_at(rect).galley(
            pos2(
                rect.left() + LABEL_PADDING,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            TEXT,
        );
        if response.clicked() {
            *action = Some(Action::Enter(path.to_owned()));
        }
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        for (icon, label, galley, width, handler) in right_actions {
            let (rect, response) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::click());
            navigation_surface(ui, &response, label, None);
            let icon_rect = Rect::from_center_size(
                pos2(
                    rect.right() - LABEL_PADDING - ACTION_ICON_WIDTH * 0.5,
                    rect.center().y,
                ),
                Vec2::splat(ACTION_ICON_WIDTH),
            );
            navigation_icon(ui, icon, TEXT, icon_rect);
            ui.painter_at(rect).galley(
                pos2(
                    rect.left() + LABEL_PADDING,
                    rect.center().y - galley.size().y * 0.5,
                ),
                galley,
                TEXT,
            );
            if response.clicked() {
                *action = Some(handler);
            }
        }
    });
}

fn navigation_icon(ui: &Ui, icon: Icon, tint: Color32, rect: Rect) {
    let pixels_per_point = ui.pixels_per_point();
    let size =
        ((rect.width() * pixels_per_point).ceil().clamp(16., 64.) as u32).next_power_of_two();
    let texture = image(icon, tint).source(ui.ctx()).load(
        ui.ctx(),
        egui::TextureOptions::LINEAR,
        egui::load::SizeHint::Size {
            width: size,
            height: size,
            maintain_aspect_ratio: true,
        },
    );
    if let Ok(egui::load::TexturePoll::Ready { texture }) = texture {
        ui.painter().image(
            texture.id,
            rect.round_to_pixels(pixels_per_point),
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            tint,
        );
    }
}

fn navigation_surface(
    ui: &Ui,
    response: &egui::Response,
    label: &str,
    active: Option<egui::TextureId>,
) {
    const RADIUS: f32 = 6.;
    let rect = response.rect;
    let painter = ui.painter_at(rect);
    let pressed = response.is_pointer_button_down_on();
    if response.enabled() && (response.hovered() || pressed) {
        painter.rect_filled(rect, RADIUS, if active.is_some() { ACTIVE } else { HOVER });
    } else if let Some(texture) = active {
        theme::rounded_texture(&painter, rect, RADIUS, texture);
    }
    if response.enabled() {
        paint_regular_button_fx(ui, response, RADIUS);
        if pressed || theme::keyboard_focused(ui, response) {
            painter.rect_stroke(
                rect,
                RADIUS,
                Stroke::new(1.0_f32, FOCUS),
                StrokeKind::Inside,
            );
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
}

fn search_box(ui: &mut Ui, rect: Rect, query: &mut String) {
    if !rect.is_positive() {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        5.,
        WELL,
        Stroke::new(1.0_f32, EDGE),
        StrokeKind::Inside,
    );
    image(Icon::Search, MUTED).paint_at(
        ui,
        Rect::from_center_size(pos2(rect.left() + 17., rect.center().y), Vec2::splat(16.)),
    );
    let text = Rect::from_min_max(
        rect.min + vec2(31., 2.),
        rect.max - vec2(if query.is_empty() { 6. } else { 28. }, 2.),
    );
    let mut input = region(
        ui,
        "asset_search",
        text,
        Layout::left_to_right(Align::Center),
    );
    input.add_sized(
        text.size(),
        egui::TextEdit::singleline(query)
            .desired_width(text.width())
            .margin(egui::Margin::ZERO)
            .frame(egui::Frame::NONE)
            .font(FontId::proportional(12.))
            .vertical_align(Align::Center)
            .hint_text("Поиск файлов и папок…")
            .id_salt("query"),
    );
    if !query.is_empty() {
        let response = ui.put(
            Rect::from_center_size(pos2(rect.right() - 13., rect.center().y), vec2(22., 22.)),
            Button::image(image(Icon::Close, MUTED)).frame_when_inactive(false),
        );
        if button_fx(ui, response)
            .on_hover_text("Очистить поиск")
            .clicked()
        {
            query.clear();
        }
    }
}

fn folder_row(
    ui: &mut Ui,
    browser: &Browser,
    children: &HashMap<&Path, Vec<&Path>>,
    path: &Path,
    depth: usize,
    action: &mut Option<Action>,
) {
    let root = path.as_os_str().is_empty();
    let open = root || browser.expanded.contains(path);
    let indent = (3. + 14. * depth as f32).min(ui.available_width() * 0.45);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    let active = browser.folder == path;
    let toggle = Rect::from_min_size(row.min + vec2(indent, 2.), vec2(19., 24.));
    let item = Rect::from_min_max(pos2(toggle.right() + 2., row.top()), row.max);
    if !root
        && children.contains_key(path)
        && ui
            .put(
                toggle,
                Button::image(
                    image(if open { Icon::Down } else { Icon::Forward }, TEXT)
                        .fit_to_exact_size(Vec2::splat(12.)),
                )
                .frame_when_inactive(false),
            )
            .clicked()
    {
        *action = Some(Action::Expand(path.to_owned()));
    }
    let response = ui.interact(item, ui.id().with(path), Sense::click());
    control_surface(ui, &response, active, 4., 1.);
    let icon_rect =
        Rect::from_center_size(pos2(item.left() + 12., item.center().y), Vec2::splat(14.));
    image(if open { Icon::Open } else { Icon::Folder }, GOLD).paint_at(ui, icon_rect);
    let name = if root {
        "Ассеты".into()
    } else {
        filename(path)
    };
    text_line(
        ui,
        Rect::from_min_max(item.min + vec2(26., 0.), item.max),
        &name,
        12.,
        TEXT,
        1,
    );
    if response.clicked() {
        *action = Some(Action::Enter(path.to_owned()));
    }
    if !root {
        menu(&response, &browser.folder, Some((path, true)), action);
    }
    if open && let Some(items) = children.get(path) {
        for child in items {
            folder_row(
                ui,
                browser,
                children,
                child,
                depth + usize::from(!root),
                action,
            );
        }
    }
}

fn card(
    ui: &mut Ui,
    thumbnails: &mut Thumbnails,
    root: &Path,
    browser: &Browser,
    entry: &Entry,
) -> egui::Response {
    let model = !entry.directory && files::is_glb(&entry.path);
    let (rect, _) = ui.allocate_exact_size(vec2(CARD, CARD_HEIGHT), Sense::hover());
    let response = ui.interact(
        rect,
        ui.id().with(&entry.path),
        if model {
            Sense::click_and_drag()
        } else {
            Sense::click()
        },
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect);
    let selected = browser.selected.as_ref() == Some(&entry.path);
    let background = if selected {
        ACTIVE
    } else if response.hovered() {
        Color32::from_rgb(40, 37, 47)
    } else {
        Color32::from_rgb(22, 22, 29)
    };
    painter.rect_filled(rect, 10., background);
    let inner = Rect::from_min_size(rect.min + vec2(1., 1.), vec2(CARD - 2., PREVIEW));
    let top_corners = egui::CornerRadius {
        nw: 9,
        ne: 9,
        sw: 0,
        se: 0,
    };
    let extension = entry
        .path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_uppercase();
    let name = filename(&entry.path);
    let scene = !entry.directory && is_scene(&entry.path);
    let picture = !entry.directory
        && matches!(
            extension.as_str(),
            "PNG" | "JPEG" | "JPG" | "WEBP" | "GIF" | "TGA" | "BMP"
        );
    let (icon, accent, label, preview) = if entry.directory {
        (Icon::Folder, MUTED, "Папка".into(), None)
    } else if model {
        (
            Icon::Box,
            BLUE,
            format!("GLB · {}", stem(&entry.path)),
            Some(Kind::Model),
        )
    } else if scene {
        (
            Icon::Layer,
            AMBER,
            format!("Сцена · {}", stem(&entry.path)),
            Some(Kind::Scene),
        )
    } else if picture {
        (
            Icon::Picture,
            GREEN,
            format!("{extension} · {}", file_size(entry.bytes)),
            Some(Kind::Image),
        )
    } else {
        (
            Icon::File,
            MUTED,
            format!(
                "{} · {}",
                if extension.is_empty() {
                    "Файл"
                } else {
                    &extension
                },
                file_size(entry.bytes)
            ),
            None,
        )
    };
    painter.rect_filled(inner, top_corners, WELL);
    let thumb = preview.and_then(|kind| thumbnails.image(ui.ctx(), root, &entry.path, kind));
    if let Some(thumb) = thumb {
        let size = thumb.size_vec2();
        let area = if picture {
            let factor = (inner.width() / size.x).min(inner.height() / size.y);
            Rect::from_center_size(inner.center(), size * factor)
        } else {
            inner
        };
        let rounded = if (area.size() - inner.size()).length_sq() < 0.01 {
            top_corners
        } else {
            egui::CornerRadius::ZERO
        };
        egui::Image::new((thumb.id(), area.size()))
            .corner_radius(rounded)
            .paint_at(ui, area);
    } else {
        let size = if entry.directory { 57. } else { 47. };
        image(icon, if entry.directory { GOLD } else { accent }).paint_at(
            ui,
            Rect::from_center_size(inner.center(), Vec2::splat(size)),
        );
        if matches!(icon, Icon::File) {
            let ext = if extension.is_empty() {
                "FILE".to_owned()
            } else {
                extension.chars().take(6).collect()
            };
            painter.text(
                inner.center() + vec2(0., 8.),
                Align2::CENTER_CENTER,
                ext,
                FontId::proportional(9.),
                MUTED,
            );
        }
    }
    painter.hline(
        inner.x_range(),
        inner.bottom(),
        Stroke::new(1.0_f32, accent.gamma_multiply(0.65)),
    );
    paint_button_fx(ui, &response, 0.75, 10.);
    text_line(
        ui,
        Rect::from_min_max(
            pos2(rect.left() + 8., inner.bottom() + 7.),
            pos2(rect.right() - 8., inner.bottom() + 38.),
        ),
        &name,
        13.,
        TEXT,
        2,
    );
    text_line(
        ui,
        Rect::from_min_max(
            pos2(rect.left() + 8., inner.bottom() + 43.),
            pos2(rect.right() - 8., rect.bottom() - 2.),
        ),
        &label,
        11.,
        accent,
        1,
    );
    if selected || response.hovered() {
        painter.rect_stroke(
            rect,
            10.,
            Stroke::new(1.0_f32, if selected { GOLD } else { EDGE }),
            StrokeKind::Inside,
        );
    }
    response
}

fn card_action(ui: &Ui, response: egui::Response, entry: &Entry, action: &mut Option<Action>) {
    if !entry.directory
        && files::is_glb(&entry.path)
        && response.drag_started_by(egui::PointerButton::Primary)
    {
        *action = Some(Action::Drag(entry.path.clone()));
    } else if response.double_clicked() {
        *action = Some(if entry.directory {
            Action::Enter(entry.path.clone())
        } else {
            Action::Open(entry.path.clone())
        });
    } else if response.clicked() {
        *action = Some(Action::Choose(entry.path.clone()));
    }
    if ui.is_rect_visible(response.rect) {
        menu(
            &response,
            entry.path.parent().unwrap_or(Path::new("")),
            Some((&entry.path, entry.directory)),
            action,
        );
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
    theme::context_menu(response).show(|ui| {
        let heading = entry.map_or_else(
            || asset_location(folder),
            |(path, _)| filename(path).into_owned(),
        );
        let (header, _) = ui.allocate_exact_size(vec2(242., 21.), Sense::hover());
        theme::label(ui, header.shrink2(vec2(7., 0.)), &heading, 11., MUTED);
        if let Some((path, directory)) = entry {
            if (directory || is_scene(path) || files::is_glb(path))
                && theme::menu_item(ui, Icon::Open, "Открыть", "")
            {
                *action = Some(if directory {
                    Action::Enter(path.to_owned())
                } else {
                    Action::Open(path.to_owned())
                });
            }
            if theme::menu_item(ui, Icon::Pencil, "Переименовать / переместить…", "")
            {
                *action = Some(Action::Move(path.to_owned()));
            }
        }
        if theme::menu_item(ui, Icon::Folder, "Создать папку", "Ctrl+Shift+N") {
            *action = Some(Action::NewFolder);
        }
        if theme::menu_item(ui, Icon::Layer, "Создать сцену", "") {
            *action = Some(Action::NewScene);
        }
    });
}

fn text_line(ui: &Ui, rect: Rect, label: &str, size: f32, color: Color32, rows: usize) {
    if rect.width() <= 0. {
        return;
    }
    let mut job = egui::text::LayoutJob::simple(
        label.to_owned(),
        FontId::proportional(size),
        color,
        rect.width(),
    );
    job.wrap.max_rows = rows;
    let galley = ui.painter().layout_job(job);
    let offset = if rows == 1 {
        (rect.height() - galley.size().y).max(0.) * 0.5
    } else {
        0.
    };
    ui.painter_at(rect)
        .galley(rect.min + vec2(0., offset), galley, color);
}

fn is_scene(path: &Path) -> bool {
    files::is_scene(path) || path.file_name().is_some_and(|name| name == "scene.json")
}

fn shown_in_browser(entry: &Entry) -> bool {
    let directories = if entry.directory {
        entry.path.as_path()
    } else {
        entry.path.parent().unwrap_or(Path::new(""))
    };
    !filename(&entry.path).starts_with('.')
        && directories.iter().all(|part| {
            let name = part.to_string_lossy();
            !name.starts_with('.')
                && !matches!(
                    name.as_ref(),
                    "target" | "node_modules" | "build" | "dist" | "__pycache__"
                )
        })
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
