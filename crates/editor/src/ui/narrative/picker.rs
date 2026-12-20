//! Searchable character, portrait, and destination menus. The list is painted
//! on a separate foreground layer so dragging and zooming the graph cannot
//! resize a menu or steal its keyboard focus.
use super::*;
use crate::{components::icon, effects::narrative as fx};
use egui::{Align2, Id, Key, Modifiers, Sense, StrokeKind, Vec2, pos2, vec2};
use std::collections::HashMap;

#[derive(Clone, Default)]
struct State {
    query: String,
    cursor: usize,
    keyboard: bool,
    opened: f64,
    portrait: Option<usize>,
    hovered: HashMap<String, (f32, f64, bool)>,
}

struct Entry {
    path: String,
    name: String,
    portrait: Option<String>,
    key: String,
    selected: bool,
    duplicate: bool,
}

use widgets::normalized;

fn entries(assets: &mut Assets, dialogue: bool, selected: Option<&str>) -> Vec<Entry> {
    let mut duplicates = HashMap::new();
    let mut items = vec![];
    for file in assets.entries {
        if file.directory
            || !(if dialogue {
                files::is_dialogue(&file.path)
            } else {
                files::is_character(&file.path)
            })
        {
            continue;
        }
        let path = portable(&file.path);
        let character = if dialogue {
            None
        } else {
            assets.character(&path)
        };
        if !dialogue && character.is_none() {
            continue;
        }
        let name = character
            .map(|c| c.name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| {
                file.path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        let portrait = character
            .and_then(|c| c.portraits.first())
            .map(|p| p.path.clone());
        let key = normalized(&format!("{name} {path}"));
        *duplicates.entry(normalized(&name)).or_insert(0) += 1;
        let selected = selected.is_some_and(|s| s.replace('\\', "/") == path);
        items.push(Entry {
            key,
            name,
            path,
            portrait,
            selected,
            duplicate: dialogue,
        });
    }
    for item in &mut items {
        item.duplicate |= duplicates[&normalized(&item.name)] > 1;
    }
    items.sort_by_cached_key(|e| (!e.selected, normalized(&e.name), normalized(&e.path)));
    items
}

fn anchor_key(id: u32) -> Id {
    Id::new(("story-picker-anchor", id))
}
pub(super) fn anchor(ui: &Ui, id: u32, r: Rect) {
    let key = anchor_key(id);
    ui.data_mut(|d| d.insert_temp(key, r));
    if let Some(start) = ui.data(|d| d.get_temp::<f64>(key.with("confirm"))) {
        let t = ui.input(|i| ((i.time - start) / 0.34).clamp(0., 1.) as f32);
        if t < 1. {
            fx::picker(ui.painter(), r, fx::Picker::Confirm, t, 1.);
            ui.ctx().request_repaint();
        } else {
            ui.data_mut(|d| d.remove::<f64>(key.with("confirm")));
        }
    }
}

enum Select {
    File(Option<String>),
    Portrait(usize),
    Open(String),
}

pub(super) fn show(ui: &Ui, tab: &mut StoryTab, assets: &mut Assets) -> Option<PathBuf> {
    let popup = tab.popup?;
    let id = match popup {
        Popup::Speaker(id) | Popup::Portrait(id) | Popup::Dialogue(id) => id,
        _ => return None,
    };
    let Content::Dialogue(d) = &tab.content else {
        return None;
    };
    let Some(n) = d.node(id) else {
        tab.popup = None;
        return None;
    };
    let key = ui.id().with(("picker", tab.id, popup));
    let now = ui.input(|i| i.time);
    let dialogue = matches!(popup, Popup::Dialogue(_));
    let selected = if dialogue {
        n.dialogue.as_deref()
    } else {
        n.speaker.as_deref()
    };
    let character = if dialogue {
        None
    } else {
        selected.and_then(|p| assets.character(p)).cloned()
    };
    let files = entries(assets, dialogue, selected);
    let canvas = ui.max_rect();
    let origin = ui
        .data(|d| d.get_temp::<Rect>(anchor_key(id)))
        .unwrap_or(Rect::from_center_size(canvas.center(), vec2(332., 32.)));
    let width = origin
        .width()
        .clamp(360., 420.)
        .min((canvas.width() - 16.).max(100.));
    let portraits = character.as_ref().map_or(0, |c| c.portraits.len());
    let extra = match &character {
        Some(_) if portraits == 0 => 36.,
        Some(_) if portraits > 1 => 100.,
        _ => 0.,
    };
    let wanted = 86. + files.len().clamp(1, 5) as f32 * 52. + extra;
    let (room, pivot) =
        widgets::popup_room(ui, Some(origin), vec2(width, wanted), 86. + extra + 104.);
    let saved = ui.data_mut(|data| data.remove_temp::<State>(key));
    let fresh = saved.is_none();
    let mut state = saved.unwrap_or_else(|| State {
        opened: now,
        portrait: (matches!(popup, Popup::Portrait(_)) && portraits > 1)
            .then_some(n.portrait.min(portraits.saturating_sub(1))),
        ..Default::default()
    });
    let progress = 1. - (1. - ((now - state.opened) / 0.20).clamp(0., 1.) as f32).powi(3);
    if progress < 1. {
        ui.ctx().request_repaint();
    }
    let offset = if pivot == Align2::LEFT_BOTTOM {
        5.
    } else {
        -5.
    };
    let panel = Rect::from_center_size(
        room.center() + vec2(0., (1. - progress) * offset),
        room.size() * (0.988 + 0.012 * progress),
    );
    let input = key.with("filter");
    let [up, down, enter] = widgets::list_keys(ui, input);
    let keypress = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let previous_portrait = state.portrait;
    if up || down {
        state.portrait = None;
    }
    if portraits > 1 && state.query.is_empty() && ui.memory(|m| m.has_focus(input)) {
        let current = state.portrait.unwrap_or(n.portrait).min(portraits - 1);
        if keypress(Key::ArrowRight) {
            state.portrait = Some((current + 1) % portraits);
        }
        if keypress(Key::ArrowLeft) {
            state.portrait = Some((current + portraits - 1) % portraits);
        }
    }
    let dismiss = keypress(Key::Escape)
        || !ui.input(|i| i.focused)
        || (!fresh
            && ui.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| !panel.contains(p))
            }));
    let mut choose = None;
    egui::Area::new(key.with("menu"))
        .order(egui::Order::Foreground)
        .movable(false)
        .fade_in(false)
        .fixed_pos(panel.min)
        .default_size(panel.size())
        .show(ui.ctx(), |ui| {
            ui.set_min_size(panel.size());
            ui.set_clip_rect(panel);
            ui.painter().rect(
                panel,
                12.,
                PANEL,
                Stroke::new(1.0_f32, FOCUS.gamma_multiply(0.32 * progress)),
                StrokeKind::Inside,
            );
            ui.set_opacity(progress);
            let inner = panel.shrink(10.);
            let mut search = Rect::from_min_size(inner.min, vec2(inner.width(), 36.));
            if let Some(path) = selected {
                let open = ui.interact(
                    Rect::from_center_size(search.right_center() - vec2(15., 0.), Vec2::splat(30.)),
                    key.with("open"),
                    Sense::click(),
                );
                let hint = if dialogue {
                    "Открыть диалог"
                } else {
                    "Открыть карточку персонажа"
                };
                widgets::glyph(ui, &open, Icon::OpenInTab, hint, false, 1.);
                if open.on_hover_text(hint).clicked() {
                    choose = Some(Select::Open(path.to_owned()));
                }
                search.max.x -= 34.;
                let reset = widgets::width(ui, "Сбросить", 13.);
                search.max.x -= reset + 6.;
                let r = ui.interact(
                    Rect::from_min_size(search.right_top() + vec2(6., 3.5), vec2(reset, 29.)),
                    key.with("reset"),
                    Sense::click(),
                );
                widgets::caption(ui, &r, "Сбросить", false, 1.);
                if r.clicked() {
                    choose = Some(Select::File(None));
                }
            }
            let response = widgets::search(
                ui,
                input,
                search,
                &mut state.query,
                if dialogue {
                    "Найти диалог"
                } else {
                    "Найти персонажа"
                },
            );
            if fresh || up || down {
                response.request_focus();
            }
            if response.changed() {
                state.cursor = 0;
                state.keyboard = true;
                state.portrait = None;
            }
            if let (Some(c), Some(path)) = (&character, selected) {
                let base = search.left_bottom() + vec2(0., 6.);
                if c.portraits.is_empty() {
                    let rect = Rect::from_min_size(
                        base,
                        vec2(widgets::width(ui, "Добавить портрет", 13.), 28.),
                    );
                    let r = ui.interact(rect, key.with("add"), Sense::click());
                    widgets::caption(ui, &r, "Добавить портрет", false, 1.);
                    if r.clicked() {
                        choose = Some(Select::Open(path.to_owned()));
                    }
                } else if c.portraits.len() > 1 {
                    widgets::label(ui, base, Align2::LEFT_TOP, "Портрет", 12., MUTED);
                    let name =
                        Rect::from_min_size(base + vec2(68., 0.), vec2(inner.width() - 70., 15.));
                    widgets::clipped_font(ui, name, &c.name, widgets::strong(12.), TEXT);
                    let strip = Rect::from_min_size(base + vec2(0., 20.), vec2(inner.width(), 76.));
                    let mut tiles = ui.new_child(UiBuilder::new().max_rect(strip));
                    tiles.set_clip_rect(strip.intersect(panel));
                    tiles.spacing_mut().item_spacing = Vec2::splat(6.);
                    egui::ScrollArea::horizontal()
                        .id_salt("portraits")
                        .auto_shrink([false, false])
                        .show(&mut tiles, |ui| {
                            ui.horizontal(|ui| {
                                for (i, p) in c.portraits.iter().enumerate() {
                                    let (rect, r) =
                                        ui.allocate_exact_size(vec2(76., 70.), Sense::click());
                                    let active = state.portrait.unwrap_or(n.portrait) == i;
                                    if active && (fresh || previous_portrait != state.portrait) {
                                        r.scroll_to_me(None);
                                    }
                                    if !ui.is_rect_visible(rect) {
                                        continue;
                                    }
                                    let label = if p.label.is_empty() {
                                        format!("№ {}", i + 1)
                                    } else {
                                        p.label.clone()
                                    };
                                    let ink = widgets::selection(ui, &r, active, 1.);
                                    let thumb = Rect::from_center_size(
                                        rect.center_top() + vec2(0., 25.),
                                        Vec2::splat(40.),
                                    );
                                    assets.avatar(ui, thumb, Some(&p.path), &label);
                                    let text_rect =
                                        rect.shrink2(vec2(4., 2.)).with_min_y(rect.top() + 46.);
                                    let x = ((text_rect.width() + 20.
                                        - widgets::width(ui, &label, 11.))
                                        * 0.5)
                                        .max(0.);
                                    widgets::clipped(
                                        ui,
                                        text_rect.with_min_x(text_rect.left() + x),
                                        &label,
                                        11.,
                                        ink,
                                    );
                                    if i == n.portrait {
                                        icon::paint(
                                            ui,
                                            Icon::Check,
                                            OK,
                                            rect.right_top() + vec2(-10., 10.),
                                            12.,
                                        );
                                    }
                                    r.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::WidgetType::SelectableLabel,
                                            r.enabled(),
                                            active,
                                            &label,
                                        )
                                    });
                                    if r.on_hover_text(&label).clicked() {
                                        choose = Some(Select::Portrait(i));
                                    }
                                }
                            });
                        });
                }
            }
            let list =
                Rect::from_min_max(inner.min + vec2(0., 42. + extra), inner.max - vec2(0., 24.));
            let needle = normalized(state.query.trim());
            let filtered: Vec<_> = files
                .iter()
                .filter(|e| needle.split_whitespace().all(|word| e.key.contains(word)))
                .collect();
            if ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                state.keyboard = false;
            }
            if up || down {
                state.cursor = if up {
                    state.cursor.saturating_sub(1)
                } else {
                    state.cursor + 1
                };
                state.keyboard = true;
            }
            state.cursor = state.cursor.min(filtered.len().saturating_sub(1));
            if enter {
                if let Some(i) = state.portrait {
                    choose = Some(Select::Portrait(i));
                } else if let Some(file) = filtered.get(state.cursor) {
                    choose = Some(Select::File(Some(file.path.clone())));
                }
            }
            if list.is_positive() {
                let mut rows = ui.new_child(UiBuilder::new().max_rect(list));
                rows.set_clip_rect(list.intersect(panel));
                rows.spacing_mut().item_spacing.y = 2.;
                egui::ScrollArea::vertical()
                    .id_salt(("items", &state.query))
                    .auto_shrink([false, false])
                    .show(&mut rows, |ui| {
                        if filtered.is_empty() {
                            let message = if !state.query.is_empty() {
                                "Ничего не найдено. Попробуйте другое имя."
                            } else if dialogue {
                                "В проекте пока нет других диалогов."
                            } else {
                                "Создайте персонажа в файловом менеджере."
                            };
                            ui.label(RichText::new(message).size(12.).color(MUTED));
                        }
                        for (i, entry) in filtered.iter().enumerate() {
                            let (rect, r) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 50.),
                                Sense::click(),
                            );
                            if state.cursor == i && (up || down) {
                                r.scroll_to_me(None);
                            }
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            if r.hovered() && !state.keyboard {
                                state.cursor = i;
                            }
                            let hot = r.hovered()
                                || state.portrait.is_none() && state.keyboard && state.cursor == i;
                            if entry.selected {
                                ui.painter().rect_filled(
                                    rect,
                                    7.,
                                    theme::ACTIVE.gamma_multiply(0.6),
                                );
                            }
                            widgets::plate(ui, &r, 7., false);
                            let (level, start, was) = state
                                .hovered
                                .entry(entry.path.clone())
                                .or_insert((0., now, false));
                            if hot && !*was {
                                *start = now;
                            }
                            *was = hot;
                            let goal = f32::from(hot);
                            *level +=
                                (goal - *level) * (1. - (-ui.input(|i| i.stable_dt) / 0.045).exp());
                            let t = ((now - *start) / 0.28).clamp(0., 1.) as f32;
                            if (goal - *level).abs() > 0.002 || hot && t < 1. {
                                ui.ctx().request_repaint();
                            }
                            let avatar = Rect::from_center_size(
                                rect.left_center() + vec2(23., 0.),
                                Vec2::splat(32.),
                            );
                            if dialogue {
                                ui.painter().circle_filled(avatar.center(), 16., WELL);
                                icon::paint(ui, Icon::Dialogue, BLUE, avatar.center(), 18.);
                            } else {
                                assets.avatar(ui, avatar, entry.portrait.as_deref(), &entry.name);
                            }
                            let left = rect.left() + 48.;
                            let right = rect.right()
                                - if entry.selected {
                                    fx::PICKER_STAR_INSET + 18.
                                } else {
                                    7.
                                };
                            let line = |offset: f32| {
                                Rect::from_min_max(
                                    pos2(left, rect.center().y + offset - 9.),
                                    pos2(right, rect.center().y + offset + 9.),
                                )
                            };
                            widgets::clipped(
                                ui,
                                line(if entry.duplicate { -8. } else { 0. }),
                                &entry.name,
                                13.,
                                TEXT,
                            );
                            if entry.duplicate {
                                widgets::clipped(ui, line(9.), &entry.path, 10., MUTED);
                            }
                            fx::picker(
                                ui.painter(),
                                rect,
                                fx::Picker::Row {
                                    selected: entry.selected,
                                    hover: *level,
                                },
                                t,
                                progress,
                            );
                            r.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    r.enabled(),
                                    entry.selected,
                                    &entry.name,
                                )
                            });
                            let r = r.on_hover_ui(|ui| {
                                if entry.selected {
                                    ui.colored_label(
                                        FOCUS,
                                        if dialogue {
                                            "Выбранный диалог"
                                        } else {
                                            "Выбранный персонаж"
                                        },
                                    );
                                }
                                ui.label(&entry.path);
                            });
                            if r.clicked() {
                                choose = Some(Select::File(Some(entry.path.clone())));
                            }
                        }
                    });
            }
            widgets::label(
                ui,
                inner.left_bottom(),
                Align2::LEFT_BOTTOM,
                if portraits > 1 && state.query.is_empty() {
                    "← →  портрет     ·     ↑ ↓  персонаж     ·     Enter  выбрать"
                } else {
                    "↑ ↓  выбрать     ·     Enter  применить     ·     Esc  закрыть"
                },
                11.,
                MUTED,
            );
            fx::picker(ui.painter(), panel, fx::Picker::Panel, progress, progress);
        });
    if !dismiss && choose.is_none() {
        ui.data_mut(|data| data.insert_temp(key, state));
        return None;
    }
    tab.popup = None;
    ui.ctx().request_repaint();
    if dismiss {
        return None;
    }
    let (path, portrait) = match choose? {
        Select::Open(path) => return Some(path.into()),
        Select::Portrait(i) => (n.speaker.clone(), i),
        Select::File(path) => {
            if !dialogue
                && path
                    .as_deref()
                    .and_then(|p| assets.character(p))
                    .is_some_and(|c| c.portraits.len() > 1)
            {
                tab.popup = Some(Popup::Portrait(id));
            }
            let portrait = if path == n.speaker { n.portrait } else { 0 };
            (path, portrait)
        }
    };
    ui.data_mut(|data| data.insert_temp(anchor_key(id).with("confirm"), now));
    if selected != path.as_deref() || !dialogue && n.portrait != portrait {
        tab.checkpoint();
        let Content::Dialogue(doc) = &mut tab.content else {
            return None;
        };
        let n = doc.node_mut(id)?;
        if dialogue {
            n.dialogue = path;
        } else {
            n.speaker = path;
            n.portrait = portrait;
        }
    }
    None
}
