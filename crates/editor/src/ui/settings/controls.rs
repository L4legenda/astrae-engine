use crate::{
    components::{
        button::Button,
        focus, icon,
        input::TextInput,
        surface::{Effect, Surface},
        text::{self, TextWrap},
    },
    mcp::inspect,
    theme::{ACTIVE, CHROME, EDGE, FOCUS, GOLD, Icon, MUTED, TEXT, WELL},
};
use egui::{
    Align2, Color32, FontId, Id, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, vec2,
};
use std::ops::RangeInclusive;

pub(super) fn caption(ui: &mut Ui, title: &str) -> Response {
    ui.label(RichText::new(title).size(13.).color(TEXT))
}

pub(super) fn hint(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).size(12.).color(MUTED));
}

pub(super) fn input(ui: &mut Ui, key: &str, label: &str, value: &mut String, placeholder: &str) {
    let caption = caption(ui, label);
    let field = ui
        .add(TextInput::new(value, placeholder).id(ui.scope_id().with(key)))
        .labelled_by(caption.id);
    focus::ring(ui, &field);
    inspect::response(ui, format_args!("modal.settings.{key}"), "input", &field);
}

/// Keep the drive and the file or folder visible even for deeply nested projects.
fn paint_path(ui: &Ui, body: Rect, path: &str, color: Color32) -> bool {
    let font = FontId::proportional(13.);
    let line = ui
        .painter()
        .layout_no_wrap(path.to_owned(), font.clone(), color);
    let clipped = line.size().x > body.width();
    let line = if clipped && let Some(row) = line.rows.first() {
        let room = (body.width() - text::size(ui, "…", 13.).x - 3.).max(0.);
        let leading = row
            .glyphs
            .partition_point(|g| g.pos.x + g.advance_width <= room * 0.38);
        let trailing = row
            .glyphs
            .partition_point(|g| g.pos.x < line.size().x - room * 0.62);
        let prefix: String = path.chars().take(leading).collect();
        let suffix: String = path.chars().skip(trailing).collect();
        // Prefer whole components. A single long name still keeps its extension.
        let prefix = prefix
            .rfind(['/', '\\'])
            .map_or(prefix.as_str(), |i| &prefix[..=i]);
        let suffix = suffix
            .find(['/', '\\'])
            .map_or(suffix.as_str(), |i| &suffix[i..]);
        ui.painter()
            .layout_no_wrap(format!("{prefix}…{suffix}"), font, color)
    } else {
        line
    };
    ui.painter_at(body).galley(
        body.left_center() - vec2(0., line.size().y * 0.5),
        line,
        color,
    );
    clipped
}

pub(super) fn path(ui: &mut Ui, key: &str, title: &str, path: &std::path::Path) {
    caption(ui, title);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
    ui.painter().rect_filled(r, 6., CHROME);
    icon::paint(
        ui,
        Icon::Folder,
        FOCUS,
        r.left_center() + vec2(19., 0.),
        16.,
    );
    let value = path.to_string_lossy();
    #[cfg(windows)]
    let value = match value.strip_prefix(r"\\?\") {
        Some(rest) => rest
            .strip_prefix(r"UNC\")
            .map_or_else(|| rest.into(), |s| format!(r"\\{s}").into()),
        None => value,
    };
    let body = Rect::from_min_max(r.min + vec2(36., 0.), r.max - vec2(45., 0.));
    if paint_path(ui, body, &value, TEXT) {
        ui.interact(body, ui.scope_id().with(("path", key)), Sense::hover())
            .on_hover_text(value.as_ref());
    }
    let copy = Button::flat_icon(Icon::Copy, "Скопировать путь")
        .icon_size(15.)
        .show_at(
            ui,
            Rect::from_center_size(r.right_center() - vec2(20., 0.), vec2(30., 28.)),
            key,
        );
    inspect::response(ui, format_args!("modal.settings.{key}"), "button", &copy);
    if copy.clicked() && !inspect::synthetic() {
        ui.ctx().copy_text(value.into_owned());
    }
}

pub(super) fn toggle(ui: &mut Ui, key: &str, label: &str, value: &mut bool) {
    let (r, mut response) = ui.allocate_exact_size(vec2(ui.available_width(), 33.), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(Role::CheckBox, response.enabled(), *value, label));
    inspect::response(
        ui,
        format_args!("modal.settings.{key}"),
        "toggle",
        &response,
    );
    Surface::new(6.)
        .effect(Effect::Editor { strength: 0.7 })
        .paint(ui, &response);
    let line = Rect::from_min_max(r.min + vec2(5., 0.), r.max - vec2(48., 0.));
    text::paint(ui, line, label, 13., TEXT, TextWrap::SingleLine);
    let track = Rect::from_center_size(r.right_center() - vec2(23., 0.), vec2(35., 19.));
    let progress = ui.ctx().animate_bool_with_time(response.id, *value, 0.13);
    let p = ui.painter();
    p.rect_filled(track, 10., if *value { GOLD } else { EDGE });
    p.circle_filled(
        track.left_center() + vec2(9.5 + 16. * progress, 0.),
        6.5,
        if *value { WELL } else { TEXT },
    );
    if line.width() < text::size(ui, label, 13.).x {
        response.on_hover_text(label);
    }
}

pub(super) fn segments<T: PartialEq + Copy>(
    ui: &mut Ui,
    key: &str,
    value: &mut T,
    choices: &[(T, &str, Icon)],
) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
    ui.painter().rect_filled(r, 7., WELL);
    ui.painter()
        .rect_stroke(r, 7., Stroke::new(1.0_f32, EDGE), StrokeKind::Inside);
    let w = (r.width() - 4.) / choices.len() as f32;
    let labels = choices
        .iter()
        .all(|(_, name, _)| text::size(ui, name, 13.).x + 12. <= w);
    let icons = !labels
        || choices
            .iter()
            .all(|(_, name, _)| text::size(ui, name, 13.).x + 35. <= w);
    for (i, &(option, name, glyph)) in choices.iter().enumerate() {
        let part = Rect::from_min_size(r.min + vec2(2. + w * i as f32, 2.), vec2(w, 32.));
        let resp = ui.interact(part, ui.scope_id().with((key, i)), Sense::click());
        if resp.clicked() {
            *value = option;
        }
        let selected = *value == option;
        resp.widget_info(|| {
            WidgetInfo::selected(Role::RadioButton, resp.enabled(), selected, name)
        });
        inspect::response(
            ui,
            format_args!("modal.settings.{key}.{i}"),
            "option",
            &resp,
        );
        Surface::new(5.)
            .selected(selected)
            .selected_style(ACTIVE, Stroke::new(1.0_f32, GOLD.gamma_multiply(0.6)))
            .effect(Effect::Editor { strength: 0.8 })
            .paint(ui, &resp);
        let color = if selected { FOCUS } else { TEXT };
        if icons {
            let delta = if labels {
                (text::size(ui, name, 13.).x + 6.) * 0.5
            } else {
                0.
            };
            icon::paint(ui, glyph, color, part.center() - vec2(delta, 0.), 15.);
        }
        if labels {
            ui.painter().text(
                part.center() + vec2(if icons { 10. } else { 0. }, 0.),
                Align2::CENTER_CENTER,
                name,
                FontId::proportional(13.),
                color,
            );
        } else {
            resp.on_hover_text(name);
        }
    }
}

pub(super) fn number<N: egui::emath::Numeric>(
    ui: &mut Ui,
    key: &str,
    title: &str,
    value: &mut N,
    range: RangeInclusive<N>,
    speed: f64,
    precision: usize,
) {
    let label = caption(ui, title);
    let field = ui
        .add_sized(
            [ui.available_width(), 34.],
            crate::components::number::value(value, range, speed, |v| v.max_decimals(precision)),
        )
        .labelled_by(label.id);
    focus::ring(ui, &field);
    inspect::response(ui, format_args!("modal.settings.{key}"), "number", &field);
}

pub(super) fn field_button(
    ui: &Ui,
    slot: Rect,
    key: &str,
    label: &str,
    icon_: impl Into<Option<Icon>>,
) -> Response {
    let response = ui.interact(slot, ui.scope_id().with(key), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, response.enabled(), label));
    inspect::response(
        ui,
        format_args!("modal.settings.{key}"),
        "combobox",
        &response,
    );
    let painter = ui.painter();
    painter.rect_filled(slot, 6., WELL);
    painter.rect_stroke(slot, 6., Stroke::new(1.0_f32, EDGE), StrokeKind::Inside);
    Surface::new(6.)
        .effect(Effect::Editor { strength: 0.9 })
        .paint(ui, &response);
    let icon = icon_.into();
    if let Some(icon) = icon {
        icon::paint(ui, icon, FOCUS, slot.left_center() + vec2(18., 0.), 16.);
    }
    icon::paint(
        ui,
        Icon::Down,
        MUTED,
        slot.right_center() - vec2(17., 0.),
        15.,
    );
    let inset = if icon.is_some() { 34. } else { 10. };
    let body = Rect::from_min_max(slot.min + vec2(inset, 0.), slot.max - vec2(29., 0.));
    if paint_path(ui, body, label, TEXT) {
        response.on_hover_text(label)
    } else {
        response
    }
}

pub(super) fn item(
    ui: &mut Ui,
    key: Id,
    name: &str,
    selected: bool,
    inspect_id: impl std::fmt::Display,
) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
    let resp = ui.interact(r, key, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, resp.enabled(), selected, name));
    inspect::response(ui, inspect_id, "option", &resp);
    Surface::new(5.)
        .active(selected)
        .effect(Effect::Editor { strength: 0.8 })
        .paint(ui, &resp);
    if selected {
        icon::paint(ui, Icon::Check, FOCUS, r.left_center() + vec2(13., 0.), 15.);
    }
    let body = Rect::from_min_max(r.min + vec2(27., 0.), r.max - vec2(5., 0.));
    if paint_path(ui, body, name, if selected { FOCUS } else { TEXT }) {
        resp.on_hover_text(name).clicked()
    } else {
        resp.clicked()
    }
}
