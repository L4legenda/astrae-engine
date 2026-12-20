use super::{Music, Progress, art, instrument, timeline::Timeline, widgets::*};
use crate::{
    components::{icon, region},
    theme::{self, CHROME, EDGE, ERROR, FOCUS, Icon, MUTED, PANEL, TEXT},
};
use astrae_music::Score;
use egui::{Color32, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::sync::atomic::Ordering;

struct Build {
    parts: f32,
    fraction: f32,
    status: String,
    replay: bool,
}

impl Build {
    fn live(score: &Score, p: Progress) -> Self {
        let count = score.tracks.len();
        let mut parts = count as f32;
        let (status, fraction) = match p {
            Progress::Synth { track, done, total } => {
                let index = track.min(count - 1);
                let inst = instrument(score.tracks[index].instrument);
                parts = index as f32 + (done as f32 / total.max(1) as f32).clamp(0., 1.);
                (
                    format!("Синтез  ·  {inst}  ·  {} из {count}", index + 1),
                    0.88 * parts / count as f32,
                )
            }
            Progress::Reverb => ("Реверберация".into(), 0.9),
            Progress::Master => ("Сведение".into(), 0.95),
            Progress::Writing => ("Сохранение WAV".into(), 0.99),
        };
        Self {
            parts,
            fraction,
            status,
            replay: false,
        }
    }

    fn replay(score: &Score, t: f32) -> Self {
        let count = score.tracks.len();
        let fraction = t.clamp(0., 1.);
        let parts = fraction * count as f32;
        let index = (parts as usize).min(count - 1);
        let inst = instrument(score.tracks[index].instrument);
        Self {
            status: format!("Повтор сборки  ·  {inst}  ·  {} из {count}", index + 1),
            fraction,
            parts,
            replay: true,
        }
    }
}

impl Music {
    pub fn panel(&mut self, ui: &mut Ui) {
        let frame = ui.max_rect();
        let p = ui.painter_at(frame);
        p.rect_filled(frame, 0., PANEL);
        p.hline(frame.x_range(), frame.top(), Stroke::new(1.0_f32, EDGE));
        p.rect_filled(
            Rect::from_center_size(pos2(frame.center().x, frame.top() + 3.), vec2(40., 2.)),
            1.,
            Color32::from_rgb(79, 79, 91),
        );
        let mut r = frame.with_min_y(frame.top() + theme::DRAWER_GRIP);
        if r.height() < 88. || r.width() < 265. {
            return;
        }
        if let Some(error) = &self.error {
            let notice = r.with_max_y(r.top() + 34.);
            p.rect_filled(notice, 0., Color32::from_rgb(53, 26, 32));
            icon::paint(
                ui,
                Icon::Alert,
                ERROR,
                notice.left_center() + vec2(19., 0.),
                16.,
            );
            let body = area(notice, 34., 0., r.width() - 75., 34.);
            label(ui, body, error, 13., TEXT);
            ui.interact(body, ui.scope_id().with("music.error"), Sense::hover())
                .on_hover_text(error);
            if icon_button(
                ui,
                area(notice, r.width() - 35., 2., 30., 30.),
                "music.dismiss",
                Icon::Close,
                "Скрыть сообщение",
            ) {
                self.error = None;
            }
            r.min.y = notice.bottom();
        }
        let narrow = r.width() < 685.;
        if !narrow {
            self.show_list = false;
        }
        let edit = self.form.is_some() && !self.busy();
        let list = narrow && (self.show_list || (!self.busy() && self.song().is_none()));
        if !narrow || list || edit {
            let width = if narrow {
                r.width()
            } else if edit {
                (r.width() * 0.25).clamp(256., 336.)
            } else {
                (r.width() * 0.235).clamp(223., 348.)
            };
            let sidebar = r.with_max_x(r.left() + width);
            let mut left = region::top_down(ui, "music.sidebar", sidebar);
            if edit {
                self.composer(&mut left, sidebar);
            } else {
                self.catalog(&mut left, sidebar, narrow);
            }
            if narrow {
                return;
            }
            p.vline(sidebar.right(), r.y_range(), Stroke::new(1.0_f32, EDGE));
            r.min.x = sidebar.right() + 1.;
        }
        let mut stage = region::top_down(ui, "music.stage", r);
        self.stage(&mut stage, r, narrow);
    }

    fn stage(&mut self, ui: &mut Ui, r: Rect, narrow: bool) {
        let now = ui.input(|i| i.time);
        let edit = self.form.is_some() && !self.busy();
        let (title, score, seconds, subtitle) = if let Some(job) = &self.job {
            (
                job.title.clone(),
                Some(job.score.clone()),
                job.score.seconds(),
                String::new(),
            )
        } else if let Some(form) = &self.form {
            (
                form.title.clone(),
                Some(form.score.clone()),
                form.score.seconds(),
                String::new(),
            )
        } else if let Some(song) = self.song() {
            (
                song.title.clone(),
                song.score.clone(),
                song.seconds,
                format!("{}   ·   {}", song.format(), clock(song.seconds)),
            )
        } else {
            (String::new(), None, 0., String::new())
        };
        let empty = !edit && !self.busy() && self.song().is_none();
        let build = if let Some(job) = &self.job {
            Some(Build::live(&job.score, job.progress))
        } else if let (Some(start), Some(score)) = (self.replay, score.as_ref()) {
            Some(Build::replay(
                score,
                ((now - start) / self.replay_seconds()) as f32,
            ))
        } else {
            None
        };
        let description = if let Some(b) = &build {
            b.status.clone()
        } else if let Some(s) = &score {
            let measures = plural(s.bars as usize, ["такт", "такта", "тактов"]);
            format!("{} BPM   ·   {measures}   ·   {}", s.bpm, clock(seconds))
        } else {
            subtitle
        };

        let compact = r.height() < 390.;
        let tiny = r.height() < 260.;
        let header = if compact { 54. } else { 70. };
        let player = if empty {
            0.
        } else if compact {
            50.
        } else {
            66.
        };
        let available = (r.height() - header - player).max(0.);
        let mut art_height = if empty || available < 80. {
            available
        } else if tiny {
            (available - 78.).max(0.)
        } else {
            (available * 0.42)
                .clamp(64., 260.)
                .min((available - 96.).max(0.))
        };
        // Make room for every part before resorting to a vertically scrolled score.
        if let Some(score) = &score
            && !tiny
        {
            let target = if available < 300. { 26. } else { 32. } * score.tracks.len() as f32 + 28.;
            art_height = art_height.min((available - target).max(64.));
        }
        let switch = tiny && !empty && available >= 48. && r.width() >= 400.;
        if switch {
            art_height = if self.compact_parts { 0. } else { available };
        }
        let head = r.with_max_y(r.top() + header);
        let field = r.with_max_y(head.bottom() + art_height);
        let arrangement = area(
            r,
            0.,
            header + art_height,
            r.width(),
            available - art_height,
        );
        let foot = r.with_min_y(r.bottom() - player);
        let p = ui.painter_at(r);
        let (time, energy) = if let Some(b) = &build {
            // Arrive at the paused frame without snapping the waves back to zero.
            ((b.fraction - 1.) * 6., [0.; 3])
        } else if edit || empty {
            (0., [0.; 3])
        } else {
            let playing = self.playing();
            let energy = self.energy();
            self.player
                .motion
                .sample(now, playing, seconds * self.player.position as f64, energy)
        };
        if art_height > 0. {
            crate::effects::MusicWaves {
                rect: field,
                header,
                seed: art::seed(&title) ^ score.as_ref().map_or(0, |s| s.seed),
                time,
                energy,
                reveal: build.as_ref().map(|b| b.fraction),
            }
            .paint(&p);
        }

        if !empty {
            p.rect_filled(foot, 0., CHROME);
            p.hline(foot.x_range(), foot.top(), Stroke::new(1.0_f32, EDGE));
        }
        let foot = if switch {
            foot.with_max_x(foot.right() - 46.)
        } else {
            foot
        };
        if switch
            && icon_button(
                ui,
                Rect::from_center_size(r.right_bottom() - vec2(23., player * 0.5), vec2(30., 30.)),
                "music.detail",
                if self.compact_parts {
                    Icon::Visible
                } else {
                    Icon::Sliders
                },
                if self.compact_parts {
                    "Показать визуализацию"
                } else {
                    "Показать партии"
                },
            )
        {
            self.compact_parts = !self.compact_parts;
        }
        let center = head.center().y;
        let mut left = r.left() + if compact { 14. } else { 22. };
        if narrow && !self.busy() {
            let list = Rect::from_center_size(pos2(left + 15., center), vec2(32., 32.));
            if icon_button(ui, list, "music.list", Icon::Folder, "Медиатека · Ctrl+F") {
                self.show_list = true;
            }
            left += 41.;
        }
        let width = (head.right() - left - 14.).max(0.);
        let head_text = if empty {
            "Музыка"
        } else if title.is_empty() {
            "Без названия"
        } else {
            &title
        };
        let name = Rect::from_min_size(
            pos2(left, center - if empty { 14. } else { 23. }),
            vec2(width, 27.),
        );
        heading(
            ui,
            name,
            head_text,
            if compact || width < 212. { 18. } else { 22. },
            TEXT,
        );
        ui.interact(
            name,
            ui.scope_id().with("music.track_title"),
            Sense::hover(),
        )
        .on_hover_text(head_text);
        if empty {
            return;
        }
        let sub = Rect::from_min_size(pos2(left, center + 5.), vec2(width, 21.));
        label(
            ui,
            sub,
            &description,
            13.,
            if build.is_some() { FOCUS } else { MUTED },
        );
        ui.interact(sub, ui.scope_id().with("music.metadata"), Sense::hover())
            .on_hover_text(description);
        if let Some(b) = &build {
            let line = field.bottom() - 1.;
            p.hline(field.x_range(), line, Stroke::new(2.0_f32, EDGE));
            p.hline(
                field.left()..=field.left() + field.width() * b.fraction,
                line,
                Stroke::new(2.0_f32, FOCUS),
            );
        }
        let timeline = Timeline {
            score: score.as_deref(),
            audio: if edit || self.busy() {
                None
            } else {
                self.player.decoded.as_ref()
            },
            seconds,
            position: self.player.position,
            playing: self.playing(),
            seekable: !edit && !self.busy(),
            parts: build.as_ref().map(|b| b.parts),
        };
        if let Some(next) = timeline.show(ui, arrangement) {
            self.replay = None;
            self.player.seek(next);
        }
        if edit || build.as_ref().is_some_and(|b| !b.replay) {
            self.status(ui, foot);
        } else {
            self.transport(ui, foot);
        }
    }

    fn status(&self, ui: &mut Ui, r: Rect) {
        let worker = self.job.as_ref().and_then(|j| j.local.as_ref());
        let message = match &self.job {
            Some(j) if j.local.is_none() => "ИИ создаёт трек через MCP",
            Some(_) => "Создаём трек",
            None => "Предпросмотр партитуры",
        };
        bars(
            ui,
            Rect::from_center_size(r.left_center() + vec2(28., 0.), vec2(18., 18.)),
            FOCUS,
            self.busy(),
        );
        let space = if worker.is_some() { 165. } else { 62. };
        label(
            ui,
            area(r, 49., 0., r.width() - space, r.height()),
            message,
            14.,
            TEXT,
        );
        if let Some(local) = worker {
            let cancel = Rect::from_center_size(r.right_center() - vec2(64., 0.), vec2(98., 32.));
            if action(
                ui,
                cancel,
                "music.cancel",
                None,
                "Отменить",
                false,
                !local.cancel.load(Ordering::Relaxed),
            ) {
                local.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    fn energy(&self) -> [f32; 3] {
        let Some(data) = &self.player.decoded else {
            return [0.; 3];
        };
        let i = (self.player.position * data.energy.len() as f32) as usize;
        // Average adjacent 20 ms slices. A wider window smears short attacks.
        let slice = &data.energy[i.saturating_sub(1)..(i + 2).min(data.energy.len())];
        let mut bands = [0.; 3];
        for block in slice {
            for j in 0..3 {
                bands[j] += block[j];
            }
        }
        for (band, scale) in bands.iter_mut().zip([5., 8., 24.]) {
            // A soft knee keeps dynamics on loud masters.
            let level = *band * scale / slice.len().max(1) as f32;
            *band = level / (1. + level * level).sqrt();
        }
        bands
    }
}
