use super::{Music, Song, transport, widgets::*};
use crate::{
    components::{input::TextInput, region},
    mcp::inspect,
    theme::{ACTIVE, CHROME, EDGE, ERROR, FOCUS, HOVER, Icon, MUTED, PANEL, TEXT, WELL},
};
use astrae_music::{Draft, Score, Style, studio};
use egui::{Align2, FontId, Rect, ScrollArea, Stroke, StrokeKind, Ui, pos2, vec2};
use std::sync::Arc;

pub struct Form {
    pub title: String,
    style: Style,
    bpm: u16,
    bars: u16,
    seed: u32,
    looping: bool,
    pub score: Arc<Score>,
}

const STYLES: [(Style, &str, u16); 4] = [
    (Style::QuietPiano, "Пианино", 60),
    (Style::Suspense, "Тревога", 52),
    (Style::NightRoom, "Эмбиент", 48),
    (Style::Pulse, "Пульс", 90),
];

fn compose(style: Style, bpm: u16, bars: u16, seed: u32, looping: bool) -> Arc<Score> {
    let draft = Draft {
        style,
        bpm: Some(f64::from(bpm)),
        bars: Some(bars),
        seed,
        root: None,
    };
    let mut score = draft.compose().expect("constrained editor draft");
    score.looping = looping;
    Arc::new(score)
}

impl Form {
    pub fn new(songs: &[Song]) -> Self {
        let mut i = 1;
        let title = loop {
            let title = format!("Новый трек {i:02}");
            if !songs.iter().any(|s| s.title == title) {
                break title;
            }
            i += 1;
        };
        let style = Style::NightRoom;
        let seed = songs.len() as u32 + i;
        Self {
            title,
            style,
            bpm: 48,
            bars: 8,
            seed,
            looping: true,
            score: compose(style, 48, 8, seed, true),
        }
    }

    fn edit(&mut self, ui: &mut Ui, r: Rect) {
        let old = (self.style, self.bpm, self.bars, self.seed, self.looping);
        let w = r.width();
        label(ui, area(r, 0., 0., w, 20.), "Название", 13., MUTED);
        let input = ui.place(
            area(r, 0., 24., w, 36.),
            TextInput::new(&mut self.title, "Название трека").id(egui::Id::unique("music.title")),
        );
        inspect::response(ui, "music.title", "textbox", &input);
        crate::components::focus::ring(ui, &input);
        label(ui, area(r, 0., 74., w, 18.), "Стиль", 13., MUTED);
        let cell = (w - 6.) / 2.;
        for (i, (style, title, tempo)) in STYLES.into_iter().enumerate() {
            let b = area(
                r,
                (i % 2) as f32 * (cell + 6.),
                99. + (i / 2) as f32 * 40.,
                cell,
                34.,
            );
            let active = self.style == style;
            let id = format!("music.style.{i}");
            let response = hit(ui, b, &id, title, true);
            let fill = if active {
                ACTIVE
            } else if response.hovered() {
                HOVER
            } else {
                CHROME
            };
            let stroke = if active { FOCUS } else { EDGE };
            ui.painter().rect(
                b,
                5.,
                fill,
                Stroke::new(1.0_f32, stroke),
                StrokeKind::Inside,
            );
            let offset = if cell >= 100. {
                bars(ui, area(b, 10., 10., 14., 14.), PALETTE[i], false);
                30.
            } else {
                10.
            };
            label(
                ui,
                area(b, offset, 0., cell - offset - 3., 34.),
                title,
                13.,
                if active { FOCUS } else { TEXT },
            );
            focus(ui, &response);
            if response.clicked() && !active {
                self.style = style;
                self.bpm = tempo;
            }
        }
        self.bpm = number(
            ui,
            area(r, 0., 188., w, 45.),
            "music.bpm",
            "Темп",
            self.bpm,
            30..=200,
            " BPM",
        );
        let max = (self.bpm * 5 / 4).min(128);
        self.bars = number(
            ui,
            area(r, 0., 238., w, 45.),
            "music.bars",
            "Такты",
            self.bars.min(max),
            1..=max,
            "",
        );
        let line = area(r, 0., 291., w, 32.);
        if action(
            ui,
            area(line, 0., 0., w - 56., 32.),
            "music.variant",
            Some(Icon::Refresh),
            "Другой вариант",
            false,
            true,
        ) {
            self.seed = self.seed.wrapping_add(1);
        }
        label(
            ui,
            area(line, w - 46., 0., 46., 32.),
            &format!("#{}", self.seed),
            13.,
            MUTED,
        );
        let line = area(r, 0., 332., w, 34.);
        let response = hit(ui, line, "music.loop", "Зациклить", true);
        if response.clicked() {
            self.looping = !self.looping;
        }
        label(ui, line, "Зациклить", 13., TEXT);
        let toggle = area(line, w - 36., 7., 36., 20.);
        ui.painter()
            .rect_filled(toggle, 10., if self.looping { FOCUS } else { EDGE });
        ui.painter().circle_filled(
            pos2(
                toggle.left() + if self.looping { 26. } else { 10. },
                toggle.center().y,
            ),
            7.,
            if self.looping { WELL } else { MUTED },
        );
        focus(ui, &response);
        if old != (self.style, self.bpm, self.bars, self.seed, self.looping) {
            self.score = compose(self.style, self.bpm, self.bars, self.seed, self.looping);
        }
    }
}

fn number(
    ui: &mut Ui,
    r: Rect,
    id: &str,
    title: &str,
    value: u16,
    range: std::ops::RangeInclusive<u16>,
    unit: &'static str,
) -> u16 {
    let lo = *range.start();
    let span = (*range.end() - lo) as f32;
    let rect = area(r, 6., 22., r.width() - 12., 22.);
    let fraction = |n| (n - lo) as f32 / span;
    let (response, next) = slider(ui, rect, id, title, fraction(value), 1. / span);
    let mut n = next.map_or(value, |x| (x * span).round() as u16 + lo);
    let wheel = crate::components::number::wheel(ui, &response);
    n = i64::from(n)
        .saturating_add(wheel)
        .clamp(lo.into(), (*range.end()).into()) as u16;
    label(ui, area(r, 0., 0., r.width() - 84., 22.), title, 13., MUTED);
    let field = ui.place(
        area(r, r.width() - 78., 0., 78., 22.),
        crate::components::number::value_with_mode(&mut n, range, 1., true, |v| {
            v.max_decimals(0).suffix(unit)
        }),
    );
    inspect::response(ui, format_args!("{id}.value"), "number", &field);
    focus(ui, &field);
    transport::line(ui.painter(), rect, fraction(n), FOCUS);
    focus(ui, &response);
    n
}

impl Music {
    pub fn composer(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0., PANEL);
        let w = r.width();
        let h = r.height();
        let top = if h < 340. { 38. } else { 47. };
        if icon_button(
            ui,
            area(r, 8., (top - 30.) / 2., 30., 30.),
            "music.back",
            Icon::Back,
            "К медиатеке · Esc",
        ) {
            self.form = None;
            self.error = None;
            return;
        }
        heading(ui, area(r, 43., 0., w - 53., top), "Новый трек", 16., TEXT);
        let Some(form) = &mut self.form else { return };
        if w > 385. && h < 485. {
            let style = STYLES
                .iter()
                .find(|s| s.0 == form.style)
                .map_or("", |s| s.1);
            ui.painter().text(
                r.right_top() + vec2(-16., top * 0.5),
                Align2::RIGHT_CENTER,
                format!(
                    "{}  ·  {} BPM  ·  {}",
                    style,
                    form.bpm,
                    plural(form.bars as usize, ["такт", "такта", "тактов"])
                ),
                FontId::proportional(13.),
                MUTED,
            );
        }
        let error = studio::validate_name(&form.title)
            .err()
            .map(|e| e.to_string())
            .or_else(|| {
                let name = form.title.to_lowercase();
                self.songs
                    .iter()
                    .any(|s| s.score.is_some() && s.title.to_lowercase() == name)
                    .then(|| "Выберите свободное название".to_owned())
            });
        let bottom = if error.is_some() { 91. } else { 60. };
        let content = area(r, 0., top, w, h - top - bottom);
        if content.is_positive() {
            let mut section = region::top_down(ui, "music.form", content);
            let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
            if content.height() < 372. {
                section.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                scroll = scroll
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible);
            }
            scroll.show(&mut section, |ui| {
                let (_, body) = ui.allocate_space(vec2(ui.available_width(), 372.));
                form.edit(ui, body.shrink2(vec2(16., 0.)));
            });
        }
        ui.painter()
            .hline(r.x_range(), r.bottom() - bottom, Stroke::new(1.0_f32, EDGE));
        if let Some(ref error) = error {
            crate::components::text::paint(
                ui,
                area(r, 16., h - bottom + 5., w - 32., 36.),
                error,
                12.,
                ERROR,
                crate::components::text::TextWrap::Lines(2),
            );
        }
        let create = area(r, 15., h - 47., w - 30., 36.);
        let caption = format!("Создать трек  ·  {}", clock(form.score.seconds()));
        let clicked = action(
            ui,
            create,
            "music.render",
            None,
            &caption,
            true,
            error.is_none(),
        );
        if let Some(lib) = &self.library {
            ui.interact(
                create,
                ui.scope_id().with("music.output"),
                egui::Sense::hover(),
            )
            .on_hover_text(format!(
                "WAV и партитура\n{}",
                lib.roots.output.join(&form.title).display()
            ));
        }
        if clicked {
            let title = form.title.clone();
            let score = form.score.clone();
            self.start_render(ui.ctx(), title, score);
        }
    }
}
