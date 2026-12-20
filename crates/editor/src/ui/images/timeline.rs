//! The filmstrip sits below the canvas. A single worker precomposes
//! nearby frames, keeping the amount of queued full-size pixel data bounded.
use super::*;

struct Frame {
    thumbnail: egui::TextureHandle,
    canvas: Option<photo::Canvas>,
}
struct Preview {
    thumb: egui::ColorImage,
    canvas: Option<photo::Canvas>,
}
#[derive(Default)]
pub struct Timeline {
    pub visible: bool,
    pub playing: bool,
    next: f64,
    cache: HashMap<u64, Frame>,
    pending: Option<(u64, Task<Preview>)>,
    marker: Option<f32>,
    last: Option<usize>,
    pub current: Option<photo::Canvas>,
    visible_frames: std::ops::Range<usize>,
    travel: f32,
}

pub fn panel(canvas: Rect) -> Rect {
    let (height, inset) = if canvas.height() < 270. {
        (86., 4.)
    } else if canvas.height() < 490. {
        (110., 8.)
    } else {
        (143., 16.)
    };
    let size = vec2((canvas.width() - 8.).min(520.), height);
    Rect::from_min_size(
        canvas.center_bottom() - vec2(size.x / 2., size.y + inset),
        size,
    )
}

fn thumbnail_size(w: u32, h: u32) -> [usize; 2] {
    let scale = (80. / w as f32).min(40. / h as f32);
    [w, h].map(|v| (v as f32 * scale).round().max(1.) as usize)
}

fn compose(document: &astrae_paint::doc::Document, full: bool) -> Preview {
    let image = astrae_paint::composite(document);
    let [width, height] = thumbnail_size(image.width, image.height);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let sy =
            ((2 * y + 1) * image.height as usize / (2 * height)).min(image.height as usize - 1);
        for x in 0..width {
            let sx =
                ((2 * x + 1) * image.width as usize / (2 * width)).min(image.width as usize - 1);
            let i = (sy * image.width as usize + sx) * 4;
            let rgba = &image.pixels[i..i + 4];
            let a = rgba[3] as u32;
            let channel = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
            pixels.push(Color32::from_rgb(
                channel(rgba[0]),
                channel(rgba[1]),
                channel(rgba[2]),
            ));
        }
    }
    let canvas = full.then(|| {
        let gpu = photo::Canvas::new(image.width, image.height);
        gpu.update([0, 0, image.width, image.height], image.pixels);
        gpu
    });
    Preview {
        thumb: egui::ColorImage::new([width, height], pixels),
        canvas,
    }
}

impl Timeline {
    #[cfg(test)]
    pub fn ready(&self, count: usize) -> bool {
        self.cache.len() == count
    }
    #[cfg(test)]
    pub fn visible_range(&self) -> std::ops::Range<usize> {
        self.visible_frames.clone()
    }
    pub fn toggle(&mut self) {
        self.visible ^= true;
        if !self.visible {
            self.suspend();
        }
    }
    pub fn suspend(&mut self) {
        self.stop();
        self.cache.clear();
        self.pending = None;
        self.visible_frames = 0..0;
        self.last = None;
    }
    pub fn stop(&mut self) {
        self.playing = false;
        self.current = None;
    }
    fn prepare(&mut self, ui: &Ui, book: &Book) {
        let size = book.live.size();
        let frame_bytes = (size.width as usize * size.height as usize * 5).max(1);
        let buffer = ((96 << 20) / frame_bytes).clamp(2, 24).min(book.count());
        // Limit the work per redraw to the playback window and visible strip.
        // The revision is independent of position when frames are inserted.
        let at = |offset| (book.current() + offset) % book.count();
        let ahead = if self.playing { buffer } else { 1 };
        let visible = self.visible_frames.clone().filter(|&i| i < book.count());
        let wanted = (0..ahead)
            .map(at)
            .chain(visible)
            .chain((ahead..buffer).map(at));
        let ids: Vec<_> = wanted.map(|i| (i, book.revision(i))).collect();
        let full = |i| (i + book.count() - book.current()) % book.count() < buffer;
        if let Some((id, job)) = &self.pending
            && let Some(result) = job.poll()
        {
            if let Ok(preview) = result {
                let texture = ui.ctx().load_texture(
                    format!("frame-{id}"),
                    preview.thumb,
                    egui::TextureOptions::LINEAR,
                );
                self.cache.insert(
                    *id,
                    Frame {
                        thumbnail: texture,
                        canvas: preview.canvas,
                    },
                );
            }
            self.pending = None;
        }
        self.cache.retain(|id, item| {
            let Some(&(index, _)) = ids.iter().find(|(_, revision)| revision == id) else {
                return false;
            };
            if !full(index) {
                item.canvas = None;
            }
            true
        });
        if self.pending.is_none()
            && !ui.input(|i| i.pointer.any_down())
            && let Some((index, id)) = ids.into_iter().find(|&(i, id)| {
                self.cache
                    .get(&id)
                    .is_none_or(|f| full(i) && f.canvas.is_none())
            })
        {
            let document = book.frame(index).clone();
            let full = full(index);
            self.pending = Some((
                id,
                Task::spawn(Some(ui.ctx()), move || Ok(compose(&document, full))),
            ));
        }
    }
    pub fn tick(&mut self, ui: &Ui, book: &mut Book, notice: &mut Option<String>) {
        self.prepare(ui, book);
        if self.playing {
            let now = ui.input(|i| i.time);
            let period = 1. / book.fps() as f64;
            let next = (book.current() + 1) % book.count();
            if now >= self.next
                && self
                    .cache
                    .get(&book.revision(next))
                    .is_some_and(|v| v.canvas.is_some())
            {
                if let Err(e) = book.select(next) {
                    *notice = Some(e.to_string());
                    self.stop();
                    return;
                }
                self.next = (self.next + period).max(now + 0.2 * period);
            }
            if let Some(frame) = self.cache.get(&book.live.revision) {
                self.current = frame.canvas.clone();
            }
            if self.next > now {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(self.next - now));
            }
            self.travel = (self.travel + ui.input(|i| i.stable_dt) * 35.) % 15.;
            ui.ctx().request_repaint_after(Duration::from_millis(34));
        }
    }
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, book: &mut Book, notice: &mut Option<String>) {
        let p = ui.painter_at(rect);
        let playing =
            ui.ctx()
                .animate_bool_with_time(ui.scope_id().with("running"), self.playing, 0.18);
        photo::controls::timeline(&p, rect, false, playing, self.travel);
        let position = format!("{} / {}", book.current() + 1, book.count());
        let counter_width = crate::components::text::size(ui, &position, 12.).x + 10.;
        // Reserve the counter and duplicate button before fitting translated
        // labels. The counter grows from 1 / 1 up to 4096 / 4096.
        let compact = rect.width() < 442. + counter_width;
        let tiny = rect.width() < 232. + counter_width;
        let short = rect.height() < 100.;
        let mut action = None;
        let margin = if tiny { 4. } else { 10. };
        let icon_size = if tiny { 28. } else { 32. };
        let header = rect.min + vec2(margin, if short { 4. } else { 10. });
        let play = Rect::from_min_size(header, vec2(if compact { icon_size } else { 140. }, 30.));
        ui.add_enabled_ui(book.count() > 1, |ui| {
            let r = box_at(ui, play, "play-frames", self.playing);
            icon::paint(
                ui,
                if self.playing {
                    Icon::Pause
                } else {
                    Icon::Play
                },
                TEXT,
                play.left_center() + vec2(if compact { icon_size * 0.5 } else { 17. }, 0.),
                14.,
            );
            if !compact {
                label(
                    &p,
                    play.left_center() + vec2(31., 0.),
                    Align2::LEFT_CENTER,
                    if self.playing {
                        "Пауза"
                    } else {
                        "Воспроизвести"
                    },
                    13.,
                    TEXT,
                );
            }
            let hint = if self.playing {
                "Пауза"
            } else {
                "Воспроизвести"
            };
            identify(&r, hint, self.playing);
            if r.on_hover_text(hint).clicked() {
                self.playing ^= true;
                self.next = ui.input(|i| i.time) + 1. / book.fps() as f64;
                ui.ctx().request_repaint();
            }
        });
        let width = if compact { icon_size } else { 134. };
        let add = Rect::from_min_size(
            pos2(rect.right() - width - margin, header.y),
            vec2(width, 30.),
        );
        if button(
            ui,
            add,
            "add-frame",
            if compact {
                "+"
            } else {
                "+  Добавить кадр"
            },
            false,
        )
        .on_hover_text("Добавить пустой кадр")
        .clicked()
        {
            action = Some(Action::New(false));
        }
        let options_rect = Rect::from_min_size(
            add.min - vec2(if tiny { icon_size + 4. } else { 110. }, 0.),
            vec2(if tiny { icon_size } else { 104. }, 30.),
        );
        let options = if tiny {
            glyph(
                ui,
                options_rect,
                "options",
                Icon::More,
                "Параметры анимации",
                false,
            )
        } else {
            button(ui, options_rect, "options", "Параметры", false)
        };
        let mut end = options_rect.left();
        let duplicate_step = icon_size + if tiny { 4. } else { 6. };
        if end - play.right() >= duplicate_step + counter_width {
            let duplicate = Rect::from_min_size(
                options_rect.min - vec2(duplicate_step, 0.),
                vec2(icon_size, 30.),
            );
            if glyph(
                ui,
                duplicate,
                "duplicate-frame",
                Icon::Copy,
                "Дублировать кадр",
                false,
            )
            .clicked()
            {
                action = Some(Action::New(true));
            }
            end = duplicate.left();
        }
        let counter = Rect::from_min_max(play.right_top(), pos2(end, play.bottom()));
        let short_label =
            (counter.width() < counter_width).then(|| (book.current() + 1).to_string());
        label(
            &p,
            counter.center(),
            Align2::CENTER_CENTER,
            short_label.as_deref().unwrap_or(&position),
            12.,
            TEXT,
        );
        if short_label.is_some() {
            ui.interact(counter, ui.scope_id().with("frame-number"), Sense::hover())
                .on_hover_text(&position);
        }
        dropdown_menu(ui, &options).show(|ui| {
            menu::header(ui, "Скорость, кадров в секунду");
            ui.horizontal(|ui| {
                for fps in [4, 8, 12, 18, 24] {
                    if ui
                        .selectable_label(book.fps() == fps, fps.to_string())
                        .clicked()
                    {
                        book.set_fps(fps);
                        ui.close();
                    }
                }
            });
            ui.separator();
            if menu::item(ui, Icon::Copy, "Дублировать кадр", "") {
                action = Some(Action::New(true));
                ui.close();
            }
            ui.add_enabled_ui(book.count() > 1, |ui| {
                if menu::item(ui, Icon::Trash, "Удалить кадр", "") {
                    action = Some(Action::Delete);
                    ui.close();
                }
            });
        });
        let film = Rect::from_min_max(
            header + vec2(0., if short { 33. } else { 38. }),
            rect.max - vec2(10., if short { 3. } else { 9. }),
        );
        photo::controls::timeline(&p, film, true, playing, self.travel);
        let inner = film.shrink2(vec2(12., if short { 6. } else { 9. }));
        let mut visible = 0..0;
        self.marker = None;
        ui.scope_builder(
            egui::UiBuilder::new().id_salt("frames").max_rect(inner),
            |ui| {
                ui.set_clip_rect(inner);
                egui::ScrollArea::horizontal()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            let size = book.live.size();
                            let [width, _] = thumbnail_size(size.width, size.height);
                            let tile_size =
                                vec2((width as f32 + 6.).max(26.), (inner.height() - 4.).min(46.));
                            let step = tile_size.x + 5.;
                            let (_, strip) = ui
                                .allocate_space(vec2(step * book.count() as f32 - 5., tile_size.y));
                            let tile_at = |i: usize| {
                                Rect::from_min_size(
                                    strip.min + vec2(i as f32 * step, 0.),
                                    tile_size,
                                )
                            };
                            let selected = tile_at(book.current());
                            if self.last != Some(book.current()) {
                                ui.scroll_to_rect(selected, None);
                                self.last = Some(book.current());
                            }
                            self.marker = Some(ui.ctx().animate_value_with_time(
                                ui.scope_id().with("marker"),
                                selected.center().x,
                                0.13,
                            ));
                            let clip = ui.clip_rect();
                            let first = ((clip.left() - strip.left()) / step).floor() as usize;
                            let end = ((clip.right() - strip.left()) / step).ceil() as usize;
                            visible = first.min(book.count())..end.min(book.count());
                            for i in visible.clone() {
                                let tile = tile_at(i);
                                let r = ui.interact(
                                    tile,
                                    ui.scope_id().with(("frame", i)),
                                    Sense::click(),
                                );
                                let active = book.current() == i;
                                let thumb = self.cache.get(&book.revision(i)).map(|f| &f.thumbnail);
                                let color = if active {
                                    FOCUS
                                } else if r.hovered() {
                                    TEXT
                                } else {
                                    EDGE
                                };
                                ui.painter().rect(
                                    tile,
                                    7.,
                                    PANEL,
                                    Stroke::new(1.0_f32, color),
                                    StrokeKind::Inside,
                                );
                                if let Some(tex) = thumb {
                                    ui.painter().image(
                                        tex.id(),
                                        Rect::from_center_size(
                                            tile.center(),
                                            tex.resolution_vec2()
                                                * ((tile_size.y - 6.) / tex.resolution_vec2().y)
                                                    .min(1.),
                                        ),
                                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                        Color32::WHITE,
                                    );
                                } else {
                                    label(
                                        ui.painter(),
                                        tile.center(),
                                        Align2::CENTER_CENTER,
                                        &(i + 1).to_string(),
                                        12.,
                                        TEXT,
                                    );
                                }
                                if r.clicked() {
                                    action = Some(Action::Select(i));
                                }
                                keyboard_ring(ui, &r);
                                identify(&r, &format!("Кадр {}", i + 1), active);
                                if r.secondary_clicked() {
                                    self.stop();
                                }
                                menu::context(&r).show(|ui| {
                                    if menu::item(ui, Icon::Copy, "Дублировать кадр", "")
                                    {
                                        action = Some(Action::Duplicate(i));
                                        ui.close();
                                    }
                                });
                                r.on_hover_text(format!("Кадр {} · ПКМ — дублировать", i + 1));
                            }
                        });
                    });
            },
        );
        if self.visible_frames != visible {
            self.visible_frames = visible;
            ui.ctx().request_repaint();
        }
        if let Some(x) = self.marker.filter(|&x| x > film.left() && x < film.right()) {
            p.rect_filled(
                Rect::from_center_size(pos2(x, film.top() + 6.), vec2(20., 3.)),
                1.5,
                FOCUS,
            );
        }
        if let Some(action) = action {
            self.stop();
            let result = match action {
                Action::New(copy) => book.insert(copy),
                Action::Duplicate(index) => book.select(index).and_then(|_| book.insert(true)),
                Action::Delete => book.remove(),
                Action::Select(i) => book.select(i),
            };
            *notice = result.err().map(|e| e.to_string());
            ui.ctx().request_repaint();
        }
    }
}

enum Action {
    New(bool),
    Duplicate(usize),
    Delete,
    Select(usize),
}
