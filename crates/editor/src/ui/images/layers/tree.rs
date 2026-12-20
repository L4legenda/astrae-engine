type TreeRow<'a> = (usize, (Vec<usize>, usize, &'a doc::Layer));
use super::*;
pub(super) fn collapsed(layer: &doc::Layer) -> bool {
    matches!(&layer.content,LayerContent::Group(g) if !g.expanded)
}
pub(super) fn tree_rows<'a>(doc: &'a PhotoDocument, state: &Filter) -> Vec<TreeRow<'a>> {
    fn matches(layer: &doc::Layer, filter: &str, doc: &PhotoDocument, state: &Filter) -> bool {
        (layer.name.to_lowercase().contains(filter)
            && (state.filter_kind.is_empty() || layer_kind(layer) == state.filter_kind)
            && state.filter_label.is_none_or(|label| label == layer.label)
            && (!state.only_selected || doc.selected.contains(&layer.id))
            && (!state.only_visible
                || doc
                    .document
                    .path_of(layer.id)
                    .is_some_and(|p| doc.document.shown_at(&p))))
            || layer
                .children()
                .is_some_and(|children| children.iter().any(|l| matches(l, filter, doc, state)))
    }
    let filter = state.filter.to_lowercase();
    let filtering = !filter.is_empty()
        || !state.filter_kind.is_empty()
        || state.filter_label.is_some()
        || state.only_selected
        || state.only_visible;
    let mut rows = doc
        .document
        .walk()
        .into_iter()
        .enumerate()
        .filter(|(_, (path, _, layer))| {
            if !filtering {
                !(1..path.len()).any(|n| doc.document.layer_at(&path[..n]).is_some_and(collapsed))
            } else {
                matches(layer, &filter, doc, state)
            }
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| {
        a.1.0
            .iter()
            .zip(&b.1.0)
            .find_map(|(a, b)| (a != b).then(|| b.cmp(a)))
            .unwrap_or(a.1.0.len().cmp(&b.1.0.len()))
    });
    rows
}

pub(super) fn layer_kind(layer: &doc::Layer) -> &'static str {
    match &layer.content {
        LayerContent::Raster(_) => "Растровый",
        LayerContent::Group(g) => {
            if g.artboard.is_some() {
                "Монтажная область"
            } else {
                "Группа"
            }
        }
        LayerContent::Adjustment(_) => "Коррекция",
        LayerContent::Fill(_) => "Заливка",
        LayerContent::Text(_) => "Текст",
        LayerContent::Shape(_) => "Фигура",
        LayerContent::Smart(_) => "Смарт-объект",
    }
}

use LayerAction::*;
use astrae_paint::{geom::Rect as Region, raster::Surface};

struct Sample {
    revision: (u64, u64),
    tex: egui::TextureHandle,
    source: Surface,
    bounds: Region,
}

pub(super) struct Tree {
    pub pixels: usize,
    pub content: bool,
    thumbs: HashMap<(u64, bool), Sample>,
    drag: Option<(u64, String)>,
    start: f64,
    landing: Option<(u64, f64)>,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            pixels: 32,
            content: false,
            thumbs: HashMap::new(),
            drag: None,
            start: 0.,
            landing: None,
        }
    }
}

fn mark(value: doc::LabelColor) -> Color32 {
    use doc::LabelColor::*;
    let [r, g, b] = match value {
        None => [102, 102, 102],
        Red => [230, 69, 69],
        Orange => [242, 133, 51],
        Yellow => [245, 207, 64],
        Green => [89, 194, 102],
        Seafoam => [89, 204, 184],
        Blue => [77, 140, 245],
        Indigo => [107, 102, 219],
        Magenta => [207, 77, 173],
        Fuchsia => [245, 92, 153],
        Violet => [166, 102, 224],
        Gray => [166, 166, 166],
    };
    Color32::from_rgb(r, g, b)
}
pub(super) fn color_button(ui: &mut Ui, value: doc::LabelColor, selected: bool) -> bool {
    use doc::LabelColor::*;
    let hint = match value {
        None => "Без метки",
        Red => "Красная метка",
        Orange => "Оранжевая метка",
        Yellow => "Жёлтая метка",
        Green => "Зелёная метка",
        Seafoam => "Бирюзовая метка",
        Blue => "Синяя метка",
        Indigo => "Метка индиго",
        Magenta => "Пурпурная метка",
        Fuchsia => "Розовая метка",
        Violet => "Фиолетовая метка",
        Gray => "Серая метка",
    };
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(20.), Sense::click());
    ui.painter().circle_filled(rect.center(), 6., mark(value));
    if selected || r.hovered() {
        ui.painter().circle_stroke(
            rect.center(),
            7.,
            Stroke::new(if selected { 2. } else { 1. }, TEXT),
        );
    }
    identify(&r, hint, selected);
    keyboard_ring(ui, &r);
    r.on_hover_text(hint).clicked()
}

fn lock(ui: &Ui, at: Pos2, color: Color32, locked: bool) {
    let p = ui.painter();
    let stroke = Stroke::new(1.5_f32, color);
    p.rect_stroke(
        Rect::from_center_size(at + vec2(0., 2.6), vec2(10.4, 7.)),
        1.5,
        stroke,
        StrokeKind::Middle,
    );
    let arc = (0..=10)
        .map(|i| {
            at + vec2(if locked { 0. } else { 2. }, -2.7)
                - Vec2::angled(i as f32 * std::f32::consts::PI / 10.) * 3.
        })
        .collect();
    p.add(egui::Shape::line(arc, stroke));
    p.line_segment([at + vec2(-3., -2.7), at + vec2(-3., -1.)], stroke);
    if locked {
        p.line_segment([at + vec2(3., -2.7), at + vec2(3., -1.)], stroke);
    }
    p.line_segment([at + vec2(0., 2.), at + vec2(0., 4.)], stroke);
}

fn diamond(ui: &Ui, point: Pos2, tint: Color32) {
    for offset in [-2., 2.] {
        let pt = point + Vec2::splat(offset);
        let outline = [vec2(0., -3.7), vec2(3.7, 0.), vec2(0., 3.7), vec2(-3.7, 0.)];
        ui.painter().add(egui::Shape::closed_line(
            outline.map(|d| pt + d).to_vec(),
            Stroke::new(1.5_f32, tint),
        ));
    }
}

fn target_frame(ui: &Ui, rect: Rect) {
    let p = ui.painter();
    p.rect_stroke(rect, 3., Stroke::new(3.5, WELL), StrokeKind::Middle);
    p.rect_stroke(rect, 3., Stroke::new(2., FOCUS), StrokeKind::Middle);
    p.circle(
        rect.right_bottom() - vec2(2., 2.),
        3.5,
        FOCUS,
        Stroke::new(1., WELL),
    );
}

fn little(
    ui: &mut Ui,
    rect: Rect,
    id: impl egui::AsIdSalt,
    value: Icon,
    hint: &str,
    on: bool,
) -> Response {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    if r.hovered() || r.is_pointer_button_down_on() {
        paint_button_fx(ui, &r, 0.7, 5.);
    }
    icon::paint(
        ui,
        value,
        if r.hovered() || on { FOCUS } else { TEXT },
        rect.center(),
        16.,
    );
    identify(&r, hint, on);
    keyboard_ring(ui, &r);
    r.on_hover_text(hint)
}

impl Tree {
    pub fn size(&mut self, pixels: usize, content: bool) {
        if self.pixels != pixels || self.content != content {
            self.pixels = pixels;
            self.content = content;
            self.thumbs.clear();
        }
    }

    fn sample(&mut self, ui: &mut Ui, doc: &PhotoDocument, layer: &Layer, area: Rect, mask: bool) {
        let key = (layer.id.0, mask);
        let stamp = (doc.revision, doc.view_revision);
        if self
            .thumbs
            .get(&key)
            .is_none_or(|item| item.revision != stamp)
        {
            let src = if mask {
                layer.mask.as_ref().map(|m| &m.surface)
            } else {
                layer.surface()
            };
            if let Some(src) = src {
                let rect = if self.content && !mask {
                    src.content_bounds()
                } else {
                    Region::from_size(doc.size())
                };
                if rect.is_empty() {
                    self.thumbs.remove(&key);
                    return;
                }
                let preview_size = self.pixels.max(24) * 2;
                if let Some(item) = self.thumbs.get_mut(&key) {
                    if rect != item.bounds
                        || !src.changed_rect(&item.source).is_some_and(|r| r.is_empty())
                    {
                        item.tex.set(
                            sample_pixels(src, rect, preview_size, mask),
                            egui::TextureOptions::LINEAR,
                        );
                        item.source = src.clone();
                        item.bounds = rect;
                    }
                    item.revision = stamp;
                } else {
                    let image = sample_pixels(src, rect, preview_size, mask);
                    self.thumbs.insert(
                        key,
                        Sample {
                            revision: stamp,
                            source: src.clone(),
                            bounds: rect,
                            tex: ui.ctx().load_texture(
                                format!("layer-{}-{mask}", key.0),
                                image,
                                egui::TextureOptions::LINEAR,
                            ),
                        },
                    );
                }
            } else {
                self.thumbs.remove(&key);
                let icon = match layer.content {
                    LayerContent::Group(_) => {
                        if collapsed(layer) {
                            Icon::Folder
                        } else {
                            Icon::Open
                        }
                    }
                    LayerContent::Adjustment(_) => Icon::Sliders,
                    LayerContent::Fill(_) => Icon::Bucket,
                    LayerContent::Text(_) => Icon::File,
                    _ => Icon::Layer,
                };
                icon::paint(ui, icon, FOCUS, area.center(), 18.);
            }
        }
        if let Some(item) = self.thumbs.get(&key) {
            let size = item.tex.resolution_vec2();
            let dst = Rect::from_center_size(area.center(), size * (area.size() / size).min_elem());
            ui.painter().image(
                item.tex.id(),
                dst,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        }
    }
}

fn sample_pixels(surface: &Surface, rect: Region, side: usize, mask: bool) -> egui::ColorImage {
    let aspect = rect.width() as f32 / rect.height() as f32;
    let w = ((side as f32 * aspect.min(1.)).round() as usize).max(1);
    let h = ((side as f32 / aspect.max(1.)).round() as usize).max(1);
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let sy = rect.y0 + ((2 * y + 1) * rect.height() as usize / (2 * h)) as i32;
        for x in 0..w {
            let sx = rect.x0 + ((2 * x + 1) * rect.width() as usize / (2 * w)) as i32;
            pixels.push(if mask {
                Color32::from_gray((surface.sample_channel(sx, sy, 0) * 255.) as u8)
            } else {
                palette::color(surface.rgba(sx, sy))
            });
        }
    }
    egui::ColorImage::new([w, h], pixels)
}

impl Inspector {
    pub(super) fn list(
        &mut self,
        ui: &mut Ui,
        panel: Rect,
        doc: &mut PhotoDocument,
        notice: &mut Option<String>,
    ) -> Option<LayerAction> {
        let inner = panel.shrink2(vec2(13., 12.));
        let mut top = if layout::navigator(panel) {
            panel.top() + 171.
        } else {
            inner.top()
        };
        let bottom = inner.bottom() - 41.;
        let search = Rect::from_min_size(pos2(inner.right() - 24., top), Vec2::splat(24.));
        if little(
            ui,
            search,
            "layer-search",
            Icon::Search,
            "Поиск по слоям",
            self.search_open,
        )
        .clicked()
        {
            self.search_open ^= true;
            if !self.search_open {
                self.filter = Filter::default();
            }
        }
        if doc.editing_smart() {
            let back =
                Rect::from_min_max(pos2(inner.left(), top), search.left_bottom() - vec2(6., 0.));
            if button(ui, back, "smart-close", "К документу", false).clicked() {
                *notice = doc.finish_smart().err();
            }
        }
        top += 31.;
        if self.search_open {
            let line = Rect::from_min_size(pos2(inner.left(), top), vec2(inner.width() - 33., 27.));
            ui.put(
                line,
                egui::TextEdit::singleline(&mut self.filter.filter).hint_text("Найти слой"),
            );
            let filter = little(
                ui,
                Rect::from_min_size(line.right_top() + vec2(4., 0.), Vec2::splat(27.)),
                "filters",
                Icon::Filter,
                "Фильтры",
                false,
            );
            dropdown_menu(ui, &filter)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.checkbox(&mut self.filter.only_selected, "Только выбранные");
                    ui.checkbox(&mut self.filter.only_visible, "Только видимые");
                    for kind in [
                        "",
                        "Растровый",
                        "Группа",
                        "Коррекция",
                        "Заливка",
                        "Текст",
                        "Фигура",
                        "Смарт-объект",
                        "Монтажная область",
                    ] {
                        ui.selectable_value(
                            &mut self.filter.filter_kind,
                            kind,
                            if kind.is_empty() {
                                "Любой тип"
                            } else {
                                kind
                            },
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.;
                        for value in doc::LabelColor::ALL {
                            if color_button(ui, value, self.filter.filter_label == Some(value)) {
                                self.filter.filter_label = Some(value);
                            }
                        }
                    });
                    if ui.button("Сбросить").clicked() {
                        self.filter = Filter::default();
                    }
                });
            top += 34.;
        }
        let list = Rect::from_min_max(pos2(inner.left(), top), pos2(inner.right(), bottom));
        let mut events = TreeEvents::default();
        let pointer = ui.input(|i| i.pointer.interact_pos());
        if list.is_positive() {
            let rows = tree_rows(doc, &self.filter);
            if !self.tree.thumbs.is_empty() {
                let ids = rows
                    .iter()
                    .map(|(_, (_, _, layer))| layer.id.0)
                    .collect::<std::collections::HashSet<_>>();
                self.tree.thumbs.retain(|(id, _), _| ids.contains(id));
            }
            let layout = egui::UiBuilder::new()
                .id_salt("layer-tree")
                .max_rect(list)
                .layout(egui::Layout::top_down(egui::Align::Min));
            ui.scope_builder(layout, |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(list));
                ui.spacing_mut().item_spacing.y = 2.;
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        for row in &rows {
                            self.layer_row(ui, list, doc, row, &mut events);
                        }
                    });
            });
        }
        let TreeEvents {
            mut action,
            rename,
            drop,
        } = events;
        if let Some(edit) = rename {
            match edit {
                Edit::Select(index) => doc.select(index, false, false),
                Edit::Mask(index) => {
                    doc.select(index, false, false);
                    doc.mask_target = true;
                }
                Edit::Cancel => self.rename = None,
                Edit::Save(index, name) => {
                    if !name.is_empty()
                        && let Some(layer) = doc.layer(index)
                        && name != layer.name
                    {
                        let id = layer.id.0;
                        *notice = doc
                            .layer_command("layer.setProps", json!({"layer":id,"name":name}))
                            .err();
                    }
                    self.rename = None;
                }
            }
        }
        if let Some((from, name)) = &self.tree.drag {
            if let Some(pt) = pointer {
                let ghost = Rect::from_min_size(pt + vec2(12., 7.), vec2(162., 29.));
                let p = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    ui.scope_id().with("move"),
                ));
                photo::controls::layer(&p, ghost, 1, self.tree.start);
                ui.ctx().request_repaint_after(Duration::from_millis(34));
                label(
                    &p.with_clip_rect(ghost),
                    ghost.left_center() + vec2(9., 0.),
                    Align2::LEFT_CENTER,
                    name,
                    12.,
                    TEXT,
                );
            }
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.tree.drag = None;
            } else if !ui.input(|i| i.pointer.primary_down()) {
                if drop.is_some() {
                    self.tree.landing = Some((*from, ui.input(|i| i.time)));
                }
                action = drop;
                self.tree.drag = None;
            }
        }
        ui.painter()
            .hline(inner.x_range(), bottom, Stroke::new(1.0_f32, EDGE));
        for (offset, value, title, cmd) in [
            (15., Icon::Plus, "Добавить слой", Quick("layer.new.layer")),
            (47., Icon::Folder, "Создать группу", Group),
            (
                79.,
                Icon::Mask,
                "Добавить маску",
                Category("Добавить маску"),
            ),
            (
                inner.width() - 15.,
                Icon::Trash,
                "Удалить слой",
                Quick("layer.delete"),
            ),
        ] {
            let rect =
                Rect::from_center_size(pos2(inner.left() + offset, bottom + 21.), Vec2::splat(27.));
            let r = little(ui, rect, title, value, title, false);
            if r.clicked() && ux::enabled(cmd, doc) {
                self.anchor = None;
                action = Some(cmd);
            }
            if matches!(cmd, Quick("layer.new.layer")) && r.secondary_clicked() {
                action = Some(Category("Создать"));
            }
        }
        if list.is_positive()
            && ui.input(|i| {
                i.pointer.secondary_clicked()
                    && i.pointer.interact_pos().is_some_and(|pt| list.contains(pt))
            })
            && action.is_none()
        {
            self.anchor = pointer.map(|p| p.y);
            action = Some(Category(""));
        }
        action
    }
}

enum Edit {
    Select(usize),
    Mask(usize),
    Save(usize, String),
    Cancel,
}

/// Apply mutations after iterating borrowed layers, including nested smart filters.
#[derive(Default)]
struct TreeEvents {
    action: Option<LayerAction>,
    rename: Option<Edit>,
    drop: Option<LayerAction>,
}

impl Inspector {
    fn layer_row(
        &mut self,
        ui: &mut Ui,
        list: Rect,
        doc: &PhotoDocument,
        row: &TreeRow<'_>,
        events: &mut TreeEvents,
    ) {
        let (index, (_, _, layer)) = *row;
        let height = (self.tree.pixels as f32 + 10.).max(38.);
        let width = ui.available_width().min(list.width());
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if ui.is_rect_visible(rect) {
            let bg = ui.painter().add(egui::Shape::Noop);
            let active = doc.active == index;
            let selected = doc.selected.contains(&layer.id);
            let (hit_x, x) = self.tree.thumbnails(ui, rect, doc, row, events);
            blend_and_lock(ui, rect, layer, events);
            let text_right = rect.right() - 58.;
            let y = rect.center().y;
            let text_rect =
                Rect::from_min_max(pos2(x, y - 16.), pos2(text_right.max(x + 4.), y + 16.));
            let hit = Rect::from_min_max(
                pos2(hit_x, rect.top()),
                pos2(text_right.max(hit_x + 2.), rect.bottom()),
            );
            let hover = self.layer_name(ui, text_rect, hit, row, selected, events);
            let fill = if selected {
                ACTIVE
            } else if hover {
                crate::theme::HOVER
            } else {
                WELL
            };
            let stroke = if active {
                Stroke::new(1.0_f32, FOCUS)
            } else {
                Stroke::NONE
            };
            ui.painter()
                .set(bg, egui::Shape::rect_filled(rect, 4., fill));
            if active {
                ui.painter()
                    .rect_stroke(rect, 4., stroke, StrokeKind::Inside);
            }
            self.tree.drag_feedback(ui, rect, list, layer, events);
        }
        smart_filters(ui, index, layer, events);
    }

    fn layer_name(
        &mut self,
        ui: &mut Ui,
        text_rect: Rect,
        hit: Rect,
        row: &TreeRow<'_>,
        selected: bool,
        events: &mut TreeEvents,
    ) -> bool {
        let (index, (_, _, layer)) = *row;
        let id = layer.id.0;
        let x = text_rect.left();
        let y = text_rect.center().y;
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let mut hover = false;
        if let Some((at, text, focus)) = self.rename.as_mut().filter(|(at, _, _)| *at == index) {
            let r = ui.put(
                text_rect,
                egui::TextEdit::singleline(text)
                    .desired_width(text_rect.width())
                    .font(FontId::proportional(12.)),
            );
            if *focus {
                r.request_focus();
                *focus = false;
            }
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                events.rename = Some(Edit::Cancel);
            } else if r.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter)) {
                events.rename = Some(Edit::Save(*at, text.trim().to_owned()));
            }
        } else {
            let r = ui.interact(
                hit,
                ui.scope_id().with((id, "row")),
                Sense::click_and_drag(),
            );
            identify(&r, &layer.name, selected);
            keyboard_ring(ui, &r);
            hover = r.hovered();
            let p = ui.painter_at(text_rect);
            crate::components::text::paint(
                ui,
                Rect::from_center_size(
                    text_rect.center() - vec2(0., 6.),
                    vec2(text_rect.width(), 16.),
                ),
                &layer.name,
                12.,
                if layer.visible { TEXT } else { MUTED },
                crate::components::text::TextWrap::SingleLine,
            );
            let kind = if astrae_paint::ModelReference::read(layer).is_some() {
                "3D-модель"
            } else if matches!(&layer.content, LayerContent::Raster(_)) {
                "Рисунок"
            } else {
                layer_kind(layer)
            };
            let details = format!(
                "{}{}{}{}",
                kind,
                if layer.link_group.is_some() {
                    " · связь"
                } else {
                    ""
                },
                if !layer.effects.items.is_empty() {
                    " · fx"
                } else {
                    ""
                },
                if layer.opacity != 1. {
                    format!(" · {:.0}%", layer.opacity * 100.)
                } else {
                    String::new()
                }
            );
            label(
                &p,
                text_rect.left_center() + vec2(0., 8.),
                Align2::LEFT_CENTER,
                &details,
                10.,
                MUTED,
            );
            let mods = ui.input(|i| i.modifiers);
            if r.double_clicked() {
                events.action = Some(if pointer.is_some_and(|p| p.x < x) {
                    Properties
                } else {
                    Rename(index)
                });
            } else if r.secondary_clicked() {
                if !selected {
                    events.rename = Some(Edit::Select(index));
                }
                self.anchor = Some(y);
                events.action = Some(Category(""));
            } else if r.clicked() {
                events.action = Some(if mods.alt {
                    ToggleClipping(id)
                } else {
                    Select(index, mods.command || mods.ctrl, mods.shift)
                });
            }
            if r.drag_started() {
                self.tree.start = ui.input(|i| i.time);
                self.tree.drag = Some((id, layer.name.clone()));
            }
            r.on_hover_text(format!(
                "{} · ПКМ — действия · двойной щелчок — переименовать",
                layer.name
            ));
        }
        hover
    }
}

impl Tree {
    fn thumbnails(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        doc: &PhotoDocument,
        row: &TreeRow<'_>,
        events: &mut TreeEvents,
    ) -> (f32, f32) {
        let (index, (_, depth, layer)) = *row;
        let id = layer.id.0;
        let active = doc.active == index;
        let size = self.pixels as f32;
        let height = rect.height();
        let y = rect.center().y;
        let center = |x: f32, w: f32| Rect::from_center_size(pos2(x, y), vec2(w, 26.));
        let mut x = rect.left() + 27. + (depth as f32 * 12.).min(56.);
        if layer.label != doc::LabelColor::None {
            ui.painter().rect_filled(
                Rect::from_min_size(rect.min + vec2(1., 3.), vec2(3., height - 6.)),
                2.,
                mark(layer.label),
            );
        }
        if little(
            ui,
            center(rect.left() + 13., 22.),
            (id, "visibility"),
            if layer.visible {
                Icon::Visible
            } else {
                Icon::Hidden
            },
            "Видимость слоя",
            false,
        )
        .clicked()
        {
            events.action = Some(Visibility(index));
        }
        if layer.is_group() {
            if little(
                ui,
                center(x + 6., 15.),
                (id, "expand"),
                if collapsed(layer) {
                    Icon::Forward
                } else {
                    Icon::Down
                },
                "Свернуть или развернуть",
                false,
            )
            .clicked()
            {
                events.action = Some(Collapse(id));
            }
            x += 15.;
        }
        if layer.clipped {
            label(
                ui.painter(),
                pos2(x + 3., y),
                Align2::CENTER_CENTER,
                "↳",
                13.,
                FOCUS,
            );
            x += 10.;
        }
        let left = x;
        if size > 0. {
            let area = center(x + size / 2., size).shrink(1.);
            self.sample(ui, doc, layer, area, false);
            x += size + 5.;
        }
        let mut hit_x = left;
        if layer.mask.is_some() {
            let side = size.clamp(22., 28.);
            let box_ = Rect::from_center_size(pos2(x + side * 0.5, y), Vec2::splat(side));
            let r = ui.interact(box_, ui.scope_id().with((id, "mask")), Sense::click());
            self.sample(ui, doc, layer, box_.shrink(2.), true);
            let editing_mask = active && doc.mask_target && !doc.filter_target;
            if editing_mask {
                target_frame(ui, box_);
            } else {
                ui.painter()
                    .rect_stroke(box_, 3., Stroke::new(1., EDGE), StrokeKind::Inside);
            }
            identify(&r, "Маска слоя", editing_mask);
            keyboard_ring(ui, &r);
            if r.clicked() {
                if ui.input(|i| i.modifiers.alt) {
                    events.action = Some(MaskPreview(ui.input(|i| i.modifiers.shift)));
                    events.rename = Some(Edit::Mask(index));
                } else {
                    events.action = Some(Mask(index));
                }
            }
            r.on_hover_text("Маска · Alt — чёрно-белый просмотр · Alt+Shift — наложение");
            x += side + 4.;
            hit_x = x;
        }
        if layer.vector_mask.is_some() {
            if little(
                ui,
                center(x + 10., 20.),
                (id, "vector"),
                Icon::Square,
                "Векторная маска",
                false,
            )
            .clicked()
            {
                events.action = Some(VectorMask(index));
            }
            x += 22.;
            hit_x = x;
        }
        if hit_x > left && size > 0. {
            let rect = center(left + size / 2., size);
            let pixels = ui.interact(rect, ui.scope_id().with((id, "pixels")), Sense::click());
            if active && !doc.mask_target {
                target_frame(ui, rect);
            }
            identify(&pixels, "Пиксели слоя", active && !doc.mask_target);
            keyboard_ring(ui, &pixels);
            if pixels.on_hover_text("Пиксели слоя").clicked() {
                events.action = Some(Select(index, false, false));
            }
        }
        (hit_x, x)
    }

    fn drag_feedback(
        &mut self,
        ui: &Ui,
        rect: Rect,
        list: Rect,
        layer: &Layer,
        events: &mut TreeEvents,
    ) {
        let id = layer.id.0;
        let y = rect.center().y;
        let height = rect.height();
        let pointer = ui.input(|i| i.pointer.interact_pos());
        if self.drag.as_ref().is_some_and(|(from, _)| *from == id) {
            photo::controls::layer(ui.painter(), rect, 0, self.start);
        }
        if let Some((target, start)) = self.landing
            && target == id
        {
            if ui.input(|i| i.time) - start < 0.32 {
                photo::controls::layer(ui.painter(), rect, 4, start);
                ui.ctx().request_repaint();
            } else {
                self.landing = None;
            }
        }
        if let Some((from, _)) = &self.drag
            && *from != id
            && let Some(pt) =
                pointer.filter(|pt| list.contains(*pt) && rect.expand(1.).contains(*pt))
        {
            let into = layer.is_group() && (pt.y - y).abs() < height * 0.29;
            let position = if into {
                "into"
            } else if pt.y < y {
                "above"
            } else {
                "below"
            };
            if into {
                photo::controls::layer(ui.painter(), rect, 2, self.start);
            } else {
                let mark = pos2(
                    rect.center().x,
                    if pt.y < y { rect.top() } else { rect.bottom() },
                );
                photo::controls::layer(
                    ui.painter(),
                    Rect::from_center_size(mark, vec2(rect.width(), 4.)),
                    3,
                    self.start,
                );
            }
            events.drop = Some(Move(*from, id, position, ui.input(|i| i.modifiers.alt)));
        }
    }
}

fn blend_and_lock(ui: &mut Ui, rect: Rect, layer: &Layer, events: &mut TreeEvents) {
    let id = layer.id.0;
    let center = |x: f32, w: f32| Rect::from_center_size(pos2(x, rect.center().y), vec2(w, 26.));
    let blend = center(rect.right() - 44., 24.);
    let lock_rect = center(rect.right() - 14., 24.);
    let mix = ui.interact(blend, ui.scope_id().with((id, "blend")), Sense::click());
    diamond(
        ui,
        blend.center(),
        if mix.hovered() || layer.blend != color::BlendMode::Normal {
            FOCUS
        } else {
            MUTED
        },
    );
    dropdown_menu(ui, &mix).show(|ui| {
        egui::ScrollArea::vertical()
            .max_height(410.)
            .show(ui, |ui| {
                for mode in color::BlendMode::layer_modes() {
                    let r = ui
                        .selectable_label(mode == layer.blend, ux::blend(mode))
                        .on_hover_text(ux::blend_help(mode));
                    if r.clicked() {
                        events.action = Some(SetBlend(layer.id, mode));
                        ui.close();
                    }
                }
            });
    });
    keyboard_ring(ui, &mix);
    identify(&mix, "Режим наложения", false);
    mix.on_hover_text(format!("Наложение · {}", ux::blend(layer.blend)));
    let padlock = ui.interact(lock_rect, ui.scope_id().with((id, "lock")), Sense::click());
    lock(
        ui,
        lock_rect.center(),
        if layer.locks.all || padlock.hovered() {
            FOCUS
        } else {
            TEXT
        },
        layer.locks.all,
    );
    keyboard_ring(ui, &padlock);
    identify(&padlock, "Блокировка слоя", layer.locks.all);
    if padlock.clicked() {
        events.action = Some(ToggleLock(id));
    }
    padlock.on_hover_text(ux::action_help(ToggleLock(id)));
}

fn smart_filters(ui: &mut Ui, index: usize, layer: &Layer, events: &mut TreeEvents) {
    let id = layer.id.0;
    if let LayerContent::Smart(s) = &layer.content {
        for (i, item) in s.smart_filters.iter().enumerate() {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
            if ui.is_rect_visible(line) {
                if little(
                    ui,
                    Rect::from_min_size(line.min + vec2(24., 0.), Vec2::splat(22.)),
                    (id, "f", i),
                    if item.visible {
                        Icon::Visible
                    } else {
                        Icon::Hidden
                    },
                    "Видимость фильтра",
                    false,
                )
                .clicked()
                {
                    events.action = Some(SmartFilterVisible(index, i));
                }
                if button(
                    ui,
                    Rect::from_min_max(line.min + vec2(49., 0.), line.max - vec2(25., 0.)),
                    &format!("smart-{id}-{i}"),
                    &title(&item.command),
                    false,
                )
                .clicked()
                {
                    events.action = Some(SmartFilter(index, i));
                }
                if little(
                    ui,
                    Rect::from_min_size(line.right_top() - vec2(24., 0.), Vec2::splat(22.)),
                    (id, "fm", i),
                    Icon::Square,
                    "Маска смарт-фильтров",
                    false,
                )
                .clicked()
                {
                    events.action = Some(FilterMask(index));
                }
            }
        }
    }
}
