use super::*;
use crate::components::input::{self, SearchStyle};

const GROUPS: [Option<Kind>; 6] = [
    None,
    Some(Kind::Interface),
    Some(Kind::Dialogue),
    Some(Kind::Answer),
    Some(Kind::Character),
    Some(Kind::Data),
];
const FILTERS: [(Filter, &str); 4] = [
    (Filter::All, "Все строки"),
    (Filter::Missing, "Без перевода"),
    (Filter::Review, "Проверить"),
    (Filter::Ready, "Готово"),
];

fn filters(ui: &mut Ui, ws: &mut Workspace) {
    let width = ui.available_width();
    let search = ui.allocate_space(vec2(width, 36.)).1;
    let id = ui.scope_id().with("search");
    let field = input::search(
        ui,
        search,
        &mut ws.query,
        "Найти текст, ключ или файл",
        id,
        SearchStyle::Manager,
    );
    inspect::response(ui, "translations.search", "input", &field.response);
    if ui.is_enabled()
        && ws.form.is_none()
        && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F))
    {
        field.response.request_focus();
    }
    let rect = ui.allocate_space(vec2(width, 32.)).1;
    let left = rect.with_max_x(rect.center().x - 3.);
    let right = rect.with_min_x(rect.center().x + 3.);
    let mut changed = field.changed || field.cleared;
    let active = GROUPS
        .iter()
        .position(|&k| k == ws.kind)
        .unwrap_or_default();
    if let Some(i) = selector(
        ui,
        left,
        "translations.kind",
        Icon::Layer,
        active,
        GROUPS
            .iter()
            .map(|k| k.map(|v| kind(v).0).unwrap_or("Все разделы")),
    ) && i != active
    {
        ws.kind = GROUPS[i];
        changed = true;
    }
    let active = FILTERS
        .iter()
        .position(|&(filter, _)| filter == ws.filter)
        .unwrap_or_default();
    if let Some(i) = selector(
        ui,
        right,
        "translations.filter",
        Icon::Filter,
        active,
        FILTERS.iter().map(|&(_, name)| name),
    ) && i != active
    {
        ws.filter = FILTERS[i].0;
        changed = true;
    }
    if changed {
        ws.ensure_visible();
    }
}

fn selection(ui: &mut Ui, ws: &mut Workspace, count: usize) {
    let r = ui.allocate_space(vec2(ui.available_width(), 23.)).1;
    let reset = r.with_min_x(r.right() - 92.);
    text::paint(
        ui,
        r.with_max_x(reset.left() - 4.),
        &format!("В списке · {count}"),
        12.,
        MUTED,
        TextWrap::SingleLine,
    );
    if action(
        ui,
        reset,
        "reset",
        Button::action("Сбросить").tooltip("Очистить поиск и фильтры"),
    ) {
        ws.kind = None;
        ws.filter = Filter::All;
        ws.query.clear();
        ws.ensure_visible();
    }
}

pub(super) fn show(parent: &mut Ui, area: Rect, ws: &mut Workspace) {
    parent.painter().rect_filled(area.shrink(1.), 0., CHROME);
    parent
        .painter()
        .vline(area.right(), area.y_range(), Stroke::new(1., EDGE));
    let mut region = region::top_down(parent, "translation-list", area.shrink(10.));
    let ui = &mut region;
    ui.spacing_mut().item_spacing.y = 7.;
    filters(ui, ws);
    let visible = ws.visible();
    ui.spacing_mut().item_spacing.y = 2.;
    if ws.kind.is_some() || ws.filter != Filter::All || !ws.query.is_empty() {
        selection(ui, ws, visible.len());
    }
    if visible.is_empty() {
        let label = if ws.rows.is_empty() {
            "Добавьте строку интерфейса или создайте диалог в проекте"
        } else if !ws.has_matches() {
            "Ничего не найдено. Измените запрос или раздел."
        } else if ws.filter == Filter::Missing {
            "Здесь нет строк без перевода"
        } else if ws.filter == Filter::Review {
            "Здесь нет строк для проверки"
        } else {
            "Нет строк с такими фильтрами"
        };
        ui.add_space(6.);
        ui.add(egui::Label::new(RichText::new(label).color(MUTED)).wrap());
        return;
    }
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("rows")
        .auto_shrink([false, false]);
    let h = if area.height() < 400. { 48. } else { 56. };
    if std::mem::take(&mut ws.reveal)
        && let Some(pos) = visible.iter().position(|&i| Some(i) == ws.selected)
    {
        let top = pos as f32 * (h + 2.);
        let offset = egui::scroll_area::State::load(ui.ctx(), ui.make_persistent_id("rows"))
            .map_or(0., |state| state.clamped_offset().y);
        scroll = scroll.vertical_scroll_offset(
            offset.clamp((top + h - ui.available_height()).clamp(0., top), top),
        );
    }
    scroll.show_rows(ui, h, visible.len(), |ui, range| {
        for pos in range {
            let i = visible[pos];
            let row = &ws.rows[i];
            let selected = Some(i) == ws.selected;
            let (_, r) = ui.allocate_space(vec2(ui.available_width(), h));
            let response = ui.interact(r, ui.scope_id().with(&row.key), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    response.enabled(),
                    selected,
                    &row.original,
                )
            });
            inspect::response(
                ui,
                format_args!("translations.row.{i}"),
                "button",
                &response,
            );
            if selected || response.hovered() || response.has_focus() {
                ui.painter()
                    .rect_filled(r, 6., if selected { ACTIVE } else { HOVER });
            }
            if selected {
                let line = r.shrink2(vec2(0., 5.)).with_max_x(r.left() + 3.);
                ui.painter().rect_filled(line, 2., FOCUS);
            }
            let state = ws.status(i);
            let (hint, color) = status(state);
            let title = r.shrink2(vec2(10., 0.)).with_min_x(r.left() + 32.);
            let top = title.with_min_y(r.top() + 5.).with_max_y(r.center().y);
            let at = egui::pos2(r.left() + 16., top.center().y);
            match state {
                Status::Ready => icon::paint(ui, Icon::Check, color, at, 16.),
                Status::Missing => {
                    ui.painter().circle_stroke(at, 5., Stroke::new(1.3, color));
                }
                Status::Review | Status::Invalid => icon::paint(ui, Icon::Alert, color, at, 15.),
            }
            text::paint(
                ui,
                top,
                &row.original.replace(['\r', '\n'], " "),
                14.,
                if selected { FOCUS } else { TEXT },
                TextWrap::SingleLine,
            );
            let bottom = title.with_min_y(r.center().y).with_max_y(r.bottom() - 5.);
            let sub = match state {
                Status::Ready => ws.text(row),
                Status::Missing if ws.language().is_none() => &row.label,
                _ => hint,
            };
            text::paint(
                ui,
                bottom,
                &sub.replace(['\r', '\n'], " "),
                12.,
                if matches!(state, Status::Review | Status::Invalid) {
                    color
                } else {
                    MUTED
                },
                TextWrap::SingleLine,
            );
            if response
                .on_hover_text(format!("{hint} · {}\n{}", row.label, row.path))
                .clicked()
            {
                ws.select(Some(i));
                ws.compact_detail = true;
                ws.focus = true;
                ws.reveal = true;
            }
        }
    });
}
