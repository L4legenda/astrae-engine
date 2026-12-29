//! Inline node editor. All hit testing, socket placement, and rendering use
//! the same animated card geometry, in logical screen points.
mod cards;
mod condition;
mod motion;
mod navigator;
use super::*;
use crate::{
    editor::narrative::{card_height, text::Session},
    effects::{self, narrative as fx},
    theme,
};
use astrae_dialogue::{Dialogue, DialogueNode, OTHERWISE};
use egui::{Align2, Id, PointerButton, Pos2, Sense, StrokeKind, Vec2, pos2, vec2};
use motion::{Card, Motion};
pub(super) use navigator::navigate;
use std::collections::{HashMap, HashSet};

const WIDTH: f32 = 360.;
const MIN_GRID_ZOOM: f32 = 0.30;
pub(super) fn symbol(kind: NodeKind) -> Icon {
    match kind {
        NodeKind::Start => Icon::Play,
        NodeKind::Line => Icon::Message,
        NodeKind::End => Icon::Flag,
        NodeKind::Jump => Icon::OpenInTab,
    }
}
fn color(kind: NodeKind) -> Color32 {
    match kind {
        NodeKind::Start => OK,
        NodeKind::Line => FOCUS,
        NodeKind::End => BLUE,
        NodeKind::Jump => Color32::from_rgb(186, 158, 245),
    }
}
pub(super) fn issues(
    doc: &Dialogue,
    catalog: &astrae_dialogue::conditions::Catalog,
) -> Vec<astrae_dialogue::NodeWarning> {
    let mut result = doc.node_warnings();
    for n in &doc.nodes {
        for (answer, condition) in std::iter::once((None, &n.condition)).chain(
            n.answers()
                .iter()
                .enumerate()
                .map(|(i, c)| (Some(i), &c.condition)),
        ) {
            if condition
                .rules
                .iter()
                .any(|r| !condition::compatible(r, catalog))
            {
                let message = match answer {
                    Some(i) => format!("заново выберите переменную для ответа {}", i + 1),
                    None => "заново выберите переменную в условии".to_owned(),
                };
                result.push(astrae_dialogue::NodeWarning {
                    node: n.id,
                    kind: n.kind,
                    answer,
                    message,
                });
            }
        }
    }
    result
}
fn ports(n: &DialogueNode) -> impl Iterator<Item = usize> {
    (0..n.choices.len().max(usize::from(n.output_exists(0))))
        .chain(n.has_otherwise().then_some(OTHERWISE))
}
fn fit(d: &Dialogue, size: Vec2, pitch: f32) -> (f32, Vec2) {
    let bounds = d
        .nodes
        .iter()
        .map(|n| {
            Rect::from_min_size(
                pos2(n.position[0] * pitch, n.position[1]),
                vec2(WIDTH, card_height(n)),
            )
        })
        .fold(Rect::NOTHING, Rect::union);
    let extent = bounds.size().max(Vec2::splat(1.));
    let padded = ((size - (size * 0.25).min(vec2(64., 100.))) / extent).min_elem();
    // Reduce padding on small canvases, but always keep the entire graph in view.
    let exact = ((size - Vec2::splat(16.)).max(Vec2::splat(1.)) / extent).min_elem();
    let z = padded.clamp(0.30, 1.2).min(exact);
    (z, size * 0.5 - bounds.center().to_vec2() * z)
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Port {
    Input(u32),
    Output(u32, usize),
}
enum Change {
    Link(u32, usize, Option<u32>),
    Move(u32, Vec2, bool),
    Add(NodeKind, Option<[f32; 2]>, Option<String>),
    Follow(u32, usize),
    Focus(u32),
    Delete(u32),
    Answer(u32),
    Remove(u32, usize),
    Reorder(u32, usize, usize),
    Speaker(u32, Option<String>),
    Title(String),
    Text(u32, crate::editor::narrative::text::Draft),
    Choice(u32, usize, String),
    Edit(u32),
    Menu(Popup),
    Open(PathBuf),
}

fn apply(ui: &Ui, tab: &mut StoryTab, action: Change) -> Option<PathBuf> {
    let Content::Dialogue(d) = &tab.content else {
        return None;
    };
    match action {
        Change::Open(path) => return Some(path),
        Change::Menu(popup) => {
            tab.popup = Some(popup);
            if let Popup::Condition(id, _) | Popup::Speaker(id) | Popup::Dialogue(id) = popup {
                tab.selected = id;
            }
        }
        Change::Edit(id) => {
            tab.graph.text_edit = d.node(id).map(Session::new);
            tab.selected = id;
        }
        Change::Focus(id) => {
            tab.graph.link = None;
            tab.graph.focus_node = Some((id, None));
        }
        Change::Follow(id, port) => {
            let node = d.node(id)?;
            if let Some(target) = node.output_target(port) {
                tab.graph.link = None;
                tab.graph.focus_node = Some((target, None));
            } else if node.output_exists(port)
                && !node.output_connected(port)
                && d.nodes.len() < 2000
            {
                tab.graph.link = Some((id, port));
                tab.add(NodeKind::Line, None);
            }
        }
        Change::Delete(id) => {
            tab.selected = id;
            tab.delete_node();
        }
        Change::Add(kind, pos, path) => {
            if d.nodes.len() >= 2000 {
                return None;
            }
            tab.add(kind, pos);
            if let Some(path) = path
                && let Content::Dialogue(doc) = &mut tab.content
                && let Some(n) = doc.node_mut(tab.selected)
            {
                n.dialogue = Some(path);
            }
        }
        Change::Link(from, i, to) => {
            if d.node(from)
                .is_none_or(|n| !n.output_exists(i) || n.output_target(i) == to)
                || to.is_some_and(|target| d.node(target).is_none_or(|n| n.kind == NodeKind::Start))
            {
                return None;
            }
            tab.checkpoint();
            if let Content::Dialogue(doc) = &mut tab.content {
                doc.node_mut(from)?.set_output(i, to);
            }
            tab.graph.link = None;
            tab.popup = None;
        }
        Change::Title(title) => {
            tab.edit(ui.ctx());
            if let Content::Dialogue(doc) = &mut tab.content {
                doc.title = title;
            }
        }
        Change::Move(id, delta, first) => {
            if first {
                tab.checkpoint();
            }
            tab.graph.fitted_size = None;
            if let Content::Dialogue(doc) = &mut tab.content {
                let n = doc.node_mut(id)?;
                n.position = (Vec2::from(n.position) + delta)
                    .clamp(Vec2::splat(-999000.), Vec2::splat(999000.))
                    .into();
            }
        }
        edit => {
            let (id, typing) = match &edit {
                Change::Text(id, _) | Change::Choice(id, ..) => (*id, true),
                Change::Answer(id)
                | Change::Remove(id, _)
                | Change::Reorder(id, ..)
                | Change::Speaker(id, _) => (*id, false),
                _ => unreachable!(),
            };
            if typing {
                tab.edit(ui.ctx());
            } else {
                tab.checkpoint();
                tab.graph.link = None;
            }
            tab.selected = id;
            let Content::Dialogue(doc) = &mut tab.content else {
                return None;
            };
            let n = doc.node_mut(id)?;
            match edit {
                Change::Text(_, next) => {
                    n.text = next.text;
                    n.text_spans = next.spans;
                }
                Change::Choice(_, i, value) => {
                    n.choices.get_mut(i)?.text = value;
                }
                Change::Answer(_) => n.add_answer(),
                Change::Remove(_, i) if i < n.answers().len() => n.remove_answer(i),
                Change::Reorder(_, from, to)
                    if from < n.answers().len() && to < n.answers().len() =>
                {
                    n.move_answer(from, to);
                }
                Change::Speaker(_, path) => {
                    n.speaker = path;
                    n.portrait = 0;
                }
                _ => {}
            }
        }
    }
    ui.ctx().request_repaint();
    None
}

#[derive(Default)]
struct Trace {
    hovered: Option<Port>,
    highlighted: HashSet<Port>,
    nodes: HashSet<u32>,
    inputs: HashSet<u32>,
    drop: Option<u32>,
}

fn hit_rect(center: Pos2, z: f32) -> Rect {
    // Keep small sockets easy to grab without covering adjacent controls.
    let minimum = (40. * z).min(14.);
    Rect::from_center_size(center, (vec2(28., 36.) * z).max(Vec2::splat(minimum)))
}

pub(super) fn show(ui: &mut Ui, tab: &mut StoryTab, assets: &mut Assets) -> Option<PathBuf> {
    let Content::Dialogue(d) = &tab.content else {
        return None;
    };
    let (rect, bg) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    crate::mcp::inspect::response(ui, "graph.canvas", "canvas", &bg);
    if !rect.is_positive() {
        return None;
    }
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    let now = ui.input(|i| i.time);
    let pointer = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|_| ui.is_enabled() && ui.rect_contains_pointer(rect));
    let mut actions = Vec::new();
    let key = ui.scope_id().with(("graph-motion", tab.id));
    let mut motion =
        ui.data_mut(|data| std::mem::take(data.get_temp_mut_or_default::<Motion>(key)));
    let pitch = motion.spacing(d);
    // Keep the surviving nodes still while a card dissolves or a row
    // unfolds. A new card outside the viewport must remain discoverable.
    let reveal = !motion.cards.is_empty()
        && !motion.cards.contains_key(&tab.selected)
        && d.node(tab.selected).is_some_and(|node| {
            let at = vec2(node.position[0] * pitch, node.position[1]);
            let card = Rect::from_min_size(
                rect.min + tab.graph.pan + at * tab.graph.zoom,
                vec2(WIDTH, card_height(node)) * tab.graph.zoom,
            );
            !rect.shrink(16.).contains_rect(card)
        });
    let target = tab.graph.focus_node.take().or_else(|| {
        // Focus a newly added card if fitting the graph would make it too small to type in.
        (reveal && fit(d, rect.size(), pitch).0 * WIDTH < 230.).then_some((tab.selected, None))
    });
    if let Some((id, answer)) = target
        && let Some(node) = d.node(id)
    {
        tab.selected = node.id;
        tab.graph.fitted_size = None;
        tab.graph.zoom = tab
            .graph
            .zoom
            .max(1.)
            .min(((rect.width() - 36.) / WIDTH).max(0.35));
        let size = vec2(WIDTH, card_height(node));
        let at = vec2(node.position[0] * pitch, node.position[1]);
        let offset = (rect.size() - size * tab.graph.zoom) * 0.5;
        let mut top = offset.y.max(16.);
        if let Some(i) = answer
            && let Some(card) = motion.cards.get(&id)
        {
            let y = card.output_y(node, i) * tab.graph.zoom;
            if top + y > rect.height() - 32. {
                top = (rect.height() * 0.5 - y).max(rect.height() - size.y * tab.graph.zoom - 16.);
            }
        }
        tab.graph.pan = vec2(offset.x, top) - at * tab.graph.zoom;
    } else if reveal
        || tab
            .graph
            .fitted_size
            .is_some_and(|previous| previous != rect.size())
    {
        (tab.graph.zoom, tab.graph.pan) = fit(d, rect.size(), pitch);
        tab.graph.fitted_size = Some(rect.size());
    }
    let moving = bg.dragged()
        || (pointer.is_some()
            && ui.input(|i| i.pointer.middle_down() || i.pointer.secondary_down())
            && motion.drag.is_none());
    if moving {
        tab.graph.fitted_size = None;
        tab.graph.pan += ui.input(|i| i.pointer.delta());
    }
    let z = tab.graph.zoom;
    let origin = rect.min + tab.graph.pan;
    let position = |p: Pos2| <[f32; 2]>::from((p - origin) / vec2(z * pitch, z));
    widgets::gradient(ui, rect, 0., theme::WELL_STOPS);
    effects::paint_stars(ui.painter(), rect, now as f32, effects::StarPanel::Space);
    let grid_zoom = z * (MIN_GRID_ZOOM / z).log2().ceil().max(0.).exp2();
    fx::canvas(ui.painter(), rect, tab.graph.pan, grid_zoom, now as f32);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
    if bg.clicked() {
        tab.graph.link = None;
    }
    if bg.secondary_clicked() {
        ui.data_mut(|m| m.insert_temp(bg.id, pointer.unwrap_or(rect.center())));
    }
    bg.context_menu(|ui| {
        let pos = ui
            .data(|m| m.get_temp::<Pos2>(bg.id))
            .unwrap_or(rect.center());
        for (kind, label) in ADD {
            if widgets::action(ui, label, false).clicked() {
                actions.push(Change::Add(kind, Some(position(pos)), None));
                ui.close();
            }
        }
    });
    if let Some(file) = bg.dnd_release_payload::<PathBuf>()
        && files::is_dialogue(&file)
    {
        actions.push(Change::Add(
            NodeKind::Jump,
            pointer.map(position),
            Some(portable(&file)),
        ));
    }
    motion.sync(d, origin, z, now);
    if crate::mcp::inspect::recording() {
        for node in &d.nodes {
            let card = &motion.cards[&node.id];
            if node.kind != NodeKind::Start {
                crate::mcp::inspect::target(
                    ui,
                    format_args!("graph.{}.in", node.id),
                    "port",
                    hit_rect(card.input(), card.z),
                );
            }
            for i in ports(node) {
                let rect = hit_rect(card.output(node, i), card.z);
                if i == OTHERWISE {
                    crate::mcp::inspect::target(
                        ui,
                        format_args!("graph.{}.otherwise", node.id),
                        "port",
                        rect,
                    );
                } else {
                    crate::mcp::inspect::target(
                        ui,
                        format_args!("graph.{}.out.{i}", node.id),
                        "port",
                        rect,
                    );
                }
            }
        }
    }
    if let Some(change) = motion.reorder(ui, now) {
        actions.push(change);
    }
    let mut trace = Trace::default();
    let mut order: Vec<_> = d.nodes.iter().collect();
    if let Some(i) = order.iter().position(|n| n.id == tab.selected) {
        let last = order.remove(i);
        order.push(last);
    }
    if let Some(p) = pointer {
        for n in order.iter().rev() {
            let card = &motion.cards[&n.id];
            if n.kind != NodeKind::Start {
                let input = hit_rect(card.input(), card.z).contains(p);
                if input {
                    trace.hovered = Some(Port::Input(n.id));
                }
                if input || card.area(2., 2., 356., 42.).contains(p) {
                    trace.drop = Some(n.id);
                    break;
                }
            }
            if let Some(i) = ports(n).find(|&i| hit_rect(card.output(n, i), card.z).contains(p)) {
                trace.hovered = Some(Port::Output(n.id, i));
                break;
            }
            if card.rect.contains(p) {
                break;
            }
        }
    }
    // A click latches the source and offers actions. A drag only shows the
    // moving wire, never a second trace through the destination's old links.
    let base_id = ui.scope_id();
    let dragged = ui.ctx().dragged_id().or_else(|| ui.ctx().drag_stopped_id());
    let is_drag = |(node, index)| {
        let source = base_id.with(("card", node)).with(("out", index));
        dragged == Some(source)
    };
    let dragging = tab.graph.link.is_some_and(is_drag);
    if tab.graph.link.is_some() {
        trace.hovered = None;
    } else if let Some(drag) = motion.drag {
        trace.hovered = Some(Port::Output(drag.node, drag.from));
        trace.drop = None;
    } else if ui.is_enabled()
        && theme::focus_from_keyboard(ui)
        && let Some(focus) = ui.memory(|m| m.focused())
    {
        for node in &d.nodes {
            let key = ui.scope_id().with(("card", node.id));
            if key.with("in") == focus {
                trace.hovered = Some(Port::Input(node.id));
                break;
            }
            if let Some(i) = ports(node).find(|&i| key.with(("out", i)) == focus) {
                trace.hovered = Some(Port::Output(node.id, i));
                break;
            }
        }
    }
    for n in &d.nodes {
        for (i, target) in n.output_targets() {
            let Some(end) = motion.cards.get(&target) else {
                continue;
            };
            trace.inputs.insert(target);
            let (out, input) = (Port::Output(n.id, i), Port::Input(target));
            let highlighted = trace.hovered == Some(out) || trace.hovered == Some(input);
            if highlighted {
                trace.highlighted.extend([out, input]);
                trace.nodes.insert(if trace.hovered == Some(out) {
                    target
                } else {
                    n.id
                });
            }
            let wire = if !highlighted && let Some(t) = motion.arrival(n, i, target, now) {
                fx::Wire::Arrive(t)
            } else {
                fx::Wire::Normal {
                    selected: n.id == tab.selected,
                    highlighted,
                    replaced: dragging && tab.graph.link == Some((n.id, i)),
                }
            };
            let source = &motion.cards[&n.id];
            fx::connection(
                ui.painter(),
                source.wire_end(source.output(n, i), now),
                end.wire_end(end.input(), now),
                z,
                wire,
            );
        }
    }
    if let Some((from, i)) = tab.graph.link
        && let Some(n) = d.node(from)
        && let Some(p) = pointer
        && dragging
    {
        let dest = trace.drop.map(|id| motion.cards[&id].input()).unwrap_or(p);
        fx::connection(
            ui.painter(),
            motion.cards[&from].output(n, i),
            dest,
            z,
            fx::Wire::Drag {
                time: (now % 100.) as f32,
                valid: trace.drop.is_some(),
            },
        );
    }
    let mut released = false;
    for n in order {
        let card = motion.cards.get_mut(&n.id).unwrap();
        if !rect.intersects(card.rect.expand(28. * z.max(1.))) {
            continue;
        }
        let signal = card.signal(now);
        let clip = ui.clip_rect();
        if let Some(signal) = signal {
            let visible = clip.intersect(signal.aperture());
            if !visible.is_positive() {
                signal.paint(ui.painter());
                continue;
            }
            ui.set_clip_rect(visible);
        }
        let first = (n.kind == NodeKind::Line).then(|| {
            let layer = ui.layer_id();
            ui.ctx()
                .graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0))
        });
        let id = ui.scope_id().with(("card", n.id));
        let mut controls = cards::Controls {
            ui,
            id,
            card,
            assets,
            actions: &mut actions,
            selected: &mut tab.selected,
            drag: &mut motion.drag,
        };
        controls.draw(
            d,
            n,
            trace.nodes.contains(&n.id) || (dragging && trace.drop == Some(n.id)),
        );
        if n.kind != NodeKind::Start {
            let port = Port::Input(n.id);
            let r = ui.interact(
                hit_rect(card.input(), card.z),
                id.with("in"),
                Sense::click(),
            );
            socket(
                ui,
                &trace,
                port,
                card.input(),
                card.z,
                trace.inputs.contains(&n.id),
                dragging && trace.drop == Some(n.id),
            );
            let name = format!("Вход ноды #{}", n.id);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), &name));
            if r.on_hover_text(name).clicked()
                && let Some((from, i)) = tab.graph.link.take()
            {
                actions.push(Change::Link(from, i, Some(n.id)));
            }
        }
        for i in ports(n) {
            let p = card.output(n, i);
            let r = ui.interact(
                hit_rect(p, card.z),
                id.with(("out", i)),
                Sense::click_and_drag(),
            );
            if r.clicked() || r.drag_started_by(PointerButton::Primary) {
                tab.graph.link = Some((n.id, i));
                tab.selected = n.id;
            }
            released |= r.drag_stopped_by(PointerButton::Primary);
            if r.secondary_clicked() {
                actions.push(Change::Link(n.id, i, None));
                tab.graph.link = None;
            }
            let scale = card.row(i).map_or(1., |row| row.amount);
            socket(
                ui,
                &trace,
                Port::Output(n.id, i),
                p,
                card.z * scale,
                n.output_connected(i),
                tab.graph.link == Some((n.id, i)),
            );
            let description = if n.output_connected(i) {
                "Нажмите или потяните к входу ноды · ПКМ — разорвать связь"
            } else {
                "Нажмите для выбора действия или потяните к входу ноды"
            };
            r.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), description)
            });
            r.on_hover_cursor(egui::CursorIcon::Crosshair)
                .on_hover_text(description);
        }
        if let Some(first) = first {
            let keep = signal.is_some()
                || n.id == tab.selected
                || actions
                    .iter()
                    .any(|a| matches!(a, Change::Delete(id) if *id == n.id));
            card.remember(ui, first, keep);
        }
        if let Some(signal) = signal {
            ui.set_clip_rect(clip);
            signal.paint(ui.painter());
        }
    }
    if released
        && let Some((from, i)) = tab.graph.link.take()
        && let Some(target) = trace.drop
    {
        actions.push(Change::Link(from, i, Some(target)));
    }
    if motion.drag.is_some() {
        tab.graph.link = None;
    }
    motion.draw_effects(ui, origin, z, now);
    let mut over_hint = false;
    if let Some((from, i)) = tab.graph.link
        && !is_drag((from, i))
        && let Some(n) = d.node(from)
    {
        over_hint = hint(ui, rect, n, i, &mut tab.graph.link, &mut actions);
    }
    // Nested multiline editors get first use of the wheel.
    if let Some(cursor) = pointer
        && motion.drag.is_none()
        && !dragging
        && !over_hint
    {
        let factor = ui.input(|i| (i.smooth_scroll_delta.y * 0.0024).exp() * i.zoom_delta());
        if factor != 1. {
            tab.zoom_at(cursor - rect.min, z * factor);
            ui.ctx().request_repaint();
        }
    }
    ui.data_mut(|data| data.insert_temp(key, motion));
    let mut open = None;
    for mut change in actions {
        if let Change::Move(_, delta, _) = &mut change {
            delta.x /= pitch;
        }
        open = apply(ui, tab, change).or(open);
    }
    open
}
fn socket(ui: &Ui, trace: &Trace, port: Port, center: Pos2, z: f32, connected: bool, active: bool) {
    let highlighted = active || trace.highlighted.contains(&port);
    let hot = highlighted || trace.hovered == Some(port);
    let color = if highlighted {
        OK
    } else if connected || hot {
        FOCUS
    } else {
        FOCUS.gamma_multiply(0.75)
    };
    let fill = if hot {
        color
    } else if connected {
        FOCUS.gamma_multiply(0.9)
    } else {
        WELL
    };
    let z = z.max(0.60).min(2. * z);
    let r = Rect::from_center_size(center, Vec2::splat((if hot { 14. } else { 12. }) * z));
    ui.painter().rect(
        r,
        7. * z,
        fill,
        Stroke::new(2. * z, color),
        StrokeKind::Inside,
    );
}

fn hint(
    ui: &mut Ui,
    rect: Rect,
    n: &DialogueNode,
    index: usize,
    link: &mut Option<(u32, usize)>,
    actions: &mut Vec<Change>,
) -> bool {
    let title = if index == OTHERWISE {
        format!("«Иначе» ноды #{} → выберите вход ноды", n.id)
    } else {
        format!("Выход {} ноды #{} → выберите вход ноды", index + 1, n.id)
    };
    let buttons = [
        "+ Реплика",
        "+ Конец",
        "Список нод",
        "Другой диалог",
        "Разорвать",
    ];
    let count = if n.output_connected(index) { 5 } else { 4 };
    let widths = buttons[..count]
        .iter()
        .map(|t| widgets::width(ui, t, 13.) + 4.);
    let w = (widths.clone().sum::<f32>() + 20.).min((rect.width() - 24.).max(80.));
    let mut used = 0.;
    let mut height = 80.;
    for width in widths {
        if used + width > w - 20. {
            used = 0.;
            height += 33.;
        }
        used += width;
    }
    let area = Rect::from_min_size(
        rect.left_bottom() + vec2(12., -height - 12.),
        vec2(w, height),
    );
    let _shield = ui.interact(
        area,
        ui.scope_id().with("hint-background"),
        Sense::CLICK | Sense::DRAG,
    );
    widgets::gradient(ui, area, 10., theme::CHROME_STOPS);
    ui.painter()
        .rect_stroke(area, 10., Stroke::new(1.0_f32, EDGE), StrokeKind::Inside);
    let top = area.shrink2(vec2(10., 5.)).with_max_y(area.top() + 35.);
    widgets::clipped(
        ui,
        top.with_max_x(top.right() - 36.)
            .with_min_x(top.left() + 7.),
        &title,
        13.,
        FOCUS,
    );
    let cancel = ui.interact(
        top.with_min_x(top.right() - 30.),
        ui.scope_id().with("hint-close"),
        Sense::click(),
    );
    widgets::glyph(ui, &cancel, Icon::Close, "Отмена · Esc", false, 1.);
    if cancel.on_hover_text("Отмена · Esc").clicked() {
        *link = None;
    }
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("hint")
            .max_rect(area.shrink(10.).with_min_y(area.top() + 40.))
            .layout(Layout::left_to_right(Align::Center).with_main_wrap(true)),
    );
    row.spacing_mut().item_spacing = Vec2::splat(4.);
    row.set_row_height(29.);
    for (i, title) in buttons.into_iter().take(count).enumerate() {
        if widgets::action(&mut row, title, false).clicked() {
            actions.push(match i {
                0 => Change::Add(NodeKind::Line, None, None),
                1 => Change::Add(NodeKind::End, None, None),
                2 => Change::Menu(Popup::Targets),
                3 => Change::Add(NodeKind::Jump, None, None),
                _ => Change::Link(n.id, index, None),
            });
        }
    }
    ui.rect_contains_pointer(area)
}
