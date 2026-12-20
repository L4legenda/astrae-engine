use super::{Music, Request, Song, art, widgets::*};
use crate::{
    components::{
        input::{self, SearchStyle},
        region,
    },
    mcp::inspect,
    theme::{self, ACTIVE, FOCUS, HOVER, Icon, MUTED, PANEL, TEXT},
};
use egui::{
    Align2, Color32, FontId, Rect, ScrollArea, Stroke, Ui, WidgetInfo, WidgetType, pos2, vec2,
};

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
            SEARCH.into(),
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
        let query = self.query.trim().to_lowercase();
        let visible: Vec<usize> = self
            .songs
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                (query.is_empty() || s.title.to_lowercase().contains(&query)).then_some(i)
            })
            .collect();
        if visible.is_empty() {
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
        if input.changed {
            scroll = scroll.vertical_scroll_offset(0.);
        } else if std::mem::take(&mut self.scroll_to)
            && let Some(i) = visible.iter().position(|&i| Some(i) == self.selected)
        {
            scroll =
                scroll.vertical_scroll_offset(((i as f32 + 0.5) * h - list.height() * 0.5).max(0.));
        }
        let mut select = None;
        let busy = self.busy();
        scroll.show_rows(&mut region, h, visible.len(), |ui, range| {
            for &i in &visible[range] {
                let song = &self.songs[i];
                let (_, item) = ui.allocate_space(vec2(ui.available_width(), h));
                let rect = item.shrink2(vec2(7., 2.));
                let current = Some(i) == self.selected && !busy;
                let id = format!("music.song.{i}");
                let response = hit(ui, rect, &id, &song.title, !busy);
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::Button, !busy, current, &song.title)
                });
                if response.clicked() && !busy {
                    select = Some((i, response.double_clicked()));
                }
                let hover = response.hovered() && !busy;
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
                song_row(ui, rect, song, current, current && self.playing());
                focus(ui, &response);
                response.on_hover_text(format!("{}\n{}", song.title, song.file.display()));
            }
        });
        if let Some((i, play)) = select {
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

fn song_row(ui: &Ui, r: Rect, song: &Song, current: bool, playing: bool) {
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
        area(r, x, h * 0.5 + 1., w - x - 8., 18.),
        &detail,
        12.,
        MUTED,
    );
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
