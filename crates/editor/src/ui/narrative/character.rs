//! Character dossier and portrait gallery used by the dialogue editor.
use super::*;
use crate::{
    components::icon,
    effects::{self, narrative::PortraitEffect},
};
use astrae_dialogue::Portrait;
use egui::{Align2, Id, Sense, StrokeKind, Vec2, pos2, vec2};

enum Edit {
    Browse(Option<usize>),
    Choose(Option<usize>, String),
    Remove(usize),
    Swap(usize, usize),
}

// Saving and undo see the edit immediately. Only the view retains a removed portrait.
#[derive(Clone)]
enum Transition {
    Add,
    Remove { index: usize, portrait: Portrait },
}

#[derive(Clone)]
struct PortraitMotion {
    revision: u64,
    started: Option<f64>,
    transition: Transition,
}

impl PortraitMotion {
    fn key(tab: &StoryTab) -> Id {
        // The picker and the drop target belong to different egui child UIs.
        Id::unique(("portrait-motion", tab.id))
    }

    fn start(ui: &Ui, tab: &StoryTab, transition: Transition) {
        if ui.style().animation_time > 0. {
            let motion = Self {
                revision: tab.draft_revision,
                started: match transition {
                    Transition::Add => None,
                    Transition::Remove { .. } => Some(ui.input(|i| i.time)),
                },
                transition,
            };
            ui.data_mut(|m| m.insert_temp(Self::key(tab), motion));
            ui.ctx().request_repaint();
        }
    }

    fn active(ui: &Ui, tab: &StoryTab) -> Option<(Transition, f32)> {
        let key = Self::key(tab);
        let mut motion = ui.data(|m| m.get_temp::<Self>(key))?;
        let now = ui.input(|i| i.time);
        let duration = match motion.transition {
            Transition::Add => 0.90,
            Transition::Remove { .. } => 0.72,
        };
        let t = ((now - motion.started.unwrap_or(now)) / duration).clamp(0., 1.) as f32;
        if motion.revision != tab.draft_revision || t >= 1. {
            ui.data_mut(|m| m.remove::<Self>(key));
            return None;
        }
        if motion.started.is_none() {
            motion.started = Some(now);
            ui.data_mut(|m| m.insert_temp(key, motion.clone()));
        }
        ui.ctx().request_repaint();
        Some((motion.transition, t))
    }
}

fn apply(ui: &Ui, tab: &mut StoryTab, change: Edit) {
    let Content::Character(c) = &tab.content else {
        return;
    };
    if let Edit::Browse(index) = change {
        tab.popup = Some(Popup::Image(index));
        return;
    }
    if let Edit::Choose(Some(index), ref path) = change
        && c.portraits.get(index).is_none_or(|p| p.path == *path)
    {
        return;
    }
    tab.checkpoint();
    let Content::Character(c) = &mut tab.content else {
        return;
    };
    match change {
        Edit::Choose(None, path) => {
            let label = Path::new(&path)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            c.portraits.push(Portrait {
                uid: None,
                label,
                path,
            });
            PortraitMotion::start(ui, tab, Transition::Add);
        }
        Edit::Choose(Some(i), path) => {
            c.portraits[i].path = path;
            c.portraits[i].uid = None;
        }
        Edit::Remove(i) => {
            let portrait = c.portraits.remove(i);
            PortraitMotion::start(ui, tab, Transition::Remove { index: i, portrait });
        }
        Edit::Swap(i, j) => {
            c.portraits.swap(i, j);
        }
        _ => {}
    }
}

fn panel(ui: &Ui, r: Rect, corner: f32, main: bool) {
    widgets::gradient(ui, r, corner, theme::PANEL_STOPS);
    let edge = if main {
        FOCUS.gamma_multiply(0.68)
    } else {
        EDGE
    };
    ui.painter()
        .rect_stroke(r, corner, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
}

fn image(ui: &Ui, r: Rect, assets: &mut Assets, path: &str) {
    ui.painter().rect_filled(r, 12., WELL);
    if let Some(texture) =
        assets
            .images
            .image(ui.ctx(), assets.root, Path::new(path), Kind::Image, None)
    {
        let size = texture.resolution_vec2();
        let rect = Rect::from_center_size(r.center(), size * (r.size() / size).min_elem());
        egui::Image::new((texture.id(), size))
            .corner_radius(12.)
            .paint_at(ui, rect);
    } else {
        icon::paint(
            ui,
            Icon::Picture,
            MUTED,
            r.center(),
            r.width().min(84.) * 0.5,
        );
    }
}
fn button(ui: &Ui, id: Id, r: Rect, title: &str, primary: bool) -> bool {
    let response = ui.interact(r, id, Sense::click());
    widgets::caption(ui, &response, title, primary, 1.);
    response.clicked()
}
fn dossier(
    ui: &mut Ui,
    area: Rect,
    c: &mut Character,
    assets: &mut Assets,
    change: &mut Option<Edit>,
) {
    let compact = area.width() < 600.;
    let pad = if compact { 12. } else { 18. };
    let inner = area.shrink(pad);
    let size = inner.height();
    let main = Rect::from_min_size(inner.min, Vec2::splat(size));
    panel(ui, area, 16., false);
    if let Some(p) = c.portraits.first() {
        image(ui, main, assets, &p.path);
    } else {
        ui.painter().rect(
            main,
            12.,
            WELL,
            Stroke::new(1.0_f32, EDGE),
            StrokeKind::Inside,
        );
        icon::paint(ui, Icon::Person, MUTED, main.center() - vec2(0., 15.), 42.);
        widgets::label(
            ui,
            main.center() + vec2(0., 24.),
            Align2::CENTER_CENTER,
            "Выбрать портрет",
            13.,
            FOCUS,
        );
    }
    let index = (!c.portraits.is_empty()).then_some(0);
    let r = ui.interact(main, ui.scope_id().with("main"), Sense::click());
    let title = if index.is_some() {
        "Заменить основной портрет"
    } else {
        "Выбрать портрет"
    };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), title));
    if r.hovered() || theme::keyboard_focused(ui, &r) {
        ui.painter()
            .rect_stroke(main, 12., Stroke::new(1.5_f32, FOCUS), StrokeKind::Inside);
    }
    if r.clicked() {
        *change = Some(Edit::Browse(index));
    }
    if let Some(p) = r.dnd_release_payload::<PathBuf>()
        && files::is_image(&p)
    {
        *change = Some(Edit::Choose(index, portable(&p)));
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(title);
    let base = main.right_top() + vec2(pad, 0.);
    let line = |offset: f32, height: f32| {
        Rect::from_min_size(
            base + vec2(0., offset),
            vec2(inner.right() - base.x, height),
        )
    };
    let field = if compact { 42. } else { 48. };
    widgets::clipped(ui, line(0., 15.), "Имя персонажа", 12., MUTED);
    crate::mcp::inspect::target(ui, "character.name", "text", line(21., field));
    widgets::name(
        ui,
        ui.scope_id().with("name"),
        line(21., field),
        &mut c.name,
    );
    let top = field + if compact { 29. } else { 35. };
    widgets::clipped(ui, line(top, 15.), "Описание", 12., MUTED);
    crate::mcp::inspect::target(
        ui,
        "character.description",
        "text",
        line(top + 21., size - top - 21.),
    );
    widgets::field(
        ui,
        ui.scope_id().with("bio"),
        line(top + 21., size - top - 21.),
        &mut c.description,
        "Роль, характер и детали истории",
        1.,
        true,
    );
}

fn portrait_action(ui: &Ui, r: egui::Response, symbol: Icon, hint: &str, tint: Color32) -> bool {
    let hot = r.hovered() || r.is_pointer_button_down_on() || theme::keyboard_focused(ui, &r);
    let t = ui
        .ctx()
        .animate_bool_with_time(r.id.with("tint"), hot, 0.18);
    let color = TEXT.lerp_to_gamma(tint, t * t * (3. - 2. * t));
    icon::paint(ui, symbol, color, r.rect.center(), 16.);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), hint));
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
        .clicked()
}

fn tile(
    ui: &mut Ui,
    r: Rect,
    p: &mut Portrait,
    index: usize,
    count: usize,
    assets: &mut Assets,
    change: &mut Option<Edit>,
) {
    if !ui.is_rect_visible(r) {
        return;
    }
    let key = ui.scope_id().with(("portrait", index));
    let inner = r.shrink(12.);
    panel(ui, r, 14., index == 0);
    let head = inner.with_max_y(inner.top() + 30.);
    let star = head.with_max_x(head.left() + 30.);
    let center = star.center();
    let main = index == 0;
    let sense = if main { Sense::hover() } else { Sense::click() };
    let r = ui.interact(star, key.with("main"), sense);
    let hovered = r.hovered() || theme::keyboard_focused(ui, &r);
    let phase = ui
        .ctx()
        .animate_bool_with_time(r.id.with("glint"), hovered, 0.28);
    let gold = if main {
        1.
    } else {
        phase * phase * (3. - 2. * phase)
    };
    if gold < 1. {
        icon::paint(ui, Icon::Star, MUTED.gamma_multiply(1. - gold), center, 20.);
    }
    if gold > 0. {
        effects::narrative::picker(
            ui.painter(),
            Rect::from_center_size(center, Vec2::splat(42.)),
            effects::narrative::Picker::Star { hovered },
            phase,
            ui.opacity() * gold,
        );
    }
    if main {
        let hint = "Основной портрет";
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, r.enabled(), hint));
        r.on_hover_text(hint);
    } else {
        let hint = "Сделать основным портретом";
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), hint));
        if r.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hint)
            .clicked()
        {
            *change = Some(Edit::Swap(index, 0));
        }
    }
    for (step, offset, symbol, hint) in [
        (-1, 48., Icon::Back, "Переместить влево"),
        (1, 15., Icon::Forward, "Переместить вправо"),
    ] {
        let at = head.right_center() - vec2(offset, 0.);
        let Some(to) = index.checked_add_signed(step).filter(|&i| i < count) else {
            continue;
        };
        let r = ui.interact(
            Rect::from_center_size(at, Vec2::splat(30.)),
            key.with(step),
            Sense::click(),
        );
        if portrait_action(ui, r, symbol, hint, FOCUS) {
            *change = Some(Edit::Swap(index, to));
        }
    }
    let img = inner
        .with_min_y(inner.top() + 38.)
        .with_max_y(inner.bottom() - 76.);
    image(ui, img, assets, &p.path);
    let pic = ui.interact(img, key.with("image"), Sense::click());
    if let Some(path) = pic.dnd_release_payload::<PathBuf>()
        && files::is_image(&path)
    {
        *change = Some(Edit::Choose(Some(index), portable(&path)));
    }
    if pic.clicked() {
        *change = Some(Edit::Browse(Some(index)));
    }
    pic.context_menu(|ui| {
        if widgets::action(ui, "Заменить портрет", false).clicked() {
            *change = Some(Edit::Browse(Some(index)));
            ui.close();
        }
        for (step, label) in [(-1, "Переместить влево"), (1, "Переместить вправо")]
        {
            if let Some(to) = index.checked_add_signed(step)
                && to < count
                && widgets::action(ui, label, false).clicked()
            {
                *change = Some(Edit::Swap(index, to));
                ui.close();
            }
        }
    });
    pic.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            pic.enabled(),
            format!("Заменить портрет {}", p.label),
        )
    });
    if pic.hovered() || theme::keyboard_focused(ui, &pic) {
        ui.painter()
            .rect_stroke(img, 12., Stroke::new(1.5_f32, FOCUS), StrokeKind::Inside);
    }
    pic.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!(
            "{}\nЩелчок — заменить · ПКМ — изменить порядок",
            p.path
        ));
    let caption = inner
        .with_min_y(img.bottom() + 5.)
        .with_max_y(inner.bottom() - 41.);
    widgets::clipped(ui, caption, "Эмоция", 12., MUTED);
    widgets::field(
        ui,
        key.with("label"),
        inner.with_min_y(inner.bottom() - 36.),
        &mut p.label,
        "Например, радость",
        1.,
        false,
    );
    let remove = ui.interact(
        caption.with_min_x(caption.right() - 30.),
        // A new occupant of this slot must not inherit the red hover or a pending click.
        key.with(("remove", &p.path, count)),
        Sense::click(),
    );
    let hint = format!("Убрать портрет {} из персонажа", index + 1);
    if portrait_action(ui, remove, Icon::Trash, &hint, theme::ERROR) {
        *change = Some(Edit::Remove(index));
    }
}

pub(super) fn show(ui: &mut Ui, tab: &mut StoryTab, assets: &mut Assets) {
    let Content::Character(c) = &tab.content else {
        return;
    };
    let mut next = c.clone();
    let mut change = None;
    let area = ui.max_rect();
    let time = ui.input(|i| i.time as f32);
    widgets::gradient(ui, area, 0., theme::WELL_STOPS);
    effects::paint_stars(ui.painter(), area, time, effects::StarPanel::Space);
    effects::narrative::canvas(ui.painter(), area, Vec2::ZERO, 1., time);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
    let bg = ui.interact(area, ui.scope_id().with("drop"), Sense::hover());
    let motion = PortraitMotion::active(ui, tab);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            layout_character(ui, area, &mut next, assets, &mut change, motion);
        });
    if let Some(path) = bg.dnd_release_payload::<PathBuf>()
        && files::is_image(&path)
    {
        change = Some(Edit::Choose(None, portable(&path)));
    }
    if *c != next {
        tab.edit(ui.ctx());
        tab.content = Content::Character(next);
    }
    if let Some(change) = change {
        apply(ui, tab, change);
    }
}

pub(super) fn picker(ui: &Ui, tab: &mut StoryTab, assets: &mut Assets, index: Option<usize>) {
    let key = ui.scope_id().with(("images", tab.id, index));
    let saved = ui.data_mut(|m| m.remove_temp::<(String, usize)>(key));
    let fresh = saved.is_none();
    let (mut query, mut cursor) = saved.unwrap_or_default();
    let mut choice = None;
    let title = if index.is_some() {
        "Заменить портрет"
    } else {
        "Добавить портрет"
    };
    let (_, closed) = widgets::modal(ui, key, title, |ui| {
        let id = key.with("filter");
        let [up, down, enter] = widgets::list_keys(ui, id);
        let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
        let search = widgets::search(ui, id, rect, &mut query, "Найти по имени или папке");
        if fresh {
            search.request_focus();
        }
        if search.changed() {
            cursor = 0;
        }
        let needle = widgets::normalized(&query);
        let files: Vec<_> = assets
            .entries
            .iter()
            .filter(|e| {
                if e.directory || !files::is_image(&e.path) {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                let path = widgets::normalized(&e.path.to_string_lossy());
                needle.split_whitespace().all(|w| path.contains(w))
            })
            .collect();
        if files.is_empty() {
            let message = if needle.is_empty() {
                "Добавьте PNG, JPG или WebP в ассеты проекта через файловый менеджер."
            } else {
                "Изображения не найдены. Попробуйте другое имя."
            };
            ui.colored_label(MUTED, message);
            return;
        }
        if up {
            cursor = cursor.saturating_sub(1);
        }
        if down {
            cursor += 1;
        }
        cursor = cursor.min(files.len() - 1);
        if enter {
            choice = Some(portable(&files[cursor].path));
        }
        ui.spacing_mut().item_spacing.y = 2.;
        egui::ScrollArea::vertical()
            .id_salt("images")
            .max_height(ui.available_height().clamp(52., 390.))
            .auto_shrink([false, true])
            .show_rows(ui, 52., files.len(), |ui, range| {
                if fresh || search.changed() || up || down {
                    widgets::reveal_row(ui, range.start, cursor, 52.);
                }
                for i in range {
                    let file = &files[i].path;
                    let path = portable(file);
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    let (rect, r) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 52.), Sense::click());
                    let active = search.has_focus() && i == cursor;
                    if active {
                        ui.painter().rect_filled(rect, 7., theme::HOVER);
                    }
                    widgets::plate(ui, &r, 7., false);
                    let avatar = Rect::from_center_size(
                        rect.left_center() + vec2(26., 0.),
                        Vec2::splat(42.),
                    );
                    image(ui, avatar, assets, &path);
                    let line = rect
                        .shrink2(vec2(0., 5.))
                        .with_min_x(rect.left() + 58.)
                        .with_max_x(rect.right() - 32.);
                    let title =
                        if let Some(parent) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
                            widgets::clipped(
                                ui,
                                line.with_min_y(line.center().y),
                                &portable(parent),
                                12.,
                                MUTED,
                            );
                            line.with_max_y(line.center().y)
                        } else {
                            line
                        };
                    widgets::clipped_font(ui, title, &name, widgets::strong(13.), TEXT);
                    if active || r.hovered() {
                        icon::paint(
                            ui,
                            Icon::Forward,
                            FOCUS,
                            rect.right_center() - vec2(16., 0.),
                            15.,
                        );
                    }
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), &path)
                    });
                    if r.on_hover_text(&path).clicked() {
                        choice = Some(path);
                    }
                }
            });
    });
    if closed || choice.is_some() {
        tab.popup = None;
        if let Some(path) = choice {
            apply(ui, tab, Edit::Choose(index, path));
        }
    } else {
        ui.data_mut(|m| m.insert_temp(key, (query, cursor)));
    }
}

fn layout_character(
    ui: &mut Ui,
    area: Rect,
    next: &mut Character,
    assets: &mut Assets,
    change: &mut Option<Edit>,
    motion: Option<(Transition, f32)>,
) {
    let compact = area.width() < 640.;
    let pad = if compact { 14. } else { 24. };
    let width = (area.width() - 2. * pad).clamp(320., 980.);
    let left = area.center().x - width * 0.5;
    let top = ui.next_widget_position().y + pad;
    let profile = Rect::from_min_size(
        pos2(left, top),
        vec2(width, if compact { 178. } else { 224. }),
    );
    dossier(ui, profile, next, assets, change);
    let y = profile.bottom() + if compact { 12. } else { 22. };
    let count = next.portraits.len();
    let head = Rect::from_min_size(pos2(left, y), vec2(width, 32.));
    let title = if count > 0 {
        format!("Портреты и эмоции  ·  {count}")
    } else {
        "Портреты и эмоции".to_owned()
    };
    let label = if width < 460. {
        "+ Добавить"
    } else {
        "+ Добавить портрет"
    };
    let add = head.with_min_x(head.right() - widgets::width(ui, label, 13.));
    widgets::clipped_font(
        ui,
        head.with_max_x(add.left() - 10.),
        &title,
        widgets::strong(if compact { 16. } else { 18. }),
        TEXT,
    );
    if button(ui, ui.scope_id().with("add"), add, label, count == 0) {
        *change = Some(Edit::Browse(None));
    }
    let hint = if count == 0 {
        "Перетащите изображение сюда или выберите его в проекте. Первый портрет станет основным."
    } else {
        "Для каждой реплики можно выбрать своё выражение лица."
    };
    let guide = ui.painter().layout(
        hint.to_owned(),
        egui::FontId::proportional(13.),
        MUTED,
        width,
    );
    let gallery = head.bottom() + guide.size().y + 18.;
    ui.painter()
        .galley(head.left_bottom() + vec2(0., 4.), guide, MUTED);
    let gap = 14.;
    let cols = ((width + gap) / 222.).floor().max(1.) as usize;
    let w = (width + gap) / cols as f32 - gap;
    let height = if compact { 244. } else { 306. };
    let slot = |i: usize| {
        let min = pos2(
            left + (i % cols) as f32 * (w + gap),
            gallery + (i / cols) as f32 * (height + gap),
        );
        Rect::from_min_size(min, vec2(w, height))
    };
    let mut first = count;
    let mut slide = 1.;
    let mut arrival = None;
    if let Some((
        Transition::Remove {
            index,
            mut portrait,
        },
        t,
    )) = motion
    {
        first = index;
        transition_tile(
            ui,
            slot(index),
            &mut portrait,
            index,
            count + 1,
            assets,
            PortraitEffect::Dust(t),
        );
        let u = egui::remap_clamp(t, 0.62..=1., 0.0..=1.0);
        slide = u * u * (3. - 2. * u);
    } else if let Some((Transition::Add, t)) = motion {
        arrival = Some(t);
    }
    let opacity = ui.opacity();
    for (i, p) in next.portraits.iter_mut().enumerate() {
        let mut rect = slot(i);
        if i + 1 == count
            && let Some(phase) = arrival
        {
            if phase == 0. {
                ui.scroll_to_rect(rect, None);
                // Decode dropped images during the eclipse.
                assets
                    .images
                    .image(ui.ctx(), assets.root, Path::new(&p.path), Kind::Image, None);
            }
            transition_tile(
                ui,
                rect,
                p,
                i,
                count,
                assets,
                PortraitEffect::Eclipse(phase),
            );
            continue;
        }
        if i >= first {
            let from = slot(i + 1);
            if cols > 1 && from.top() != rect.top() {
                // Crossfade at a row break instead of flying across unrelated controls.
                if slide < 0.5 {
                    rect = from;
                }
                ui.set_opacity(opacity * (2. * slide - 1.).abs());
            } else {
                rect = rect.translate((from.min - rect.min) * (1. - slide));
            }
        }
        tile(ui, rect, p, i, count, assets, change);
        ui.set_opacity(opacity);
    }
    let rows = count.div_ceil(cols) as f32;
    let extra = if slide < 1. && count.is_multiple_of(cols) {
        1. - slide
    } else {
        0.
    };
    let bottom = gallery + (rows + extra) * (height + gap);
    ui.set_min_height(bottom - top + 2. * pad);
}

// Hidden controls must not take clicks while the shader is covering them.
fn transition_tile(
    ui: &mut Ui,
    rect: Rect,
    portrait: &mut Portrait,
    index: usize,
    count: usize,
    assets: &mut Assets,
    effect: PortraitEffect,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let opacity = match effect {
        PortraitEffect::Dust(t) => 1. - egui::remap_clamp(t, 0.42..=0.68, 0.0..=1.0),
        PortraitEffect::Eclipse(t) => egui::remap_clamp(t, 0.31..=0.48, 0.0..=1.0),
    };
    if opacity > 0. {
        let mut ghost = ui.new_child(
            UiBuilder::new()
                .id_salt("portrait-transition")
                .max_rect(rect)
                .disabled(),
        );
        ghost.set_opacity(ui.opacity() * opacity);
        tile(&mut ghost, rect, portrait, index, count, assets, &mut None);
    }
    effects::narrative::portrait(ui.painter(), rect, effect, ui.opacity());
    if let PortraitEffect::Eclipse(t) = effect
        && ui.is_enabled()
        && !egui::Popup::is_any_open(ui.ctx())
    {
        effects::narrative::PortraitLens::request(ui, rect, t);
    }
}
