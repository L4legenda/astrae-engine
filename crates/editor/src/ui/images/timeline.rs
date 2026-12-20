//! The filmstrip floats above the canvas. A single worker precomposes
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
    let size = vec2(520_f32.min(canvas.width() * 0.92), 143.);
    Rect::from_min_size(
        canvas.center_bottom() - vec2(size.x / 2., size.y + 16.),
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
        let compact = rect.width() < 447.;
        let mut action = None;
        let header = rect.min + vec2(11., 10.);
        let play = Rect::from_min_size(header, vec2(if compact { 38. } else { 148. }, 30.));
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
                play.left_center() + vec2(17., 0.),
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
            if r.clicked() {
                self.playing ^= true;
                self.next = ui.input(|i| i.time) + 1. / book.fps() as f64;
                ui.ctx().request_repaint();
            }
        });
        let add = Rect::from_min_size(
            rect.right_top() + vec2(if compact { -52. } else { -145. }, 10.),
            vec2(if compact { 41. } else { 134. }, 30.),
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
        .clicked()
        {
            action = Some(Action::New(false));
        }
        let options = button(
            ui,
            Rect::from_min_size(add.min - vec2(110., 0.), vec2(104., 30.)),
            "options",
            "Параметры",
            false,
        );
        menu::popup(&options).show(|ui| {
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
        let film = Rect::from_min_max(header + vec2(0., 38.), rect.max - vec2(11., 11.));
        photo::controls::timeline(&p, film, true, playing, self.travel);
        let inner = film.shrink2(vec2(12., 9.));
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
                            let tile_size = vec2((width as f32 + 6.).max(26.), 46.);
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
                                            tex.resolution_vec2(),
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
                                r.on_hover_text(format!("Кадр {}", i + 1));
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
    Delete,
    Select(usize),
}
