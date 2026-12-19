//! Animation state lives with the view. Undo/redo, file reload and pointer
//! edits all produce the same transitions without touching document data.
use super::*;
use astrae_dialogue::Choice;

const ROW_TIME: f64 = 0.28;
const CLOSE_TIME: f64 = 0.22;
const REORDER_TIME: f64 = 0.18;
const NODE_TIME: f64 = 0.38;
const REMOVE_TIME: f64 = 0.52;
const LINK_TIME: f64 = 0.58;

fn phase(now: f64, start: f64, duration: f64) -> f32 {
    ((now - start) / duration).clamp(0., 1.) as f32
}
fn ease(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

#[derive(Clone)]
pub(super) struct Row {
    pub token: u64,
    pub choice: Choice,
    pub index: Option<usize>,
    pub y: f32,
    pub amount: f32,
    start: f64,
    from: f32,
    offset: f32,
    goal: f32,
    moved: f64,
}
impl Row {
    fn shift(&self, now: f64) -> f32 {
        self.offset + (self.goal - self.offset) * ease(phase(now, self.moved, REORDER_TIME))
    }
    fn slide(&mut self, goal: f32, now: f64) {
        if self.goal != goal {
            self.offset = self.shift(now);
            self.goal = goal;
            self.moved = now;
        }
    }
    fn progress(&self, time: f64) -> f32 {
        let open = self.index.is_some();
        let delta = phase(time, self.start, if open { ROW_TIME } else { CLOSE_TIME });
        self.from + (f32::from(open) - self.from) * ease(delta)
    }
}
#[derive(Clone)]
pub(super) struct Card {
    pub world: Rect,
    pub rect: Rect,
    pub z: f32,
    pub rows: Vec<Row>,
    birth: f64,
    accent: Color32,
}

impl Card {
    pub fn pt(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + vec2(x, y) * self.z
    }
    pub fn area(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.pt(x, y), vec2(w, h) * self.z)
    }
    pub fn input(&self) -> Pos2 {
        self.pt(1., 23.)
    }
    pub fn output_y(&self, n: &DialogueNode, i: usize) -> f32 {
        if i == OTHERWISE {
            return if n.kind == NodeKind::Jump { 133. } else { 273. };
        }
        if n.kind == NodeKind::Start {
            return if i == 0 {
                96.
            } else {
                189. + 56. * (i - 1) as f32
            };
        }
        if n.has_direct_output() {
            return self.world.height() - 29.;
        }
        self.row(i).map_or(325. + i as f32 * 56., |row| row.y)
    }
    pub fn row(&self, i: usize) -> Option<&Row> {
        self.rows.iter().find(|r| r.index == Some(i))
    }
    pub fn output(&self, n: &DialogueNode, i: usize) -> Pos2 {
        self.pt(359., self.output_y(n, i))
    }
    fn sync(&mut self, n: &DialogueNode, now: f64, initial: bool, serial: &mut u64) {
        if n.kind != NodeKind::Line {
            self.rows.clear();
            return;
        }
        let choices = n.answers();
        self.rows
            .retain(|r| r.index.is_some() || r.progress(now) > 0.001);
        if self
            .rows
            .iter()
            .filter(|r| r.index.is_some())
            .map(|r| &r.choice)
            .ne(choices.iter())
        {
            let reorder = self.rows.len() == choices.len();
            // Match whole choices first so that a reorder never moves a condition
            // or an outgoing wire to another reply. A text edit keeps its slot.
            let mut old = std::mem::take(&mut self.rows);
            let mut matched = vec![None; choices.len()];
            for (i, choice) in choices.iter().enumerate() {
                if let Some(at) = old.iter().position(|row| row.choice == *choice) {
                    matched[i] = Some(old.remove(at));
                }
            }
            for (i, (choice, found)) in choices.iter().zip(matched).enumerate() {
                let row = found.or_else(|| {
                    old.iter()
                        .position(|r| r.index == Some(i))
                        .map(|j| old.remove(j))
                });
                let mut row = if let Some(mut row) = row {
                    if row.index.is_none() {
                        row.start = now;
                        row.from = row.amount;
                    } else if let Some(before) = row.index
                        && before != i
                        && reorder
                    {
                        row.offset = row.y - (325. + 56. * i as f32);
                        row.goal = 0.;
                        row.moved = now;
                    }
                    row.choice.clone_from(choice);
                    row
                } else {
                    *serial += 1;
                    Row {
                        token: *serial,
                        choice: choice.clone(),
                        index: Some(i),
                        y: 0.,
                        amount: f32::from(initial),
                        from: f32::from(initial),
                        start: now,
                        offset: 0.,
                        goal: 0.,
                        moved: now,
                    }
                };
                row.index = Some(i);
                self.rows.push(row);
            }
            for mut row in old {
                if let Some(i) = row.index.take() {
                    row.start = now;
                    row.from = row.amount;
                    row.offset = 0.;
                    row.goal = 0.;
                    self.rows.insert(i.min(self.rows.len()), row);
                } else if row.progress(now) > 0.001 {
                    let index = self.rows.partition_point(|item| item.y < row.y);
                    self.rows.insert(index, row);
                }
            }
        }
        let mut top = 297.;
        for row in &mut self.rows {
            row.amount = row.progress(now);
            let offset = row.shift(now);
            row.y = top + row.amount * 28. + offset;
            top += 56. * row.amount;
        }
    }
}

type Edge = (u32, u64, u32);
#[derive(Clone, Copy)]
struct Curve {
    a: Pos2,
    b: Pos2,
    start: f64,
}
#[derive(Clone)]
enum Ghost {
    Card(u32, Rect, Color32),
    Wire(Edge, Curve),
}

/// Visual order during a pointer drag. The actual document (including its
/// conditions and connections) is only changed once, on a valid drop.
#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub node: u32,
    pub from: usize,
    pub token: u64,
    pub grab: f32,
    pub to: usize,
    pub indicator: f32,
}

#[derive(Clone, Default)]
pub(super) struct Motion {
    pub cards: HashMap<u32, Card>,
    curves: HashMap<Edge, Curve>,
    ghosts: Vec<(f64, Ghost)>,
    serial: u64,
    spacing: f32,
    pub drag: Option<Drag>,
}
impl Motion {
    // Earlier .dialog files sometimes use the old ~320 point column pitch.
    // Freeze the view transform for a tab so dragging a node never shifts the
    // other cards or rewrites authored coordinates, including on undo.
    pub fn spacing(&mut self, doc: &Dialogue) -> f32 {
        if self.spacing == 0. {
            self.spacing = 1.;
            for node in &doc.nodes {
                for (_, target) in node.output_targets() {
                    if let Some(end) = doc.node(target) {
                        let pitch = (end.position[0] - node.position[0]).abs();
                        if (280.0..380.0).contains(&pitch) {
                            self.spacing = self.spacing.max((420. / pitch).min(1.35));
                        }
                    }
                }
            }
        }
        self.spacing
    }
    fn edge(&self, node: &DialogueNode, i: usize, to: u32) -> Edge {
        let key = self.cards[&node.id]
            .row(i)
            .map_or(i as u64, |row| row.token);
        (node.id, key, to)
    }
    pub fn sync(&mut self, doc: &Dialogue, origin: Pos2, zoom: f32, now: f64) {
        let opening = self.cards.is_empty();
        let mut births = 0;
        let mut live = HashSet::with_capacity(doc.nodes.len());
        for n in &doc.nodes {
            live.insert(n.id);
            let new = !self.cards.contains_key(&n.id);
            let card = self.cards.entry(n.id).or_insert_with(|| {
                births += 1;
                Card {
                    world: Rect::NOTHING,
                    rect: Rect::NOTHING,
                    z: zoom,
                    rows: vec![],
                    birth: if births <= 24 { now } else { now - NODE_TIME },
                    accent: color(n.kind),
                }
            });
            card.sync(n, now, new, &mut self.serial);
            let mut size = vec2(WIDTH, card_height(n));
            if n.kind == NodeKind::Line {
                size.y = 352. + card.rows.iter().map(|r| r.amount).sum::<f32>() * 56.;
            }
            let t = phase(now, card.birth, NODE_TIME);
            card.z =
                zoom * (1. - 0.025 * (1. - t).powi(2) * (t * std::f32::consts::PI * 1.6).cos());
            card.world =
                Rect::from_min_size(pos2(n.position[0] * self.spacing, n.position[1]), size);
            card.rect = Rect::from_center_size(
                origin + card.world.center().to_vec2() * zoom,
                size * card.z,
            );
        }
        self.cards.retain(|id, c| {
            if live.contains(id) {
                return true;
            }
            if self.ghosts.len() < 48 {
                self.ghosts.push((now, Ghost::Card(*id, c.world, c.accent)));
            }
            false
        });
        let mut old = std::mem::take(&mut self.curves);
        let mut current = HashMap::with_capacity(old.len());
        let mut arrivals = 0;
        for node in &doc.nodes {
            let card = &self.cards[&node.id];
            for (i, to) in node.output_targets() {
                let Some(dest) = self.cards.get(&to) else {
                    continue;
                };
                let key = self.edge(node, i, to);
                let start = old.remove(&key).map_or_else(
                    || {
                        arrivals += 1;
                        if arrivals > 128 || (opening && doc.nodes.len() >= 12) {
                            now - LINK_TIME
                        } else {
                            now
                        }
                    },
                    |c| c.start,
                );
                let a = card.world.min + vec2(359., card.output_y(node, i));
                let b = dest.world.min + vec2(1., 23.);
                current.insert(key, Curve { a, b, start });
            }
        }
        for (key, c) in old
            .into_iter()
            .take(48usize.saturating_sub(self.ghosts.len()))
        {
            self.ghosts.push((now, Ghost::Wire(key, c)));
        }
        self.curves = current;
        self.ghosts.retain(|(born, g)| match g {
            Ghost::Card(id, ..) => !self.cards.contains_key(id) && now - born < REMOVE_TIME,
            Ghost::Wire(key, _) => !self.curves.contains_key(key) && now - born < LINK_TIME,
        });
    }
    pub fn reorder(&mut self, ui: &Ui, now: f64) -> Option<Change> {
        let drag = self.drag.as_mut()?;
        let Some(card) = self
            .cards
            .get_mut(&drag.node)
            .filter(|c| c.row(drag.from).is_some_and(|r| r.token == drag.token))
        else {
            self.drag = None;
            return None;
        };
        let (cancel, release, pointer) = ui.input(|i| {
            (
                !i.focused
                    || i.key_pressed(egui::Key::Escape)
                    || !ui.is_enabled()
                    || i.pointer.secondary_down(),
                !i.pointer.primary_down(),
                i.pointer.latest_pos(),
            )
        });
        if cancel || pointer.is_none() {
            for row in &mut card.rows {
                row.slide(0., now);
            }
            self.drag = None;
            return None;
        }
        let cursor = pointer.unwrap();
        let local = (cursor - card.rect.min) / card.z;
        let h = card.row(drag.from)?.amount * 56.;
        let total = card.world.height() - 352.;
        let center =
            (local.y - drag.grab).clamp(297. + 0.5 * h, 297. + (total - h * 0.5).max(h * 0.5));
        let mut top = 297.;
        let mut to = 0;
        for row in &card.rows {
            let middle = top + 28. * row.amount;
            if let Some(index) = row.index
                && index != drag.from
                && center > middle + if index < drag.from { h * 0.5 } else { -h * 0.5 }
            {
                to += 1;
            }
            top += row.amount * 56.;
        }
        drag.to = to;
        let mut from_top = 297.;
        let mut delta = 0.;
        for row in &mut card.rows {
            let row_height = 56. * row.amount;
            if let Some(i) = row.index {
                let shift = if i > drag.from && i <= to {
                    delta += row_height;
                    -h
                } else if i >= to && i < drag.from {
                    delta -= row_height;
                    h
                } else {
                    0.
                };
                if i == drag.from {
                    from_top = row.y - row.shift(now) - h * 0.5;
                    row.offset = center - from_top - h * 0.5;
                    row.goal = row.offset;
                    row.y = center;
                } else {
                    row.slide(shift, now);
                }
            }
        }
        drag.indicator = from_top + delta;
        if release {
            let commit = drag.from != to
                && ui.clip_rect().contains(cursor)
                && (-40.0..=WIDTH + 40.).contains(&local.x);
            let action = commit.then_some(Change::Reorder(drag.node, drag.from, to));
            for row in &mut card.rows {
                row.slide(0., now);
            }
            self.drag = None;
            return action;
        }
        None
    }

    pub fn arrival(&self, node: &DialogueNode, i: usize, to: u32, now: f64) -> Option<f32> {
        let c = self.curves.get(&self.edge(node, i, to))?;
        let t = phase(now, c.start, LINK_TIME);
        (t < 1.).then_some(t)
    }
    pub fn draw_effects(&self, ui: &Ui, origin: Pos2, zoom: f32, now: f64) {
        if !self.ghosts.is_empty()
            || self.curves.values().any(|c| now - c.start < LINK_TIME)
            || self.cards.values().any(|c| {
                now - c.birth < NODE_TIME
                    || c.rows
                        .iter()
                        .any(|r| now - r.start < ROW_TIME || now - r.moved < REORDER_TIME)
            })
        {
            ui.ctx().request_repaint();
        }
        let p = ui.painter();
        let view = |pos: Pos2| origin + pos.to_vec2() * zoom;
        for card in self.cards.values() {
            let t = phase(now, card.birth, NODE_TIME);
            if t < 1. {
                fx::card(
                    p,
                    Rect::from_min_size(view(card.world.min), card.world.size() * zoom),
                    card.accent,
                    zoom,
                    t,
                    false,
                );
            }
        }
        for (at, ghost) in &self.ghosts {
            match ghost {
                Ghost::Card(_, rect, tint) => fx::card(
                    p,
                    Rect::from_min_size(view(rect.min), rect.size() * zoom),
                    *tint,
                    zoom,
                    phase(now, *at, REMOVE_TIME),
                    true,
                ),
                Ghost::Wire(_, c) => fx::connection(
                    p,
                    view(c.a),
                    view(c.b),
                    zoom,
                    fx::Wire::Break(phase(now, *at, LINK_TIME)),
                ),
            }
        }
    }
}
