use super::{Music, Request, Song, art, widgets::*};
use crate::{
    components::{
        input::{self, SearchStyle},
        region,
    },
    mcp::inspect,
    theme::{self, ACTIVE, FOCUS, HOVER, Icon, MUTED, PANEL, TEXT},
};
use egui::{Align2, Color32, FontId, Rect, Role, ScrollArea, Stroke, Ui, WidgetInfo, pos2, vec2};

/// Playback and the delete animation repaint continuously. Rebuild the sorted
/// row indices only when the library, search or disappearing song changes.
#[derive(Default)]
pub(super) struct Rows {
    query: Option<String>,
    removing: Option<std::path::PathBuf>,
    show_effect: bool,
    visible: Vec<usize>,
}

impl Rows {
    pub(super) fn invalidate(&mut self) {
        self.query = None;
    }

    fn update(&mut self, songs: &[Song], query: &str, removing: Option<&Song>) {
        if self.query.as_deref() == Some(query)
            && self.removing.as_ref() == removing.map(|song| &song.file)
        {
            return;
        }
        self.query = Some(query.to_owned());
        self.removing = removing.map(|song| song.file.clone());
        let query = query.to_lowercase();
        let matches = |song: &Song| query.is_empty() || song.title.to_lowercase().contains(&query);
        let effect = removing.filter(|song| matches(song));
        self.show_effect = effect.is_some();
        self.visible.clear();
        self.visible
            .extend(songs.iter().enumerate().filter_map(|(i, song)| {
                (effect.is_none_or(|deleted| deleted.file != song.file) && matches(song))
                    .then_some(i)
            }));
    }
}

impl Music {
    pub fn catalog(&mut self, ui: &mut Ui, r: Rect, narrow: bool) {
        let p = ui.painter_at(r);
        p.rect_filled(r, 0., PANEL);
        let w = r.width();
        let top = if r.height() < 345. { 42. } else { 52. };
        let y = (top - 30.) / 2.;
        let mut x = w - 40.;
        if narrow && self.song().is_some() {
            if icon_button(
                ui,
                area(r, x, y, 30., 30.),
                "music.hide_list",
                Icon::Back,
                "К треку · Esc",
            ) {
                self.show_list = false;
            }
            x -= 36.;
        }
        if self.deletion.can_undo() && !self.busy() {
            if icon_button(
                ui,
                area(r, x, y, 30., 30.),
                "music.undo_delete",
                Icon::Undo,
                "Вернуть удалённый трек · Ctrl+Z",
            ) {
                self.deletion.undo = true;
            }
            x -= 34.;
        }
        if icon_button(
            ui,
            area(r, x, y, 30., 30.),
            "music.refresh",
            Icon::Refresh,
            "Обновить медиатеку",
        ) && let Some(lib) = &self.library
        {
            lib.request(Request::Refresh);
        }
        bars(ui, area(r, 18., (top - 17.) / 2., 18., 17.), FOCUS, false);
        heading(ui, area(r, 45., 0., x - 45., top), "Медиатека", 16., TEXT);
        if x > 177. {
            let count = format!("{}", self.songs.len());
            let box_rect = area(r, 143., (top - 21.) / 2., 32., 21.);
            p.rect_filled(box_rect, 6., theme::CHROME);
            p.text(
                box_rect.center(),
                Align2::CENTER_CENTER,
                count,
                FontId::proportional(12.),
                MUTED,
            );
        }
        let search = area(r, 13., top, w - 26., 31.);
        let input = input::search(
            ui,
            search,
            &mut self.query,
            "Найти трек",
            egui::Id::unique(SEARCH),
            SearchStyle::Compact,
        );
        inspect::response(ui, SEARCH, "textbox", &input.response);
        if input.response.has_focus() {
            p.rect_stroke(
                search,
                5.,
                Stroke::new(1.0_f32, FOCUS),
                egui::StrokeKind::Inside,
            );
        }
        input.response.on_hover_text("Поиск по названию · Ctrl+F");
        let footer = if r.height() < 390. { 50. } else { 66. };
        let bottom = r.bottom() - footer;
        let create = Rect::from_center_size(
            pos2(r.center().x, bottom + footer * 0.5),
            vec2(w - 26., 34.),
        );
        p.hline(r.x_range(), bottom, Stroke::new(1.0_f32, theme::EDGE));
        if action(
            ui,
            create,
            "music.create",
            Some(Icon::Plus),
            "Новый трек",
            true,
            !self.busy(),
        ) {
            self.new_track();
            return;
        }
        let list = r.with_min_y(search.bottom() + 11.).with_max_y(bottom);
        if !list.is_positive() {
            return;
        }
        let query = self.query.trim();
        let progress = self.deletion.progress(ui.input(|i| i.time));
        let effect = self.deletion.effect.as_ref();
        self.rows
            .update(&self.songs, query, effect.map(|fx| &fx.song));
        let effect = effect.filter(|_| self.rows.show_effect);
        let visible = &self.rows.visible;
        if visible.is_empty() && effect.is_none() {
            let msg = if self.loading {
                "Поиск треков…"
            } else if query.is_empty() {
                "Здесь появятся треки"
            } else {
                "Ничего не найдено"
            };
            p.with_clip_rect(list).text(
                pos2(
                    list.center().x,
                    list.top() + 30_f32.min(list.height() * 0.5),
                ),
                Align2::CENTER_CENTER,
                msg,
                FontId::proportional(13.),
                MUTED,
            );
            return;
        }
        let mut region = region::top_down(ui, "songs", list);
        region.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .id_salt("library")
            .min_scrolled_height(0.)
            .auto_shrink([false, false]);
        let h = if r.height() > 510. { 60. } else { 52. };
        // Preserve the removed row's height until the light has passed, then
        // ease out the gap. Layout, clipping and hit targets move together.
        let slot = effect.map_or(visible.len(), |fx| {
            visible.partition_point(|&i| i < fx.index)
        });
        let t = progress.unwrap_or(1.);
        let u = ((t - 0.69) / 0.31).clamp(0., 1.);
        let gap = if effect.is_some() {
            h * (1. - u * u * (3. - 2. * u))
        } else {
            0.
        };
        if input.changed {
            scroll = scroll.vertical_scroll_offset(0.);
        } else if std::mem::take(&mut self.scroll_to)
            && let Some(i) = self
                .selected
                .and_then(|index| visible.binary_search(&index).ok())
        {
            scroll =
                scroll.vertical_scroll_offset(((i as f32 + 0.5) * h - list.height() * 0.5).max(0.));
        }
        let mut select = None;
        let mut remove = None;
        let busy = self.busy();
        scroll.show_viewport(&mut region, |ui, viewport| {
            ui.set_height(h * visible.len() as f32 + gap);
            let bounds = ui.max_rect();
            let row = |index: usize, offset: f32| {
                area(bounds, 0., index as f32 * h + offset, bounds.width(), h).shrink2(vec2(7., 2.))
            };
            if let Some(fx) = effect {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
                let rect = row(slot, 0.);
                if t < 0.70 && ui.is_rect_visible(rect) {
                    if fx.selected {
                        ui.painter().rect_filled(rect, 6., ACTIVE);
                        ui.painter().rect_filled(
                            area(rect, 0., 8., 3., rect.height() - 16.),
                            2.,
                            FOCUS,
                        );
                    }
                    song_row(ui, rect, &fx.song, fx.selected, false, true);
                    crate::effects::paint_track_dissolve(
                        ui.painter(),
                        rect,
                        t,
                        art::seed(&fx.song.title),
                    );
                }
            }
            let first = ((viewport.min.y - gap) / h).floor().max(0.) as usize;
            let end = ((viewport.max.y / h).ceil() as usize + 1).min(visible.len());
            for (index, &i) in visible.iter().enumerate().take(end).skip(first) {
                let song = &self.songs[i];
                let rect = row(index, if index >= slot { gap } else { 0. });
                let current = Some(i) == self.selected && !busy;
                let id = format!("music.song.{i}");
                let removable = !busy
                    && self
                        .library
                        .as_ref()
                        .is_some_and(|lib| lib.roots.local_root(&song.file).is_some());
                // Keep the hit area stable even on the first frame of a hover.
                let main = if removable {
                    rect.with_max_x(rect.right() - 40.)
                } else {
                    rect
                };
                let response = hit(ui, main, &id, &song.title, !busy);
                response.widget_info(|| {
                    WidgetInfo::selected(Role::Button, !busy, current, &song.title)
                });
                if response.clicked() && !busy {
                    select = Some((i, response.double_clicked()));
                }
                let hover = ui.rect_contains_pointer(rect) && !busy;
                if current || hover {
                    ui.painter()
                        .rect_filled(rect, 6., if current { ACTIVE } else { HOVER });
                    if current {
                        ui.painter().rect_filled(
                            area(rect, 0., 8., 3., rect.height() - 16.),
                            2.,
                            FOCUS,
                        );
                    }
                }
                let mut show_trash = false;
                if removable {
                    let hint = format!("Удалить «{}»", song.title);
                    let button = hit(
                        ui,
                        Rect::from_center_size(rect.right_center() - vec2(20., 0.), vec2(32., 32.)),
                        &format!("music.delete.{i}"),
                        &hint,
                        true,
                    );
                    show_trash = current || hover || button.has_focus();
                    if show_trash {
                        let color = if button.hovered() {
                            theme::ERROR
                        } else {
                            MUTED
                        };
                        crate::components::icon::paint(
                            ui,
                            Icon::Trash,
                            color,
                            button.rect.center(),
                            16.,
                        );
                        focus(ui, &button);
                    }
                    if button.clicked() {
                        remove = Some(i);
                    }
                    button.on_hover_text(hint);
                }
                song_row(
                    ui,
                    rect,
                    song,
                    current,
                    current && self.playing(),
                    show_trash,
                );
                focus(ui, &response);
                response.on_hover_text(format!("{}\n{}", song.title, song.file.display()));
            }
        });
        if let Some(i) = remove {
            self.ask_delete(i);
        } else if let Some((i, play)) = select {
            let was_playing = self.playing();
            if Some(i) != self.selected {
                self.select(i);
                self.scroll_to = false;
                self.player.play_on_load = was_playing || play;
            } else if play {
                self.play();
            }
            self.show_list = false;
        }
    }
}

fn song_row(ui: &Ui, r: Rect, song: &Song, current: bool, playing: bool, trash: bool) {
    let w = r.width();
    let h = r.height();
    let size = h - 16.;
    let art = area(r, 11., 8., size, size);
    art::sleeve(ui.painter(), art, art::seed(&song.title));
    if playing {
        ui.painter()
            .rect_filled(art, 5., Color32::from_black_alpha(128));
        bars(ui, art.shrink(8.), TEXT, true);
    }
    let x = size + 22.;
    let name = area(r, x, h * 0.5 - 19., w - x - 50., 19.);
    heading(
        ui,
        name,
        &song.title,
        14.,
        if current { FOCUS } else { TEXT },
    );
    let detail = match song.score.as_ref() {
        Some(s) => format!(
            "{}  ·  {} BPM",
            plural(s.tracks.len(), ["партия", "партии", "партий"]),
            s.bpm
        ),
        None => format!("Аудиофайл  ·  {}", song.format()),
    };
    label(
        ui,
        area(
            r,
            x,
            h * 0.5 + 1.,
            w - x - if trash { 42. } else { 8. },
            18.,
        ),
        &detail,
        12.,
        MUTED,
    );
    if trash {
        return;
    }
    let duration = if song.seconds > 0. {
        clock(song.seconds)
    } else {
        "—".into()
    };
    ui.painter().text(
        pos2(r.right() - 10., name.center().y),
        Align2::RIGHT_CENTER,
        duration,
        FontId::proportional(12.),
        if current { FOCUS } else { MUTED },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_follow_search_deletion_and_library_replacement() {
        let song = |title: &str| Song {
            file: title.into(),
            title: title.to_owned(),
            seconds: 1.,
            score: None,
            modified: std::time::SystemTime::UNIX_EPOCH,
        };
        let mut songs = [song("Свет"), song("Ночь"), song("Ясная ночь")];
        let mut rows = Rows::default();
        rows.update(&songs, "", None);
        assert_eq!(rows.visible, [0, 1, 2]);
        rows.update(&songs, "НОЧЬ", None);
        assert_eq!(rows.visible, [1, 2]);
        rows.update(&songs, "НОЧЬ", Some(&songs[1]));
        assert!(rows.show_effect);
        assert_eq!(rows.visible, [2]);
        rows.update(&songs, "НОЧЬ", Some(&songs[0]));
        assert!(!rows.show_effect);
        assert_eq!(rows.visible, [1, 2]);
        rows.update(&songs, "НОЧЬ", None);
        songs.swap(0, 2);
        rows.invalidate();
        rows.update(&songs, "НОЧЬ", None);
        assert_eq!(rows.visible, [0, 1]);
    }
}
