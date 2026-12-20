use egui::{
    Color32, FontId, Key, LayerId, Order, Pos2, Rect, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::{
    editor::Tab,
    theme::{self, FOCUS, Icon, PANEL, TEXT},
    tree_order::{self, Drop},
};

const THRESHOLD: f32 = 6.;
const CARD_SIZE: Vec2 = vec2(218., 28.);

pub struct Source {
    pub id: u64,
    pub name: String,
    pub icon: Icon,
    pub origin: Pos2,
}

pub struct Row {
    pub id: u64,
    pub rect: Rect,
}

pub struct TreeArea<'a> {
    pub list: Rect,
    pub header: Rect,
    pub rows: &'a [Row],
}

struct Gesture {
    tab: u64,
    source: Source,
    position: Pos2,
    active: bool,
    elapsed: f32,
    opacity: f32,
    target: Option<Drop>,
    valid: bool,
    edge_time: f32,
}

struct Landing {
    tab: u64,
    source: Source,
    position: Pos2,
    accepted: bool,
    elapsed: f32,
    opacity: f32,
}

#[derive(Default)]
pub struct TreeDrag {
    gesture: Option<Gesture>,
    landing: Option<Landing>,
}

#[derive(Default)]
pub struct Update {
    pub drop: Option<(u64, Drop)>,
    pub suppress_click: bool,
    pub scroll: f32,
}

impl TreeDrag {
    pub fn dragging(&self) -> bool {
        self.gesture.as_ref().is_some_and(|gesture| gesture.active)
    }

    pub fn clear(&mut self) {
        self.gesture = None;
        self.landing = None;
    }

    pub fn report_drop(&mut self, accepted: bool) {
        if let Some(landing) = &mut self.landing {
            landing.accepted = accepted;
        }
    }

    pub fn update(
        &mut self,
        ui: &Ui,
        tab: &Tab,
        area: &TreeArea<'_>,
        source: Option<Source>,
        enabled: bool,
    ) -> Update {
        let (cursor, focused, escape, down, released, dt) = ui.input(|input| {
            (
                input.pointer.interact_pos(),
                input.focused,
                input.key_pressed(Key::Escape),
                input.pointer.primary_down(),
                input.pointer.button_released(egui::PointerButton::Primary),
                input.stable_dt.min(0.05),
            )
        });
        let allowed = enabled && focused && !escape;
        if let Some(source) = source.filter(|_| allowed) {
            self.landing = None;
            self.gesture = Some(Gesture {
                tab: tab.id,
                position: source.origin,
                source,
                active: false,
                elapsed: 0.,
                opacity: 0.,
                target: None,
                valid: false,
                edge_time: 0.,
            });
        }
        let Some(gesture) = &mut self.gesture else {
            return Update::default();
        };
        let allowed = allowed && gesture.tab == tab.id;
        if allowed && cursor.is_some_and(|point| point.distance(gesture.source.origin) >= THRESHOLD)
        {
            if !gesture.active {
                ui.ctx().memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
            }
            gesture.active = true;
        }

        let mut result = Update {
            suppress_click: gesture.active,
            ..Update::default()
        };
        if allowed && gesture.active {
            gesture.elapsed += dt;
            let position = cursor.filter(|&position| {
                ui.ctx()
                    .layer_id_at(position)
                    .is_none_or(|layer| layer == ui.layer_id())
            });
            let target = position.and_then(|point| drop_at(area, point, gesture.target));
            if gesture.target != target {
                gesture.target = target;
                gesture.valid = target
                    .is_some_and(|target| tree_order::can_place(tab, gesture.source.id, target));
            }
            let appear = 1. - (1. - (gesture.elapsed / 0.1).min(1.)).powi(3);
            let opacity = if gesture.valid { 1. } else { 0.57 };
            gesture.opacity += (opacity * appear - gesture.opacity) * (dt * 30.).min(1.);
            if let Some(point) = cursor {
                gesture.position = card_rect(ui, point + vec2(12., 10.)).min;
            }
            if released
                && gesture.valid
                && let Some(target) = gesture.target
            {
                result.drop = Some((gesture.source.id, target));
            }
            if down && let Some(point) = position.filter(|&point| area.list.contains(point)) {
                let edge = (28.0_f32.min(area.list.height() * 0.5)).max(1.);
                let up = (1. - (point.y - area.list.top()) / edge).max(0.);
                let down = (1. - (area.list.bottom() - point.y) / edge).max(0.);
                let velocity = down - up;
                gesture.edge_time = if velocity == 0. {
                    0.
                } else {
                    gesture.edge_time + dt
                };
                if gesture.edge_time >= 0.15 {
                    result.scroll = velocity * 420. * dt;
                }
            } else {
                gesture.edge_time = 0.;
            }
        }

        if !allowed || released || !down {
            let gesture = self.gesture.take().expect("active tree gesture");
            if gesture.active && gesture.tab == tab.id && focused {
                self.landing = Some(Landing {
                    tab: gesture.tab,
                    source: gesture.source,
                    position: gesture.position,
                    elapsed: 0.,
                    accepted: false,
                    opacity: gesture.opacity,
                });
            }
        } else if gesture.active {
            ui.ctx().request_repaint();
            ui.ctx().set_cursor_icon(if gesture.valid {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::NoDrop
            });
        }
        result
    }

    pub fn paint(&mut self, ui: &Ui, tab: u64, area: &TreeArea<'_>) {
        let locate = |id| {
            area.rows
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.rect)
        };
        if let Some(gesture) = self
            .gesture
            .as_ref()
            .filter(|gesture| gesture.active && gesture.tab == tab)
        {
            let appear = (gesture.elapsed / 0.1).min(1.);
            let clipped = ui.painter_at(area.list);
            if let Some(source) = locate(gesture.source.id) {
                clipped.rect_filled(source, 5., PANEL.gamma_multiply(0.5 * appear));
            }
            indicator(
                &ui.painter_at(area.header),
                area.header,
                Drop::Root,
                if gesture.valid && gesture.target == Some(Drop::Root) {
                    appear
                } else {
                    appear * 0.27
                },
            );
            if gesture.valid
                && let Some(drop @ (Drop::Inside(id) | Drop::Before(id) | Drop::After(id))) =
                    gesture.target
                && let Some(rect) = locate(id)
            {
                indicator(&clipped, rect, drop, appear);
            }
            paint_card(ui, gesture.position, &gesture.source, gesture.opacity);
        }

        if let Some(landing) = &mut self.landing {
            if landing.tab != tab || landing.elapsed >= 0.34 {
                self.landing = None;
                return;
            }
            ui.ctx().request_repaint();
            let rect = locate(landing.source.id);
            let duration = if landing.accepted { 0.15 } else { 0.17 };
            let t = (landing.elapsed / duration).min(1.);
            let target = rect.map_or(landing.source.origin, |rect| rect.left_top() + vec2(8., 0.));
            if t < 1. {
                let eased = 1. - (1. - t).powi(3);
                paint_card(
                    ui,
                    landing.position.lerp(target, eased),
                    &landing.source,
                    landing.opacity * (1. - t),
                );
            }
            if landing.accepted
                && let Some(rect) = rect
            {
                let glow = (1. - landing.elapsed / 0.34).max(0.).powi(2);
                indicator(
                    &ui.painter_at(area.list),
                    rect,
                    Drop::Inside(landing.source.id),
                    glow * 0.65,
                );
            }
            landing.elapsed += ui.input(|input| input.stable_dt.min(0.05));
        }
    }
}

fn drop_at(area: &TreeArea<'_>, cursor: Pos2, last: Option<Drop>) -> Option<Drop> {
    if area.header.contains(cursor) {
        return Some(Drop::Root);
    }
    if !area.list.contains(cursor) {
        return None;
    }
    let row = area
        .rows
        .iter()
        .find(|row| row.rect.expand2(vec2(0., 1.)).contains(cursor))?;
    let quarter = row.rect.height() * 0.25;
    let hysteresis = row.rect.height() * 0.11;
    let (before, after) = match last {
        Some(Drop::Before(id)) if id == row.id => (-quarter + hysteresis, quarter),
        Some(Drop::After(id)) if id == row.id => (-quarter, quarter - hysteresis),
        Some(Drop::Inside(id)) if id == row.id => (-quarter - hysteresis, quarter + hysteresis),
        _ => (-quarter, quarter),
    };
    let y = cursor.y - row.rect.center().y;
    Some(if y < before {
        Drop::Before(row.id)
    } else if y > after {
        Drop::After(row.id)
    } else {
        Drop::Inside(row.id)
    })
}

fn indicator(painter: &egui::Painter, rect: Rect, drop: Drop, opacity: f32) {
    if matches!(drop, Drop::Before(_) | Drop::After(_)) {
        let y = if matches!(drop, Drop::Before(_)) {
            rect.top() + 1.
        } else {
            rect.bottom() - 1.
        };
        painter.line_segment(
            [pos2(rect.left() + 3., y), pos2(rect.right() - 3., y)],
            Stroke::new(2.0_f32, FOCUS.gamma_multiply(opacity)),
        );
    } else {
        painter.rect(
            rect.shrink(1.),
            4.,
            FOCUS.gamma_multiply(opacity * 0.15),
            Stroke::new(1.0_f32, FOCUS.gamma_multiply(opacity)),
            StrokeKind::Inside,
        );
    }
}

fn card_rect(ui: &Ui, point: Pos2) -> Rect {
    let viewport = ui.ctx().content_rect().shrink(4.);
    let max = (viewport.max - CARD_SIZE).max(viewport.min);
    Rect::from_min_size(point.clamp(viewport.min, max), CARD_SIZE)
}

fn paint_card(ui: &Ui, point: Pos2, source: &Source, opacity: f32) {
    let rect = card_rect(ui, point);
    let painter = ui.ctx().layer_painter(LayerId::new(
        Order::Foreground,
        egui::Id::unique("tree_drag_card"),
    ));
    painter.rect_filled(
        rect.translate(vec2(0., 3.)),
        7.,
        Color32::BLACK.gamma_multiply(0.48 * opacity),
    );
    painter.rect(
        rect,
        7.,
        PANEL.gamma_multiply(0.95 * opacity),
        Stroke::new(1.0_f32, FOCUS.gamma_multiply(0.72 * opacity)),
        StrokeKind::Inside,
    );
    if let Ok(egui::load::TexturePoll::Ready { texture }) =
        theme::image(source.icon, FOCUS).load_for_size(ui.ctx(), vec2(14., 14.))
    {
        painter.image(
            texture.id,
            Rect::from_center_size(rect.left_center() + vec2(16., 0.), vec2(14., 14.)),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            FOCUS.gamma_multiply(opacity),
        );
    }
    let tint = TEXT.gamma_multiply(opacity);
    let mut job = egui::text::LayoutJob::simple(
        source.name.clone(),
        FontId::proportional(12.),
        tint,
        rect.width() - 38.,
    );
    job.wrap.max_rows = 1;
    let label = painter.layout_job(job);
    let y = rect.center().y - label.size().y * 0.5;
    painter
        .with_clip_rect(rect)
        .galley(pos2(rect.left() + 29., y), label, tint);
}
