//! Character dossier and portrait gallery used by the dialogue editor.
use super::*;
use crate::{components::icon, effects};
use astrae_dialogue::Portrait;
use egui::{Align2, Id, Sense, StrokeKind, Vec2, pos2, vec2};

enum Edit {
    Browse(Option<usize>),
    Choose(Option<usize>, String),
    Remove(usize),
    Swap(usize, usize),
}

fn apply(tab: &mut StoryTab, change: Edit) {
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
        }
        Edit::Choose(Some(i), path) => {
            c.portraits[i].path = path;
            c.portraits[i].uid = None;
        }
        Edit::Remove(i) => {
            c.portraits.remove(i);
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
    if let Some(texture) = assets
        .images
        .image(ui.ctx(), assets.root, Path::new(path), Kind::Image)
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
    widgets::name(
        ui,
        ui.scope_id().with("name"),
        line(21., field),
        &mut c.name,
    );
    let top = field + if compact { 29. } else { 35. };
    widgets::clipped(ui, line(top, 15.), "Описание", 12., MUTED);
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
    let star = head.with_max_x(head.right() - 64.);
    let ink = if index == 0 { FOCUS } else { MUTED };
    if index != 0 {
        let r = ui.interact(star, key.with("main"), Sense::click());
        widgets::plate(ui, &r, 6., false);
        let hint = "Сделать основным · поменять местами с первым портретом";
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), hint));
        if r.on_hover_text(hint).clicked() {
            *change = Some(Edit::Swap(index, 0));
        }
    }
    icon::paint(ui, Icon::Star, ink, star.left_center() + vec2(12., 0.), 15.);
    let label = if index == 0 {
        "Основной"
    } else if star.width() >= 142. {
        "Сделать основным"
    } else {
        "Назначить"
    };
    widgets::clipped(ui, star.with_min_x(star.left() + 25.), label, 12., ink);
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
        widgets::glyph(ui, &r, symbol, hint, false, 1.);
        if r.on_hover_text(hint).clicked() {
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
        key.with("remove"),
        Sense::click(),
    );
    let hint = format!("Убрать портрет {} из персонажа", index + 1);
    widgets::glyph(ui, &remove, Icon::Trash, &hint, false, 1.);
    if remove.on_hover_text(hint).clicked() {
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
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            layout_character(ui, area, &mut next, assets, &mut change);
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
        apply(tab, change);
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
            apply(tab, Edit::Choose(index, path));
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
    for (i, p) in next.portraits.iter_mut().enumerate() {
        let min = pos2(
            left + (i % cols) as f32 * (w + gap),
            gallery + (i / cols) as f32 * (height + gap),
        );
        tile(
            ui,
            Rect::from_min_size(min, vec2(w, height)),
            p,
            i,
            count,
            assets,
            change,
        );
    }
    let bottom = gallery + count.div_ceil(cols) as f32 * (height + gap);
    ui.set_min_height(bottom - top + 2. * pad);
}
