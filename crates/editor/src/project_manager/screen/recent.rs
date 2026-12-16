use std::time::{SystemTime, UNIX_EPOCH};

use egui::{Rect, ScrollArea, Stroke, Ui, Vec2, vec2};

use crate::{
    components::{
        button::Button,
        empty::{EmptyArt, EmptyState},
        input::{self, SearchStyle},
        menu,
        text::{self, TextWrap},
        tile,
    },
    effects::{MANAGER_LIST_RADIUS, paint_manager_ambience},
    theme::{self, AMBER, CHROME, EDGE, ERROR, GOLD, MUTED, PANEL, TEXT},
};

use super::super::{
    Action, Manager,
    controls::row_surface,
    projects::{RecentProject, Sort},
};
use super::compact_path;

impl Manager {
    pub(super) fn recent_list(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        ui.style_mut().visuals.selection.stroke.color = TEXT;
        let sort = self.recents.sort;
        let (bar, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 36.), egui::Sense::hover());
        let field = Rect::from_min_max(bar.min + vec2(146., 0.), bar.max - vec2(106., 0.));
        let search = input::search(
            ui,
            field,
            &mut self.query,
            "Поиск…",
            ui.id().with("project_search"),
            SearchStyle::Manager,
        );
        if !self.query.is_empty()
            && self.form.is_none()
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.query.clear();
            self.selected = None;
        }
        if search.changed || search.cleared {
            self.selected = None;
        }
        if ui
            .place(
                Rect::from_center_size(bar.right_center() - vec2(46., 0.), vec2(92., 30.)),
                Button::new(sort_name(sort)).icon(theme::Icon::Down, true),
            )
            .clicked()
        {
            action = Some(Action::Sort(match sort {
                Sort::Recent => Sort::Name,
                Sort::Name => Sort::Recent,
            }));
        }
        ui.add_space(6.);
        if let Some(error) = &self.error {
            ui.colored_label(ERROR, error);
        }
        if let Some(warning) = &self.warning {
            ui.colored_label(AMBER, warning);
        }
        let entries = self.recents.visible(&self.query);
        ui.painter().text(
            bar.left_center(),
            egui::Align2::LEFT_CENTER,
            format!("Проекты · {}", entries.len()),
            egui::FontId::proportional(16.),
            TEXT,
        );
        let selected = self
            .selected
            .as_ref()
            .and_then(|path| entries.iter().find(|entry| &entry.path == path))
            .or_else(|| entries.first());
        let selected_path = selected.map(|entry| entry.path.clone());
        let accepting_keyboard = self.form.is_none()
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.memory(|memory| memory.focused().is_none_or(|id| id == search.response.id));
        let enter = accepting_keyboard && ui.input(|input| input.key_pressed(egui::Key::Enter));
        let list_height = ui.available_height().max(0.);

        let (list, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), list_height),
            egui::Sense::hover(),
        );
        let inset = list.shrink(9.);
        if inset.is_positive() {
            ui.painter().rect_filled(list, MANAGER_LIST_RADIUS, PANEL);
            paint_manager_ambience(ui, list.shrink(1.), self.form.is_some());
            ui.painter().rect_stroke(
                list,
                MANAGER_LIST_RADIUS,
                Stroke::new(1.0_f32, EDGE),
                egui::StrokeKind::Inside,
            );
            let mut list_ui =
                ui.new_child(egui::UiBuilder::new().id_salt("projects").max_rect(inset));
            list_ui.set_clip_rect(ui.clip_rect().intersect(inset));

            if entries.is_empty() {
                empty_list(&list_ui, inset, self.query.trim().is_empty());
            } else {
                list_ui.spacing_mut().item_spacing.y = 4.;
                ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(inset.height())
                    .show(&mut list_ui, |ui| {
                        let now = ui.input(|i| i.time);
                        let key = ui.id().with("entrance");
                        let revision = key.with((&self.query, sort as u8));
                        let start = ui.data_mut(|data| {
                            let state = data.get_temp_mut_or_insert_with(key, || (revision, now));
                            if state.0 != revision {
                                *state = (revision, now);
                            }
                            state.1
                        });
                        for (index, entry) in entries.into_iter().enumerate() {
                            let delay = (index as f32 * 0.028).min(0.16);
                            let remaining = (1. - ((now - start) as f32 - delay) / 0.24)
                                .clamp(0., 1.)
                                .powi(3);
                            if remaining > 0. {
                                ui.ctx().request_repaint();
                            }
                            if let Some(next) = project_row(
                                ui,
                                entry,
                                selected_path.as_ref() == Some(&entry.path),
                                self.missing.contains(&entry.path),
                                remaining,
                            ) {
                                action = Some(next);
                            }
                        }
                    });
            }
        }
        if enter && action.is_none() {
            action = selected_path.map(Action::Open);
        }
        action
    }
}

fn sort_name(sort: Sort) -> &'static str {
    match sort {
        Sort::Recent => "По дате",
        Sort::Name => "По имени",
    }
}

fn empty_list(ui: &Ui, rect: Rect, empty: bool) {
    let (title, hint) = if empty {
        (
            "Нет проектов",
            "Создайте новый проект или откройте существующий",
        )
    } else {
        (
            "Ничего не найдено",
            "Попробуйте другое название или путь к проекту",
        )
    };
    let art = if empty {
        EmptyArt::Orbital {
            size: vec2(
                rect.width().min(440.),
                (rect.height() - 76.).clamp(0., 240.),
            ),
        }
    } else {
        EmptyArt::Badge {
            icon: theme::Icon::Search,
            size: 56.,
        }
    };
    EmptyState::new(title)
        .hint(hint)
        .title_size(20.)
        .hint_size(13.)
        .art(art)
        .art_offset(32.)
        .show(ui, rect);
}

fn project_row(
    ui: &mut Ui,
    entry: &RecentProject,
    selected: bool,
    missing: bool,
    remaining: f32,
) -> Option<Action> {
    let mut action = None;
    ui.push_id(&entry.path, |ui| {
        let row = ui.allocate_response(vec2(ui.available_width(), 72.), egui::Sense::click());
        // Only animate the painted card. The interaction rectangle stays in the list.
        let mut card = row.clone();
        card.rect = Rect::from_center_size(
            row.rect.center() + vec2(0., 12. * remaining),
            row.rect.size() * (1. - 0.012 * remaining),
        );
        let rect = card.rect.translate(row_surface(ui, &card, selected));
        tile::badge(
            ui,
            Rect::from_center_size(rect.left_center() + vec2(32., 0.), Vec2::splat(38.)),
            theme::Icon::Layer,
        );
        let label = |offset: f32| {
            Rect::from_min_max(
                rect.left_center() + vec2(63., offset - 10.),
                rect.right_center() + vec2(-132., offset + 10.),
            )
        };
        text::paint(
            ui,
            label(-11.),
            &entry.name,
            14.,
            if missing { MUTED } else { TEXT },
            TextWrap::SingleLine,
        );
        text::paint(
            ui,
            label(12.),
            &compact_path(&entry.path),
            12.,
            MUTED,
            TextWrap::SingleLine,
        );
        let right = rect.right_center() - vec2(13., 0.);
        if entry.favorite {
            ui.painter().text(
                right - vec2(0., 10.),
                egui::Align2::RIGHT_CENTER,
                "Избранное",
                egui::FontId::proportional(11.),
                GOLD,
            );
        }
        ui.painter().text(
            right + vec2(0., if entry.favorite { 10. } else { 0. }),
            egui::Align2::RIGHT_CENTER,
            if missing {
                "Не найден".into()
            } else {
                last_opened(entry.opened)
            },
            egui::FontId::proportional(12.),
            if missing { ERROR } else { MUTED },
        );
        row.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                true,
                selected,
                &entry.name,
            )
        });
        if row.double_clicked()
            || (row.has_focus() && row.clicked() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            action = Some(Action::Open(entry.path.clone()));
        } else if row.clicked() || row.secondary_clicked() {
            action = Some(Action::Select(entry.path.clone()));
        }
        let menu_id = row.id.with("actions");
        let keyboard = selected
            && !ui.ctx().memory(|m| m.top_modal_layer().is_some())
            && ui.is_enabled()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
        if keyboard {
            egui::Popup::open_id(ui.ctx(), menu_id);
        }
        if ui.input(|i| !i.focused || i.smooth_scroll_delta != Vec2::ZERO) {
            egui::Popup::close_id(ui.ctx(), menu_id);
        }
        let mut popup = egui::Popup::context_menu(&row)
            .id(menu_id)
            .frame(menu::frame(CHROME));
        if !row.secondary_clicked() && egui::Popup::position_of_id(ui.ctx(), menu_id).is_none() {
            popup = popup.at_position(rect.left_center() + vec2(20., 16.));
        }
        popup.show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            let path = &entry.path;
            for (label, icon, next) in [
                ("Открыть", theme::Icon::Open, Action::Open(path.clone())),
                (
                    if entry.favorite {
                        "Убрать из избранного"
                    } else {
                        "В избранное"
                    },
                    theme::Icon::Star,
                    Action::Favorite(path.clone()),
                ),
                (
                    "Показать папку",
                    theme::Icon::Open,
                    Action::Reveal(path.clone()),
                ),
                (
                    "Убрать из списка",
                    theme::Icon::Close,
                    Action::Forget(path.clone()),
                ),
            ] {
                let item =
                    ui.add_sized([210., 32.], Button::new(label).icon(icon, true).menu_item());
                if keyboard && label == "Открыть" {
                    item.request_focus();
                }
                if item.clicked() {
                    action = Some(next);
                    ui.close();
                }
            }
        });
    });
    action
}

fn last_opened(opened_ms: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let elapsed = now
        .saturating_sub(std::time::Duration::from_millis(opened_ms))
        .as_secs();
    match elapsed {
        0..=59 => "Только что".into(),
        60..=3_599 => format!("{} мин назад", elapsed / 60),
        3_600..=86_399 => format!("{} ч назад", elapsed / 3_600),
        _ => format!("{} дн назад", elapsed / 86_400),
    }
}
