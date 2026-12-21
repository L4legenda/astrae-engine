//! Common inspector rows. Reserve a constant reset gutter so values stay
//! aligned while a drag changes a property away from its default.
use super::super::outliner::{button_info, row_surface};
use crate::{
    components::{
        button::Button,
        color::edit_color,
        icon,
        input::{self, SearchStyle},
        menu, number as numeric, region,
        text::{self, TextWrap},
    },
    theme::{ACTIVE, CHROME, EDGE, FOCUS, GOLD, HOVER, Icon, MUTED, TEXT, VIEW_AXES, WELL},
};
use egui::{
    Align, Frame, Layout, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use std::{ops::RangeInclusive, path::Path};

pub(super) const HEIGHT: f32 = 27.;
const GUTTER: f32 = 25.;

pub(super) fn style(ui: &mut Ui) {
    ui.spacing_mut().item_spacing = vec2(5., 4.);
    ui.spacing_mut().interact_size = vec2(32., HEIGHT);
    ui.spacing_mut().button_padding = vec2(6., 3.);
    let widgets = &mut ui.visuals_mut().widgets;
    for (look, fill, edge) in [
        (&mut widgets.inactive, WELL, EDGE),
        (&mut widgets.hovered, HOVER, MUTED),
        (&mut widgets.active, ACTIVE, FOCUS),
    ] {
        look.bg_fill = fill;
        look.weak_bg_fill = fill;
        look.bg_stroke = Stroke::new(1., edge);
        look.fg_stroke.color = TEXT;
        look.corner_radius = 5.into();
        look.expansion = 0.;
    }
}

pub(super) fn section(
    ui: &mut Ui,
    name: &str,
    keywords: &str,
    query: &str,
    open: bool,
    fields: impl FnOnce(&mut Ui),
) -> bool {
    group(ui, name, keywords, query, open, None, fields)
}

pub(super) fn feature(
    ui: &mut Ui,
    name: &str,
    keywords: &str,
    query: &str,
    enabled: &mut bool,
    fields: impl FnOnce(&mut Ui),
) -> bool {
    group(ui, name, keywords, query, true, Some(enabled), fields)
}

fn group(
    ui: &mut Ui,
    name: &str,
    keywords: &str,
    query: &str,
    open: bool,
    mut enabled: Option<&mut bool>,
    fields: impl FnOnce(&mut Ui),
) -> bool {
    if !matches_query(name, keywords, query) {
        return false;
    }
    ui.push_id(name, |ui| {
        let key = ui.scope_id().with("expanded");
        let mut reveal = ui
            .data(|d| d.get_temp::<bool>(key))
            .unwrap_or(open && enabled.as_deref().copied().unwrap_or(true));
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.), Sense::hover());
        ui.painter().rect_filled(rect, 5., CHROME);
        let mut title = rect;
        if let Some(value) = &mut enabled {
            let hit = rect.with_min_x(rect.right() - 45.);
            let response = ui
                .interact(hit, key.with("switch"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                **value = !**value;
                reveal = **value;
                ui.data_mut(|d| d.insert_temp(key, reveal));
            }
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Switch, response.enabled(), **value, name)
            });
            switch(ui, hit.with_max_x(hit.right() - 5.), &response, **value);
            title.max.x = hit.left();
        }
        let response = ui
            .interact(title, key, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            if let Some(value) = &mut enabled
                && !**value
            {
                **value = true;
                reveal = true;
            } else if query.is_empty() {
                reveal = !reveal;
            }
            ui.data_mut(|d| d.insert_temp(key, reveal));
        }
        reveal |= !query.is_empty();
        row_surface(ui, &response, 5., None, false);
        icon::paint(
            ui,
            if reveal { Icon::Down } else { Icon::Forward },
            if response.hovered() { FOCUS } else { MUTED },
            rect.left_center() + vec2(13., 0.),
            13.,
        );
        let label = title.with_min_x(title.left() + 26.);
        let active = enabled.as_deref().copied().unwrap_or(true);
        text::paint(
            ui,
            label,
            name,
            13.,
            if active { TEXT } else { MUTED },
            TextWrap::SingleLine,
        );
        button_info(&response, name);
        if let Some(tip) = hint(name) {
            response.on_hover_text(tip);
        } else if text::size(ui, name, 13.).x > label.width() {
            response.on_hover_text(name);
        }
        if reveal {
            Frame::new()
                .inner_margin(egui::Margin::symmetric(4, 2))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    if active {
                        fields(ui);
                    } else {
                        note(ui, "Включите параметр справа, чтобы настроить его.");
                    }
                });
        }
    });
    true
}

pub(super) fn matches_query(name: &str, keywords: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let haystack = format!("{} {keywords}", name.to_lowercase()).replace('ё', "е");
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.replace('ё', "е")))
}

pub(super) fn field<T: PartialEq>(
    ui: &mut Ui,
    name: &str,
    value: &mut T,
    default: Option<T>,
    draw: impl FnOnce(&mut Ui, &mut T),
) {
    let width = ui.available_width();
    let (bounds, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let label_width = (width * 0.43).clamp(82., 175.).min((width - 124.).max(54.));
    let label = bounds.with_max_x(bounds.left() + label_width);
    let edit = Rect::from_min_max(
        label.right_top() + vec2(5., 0.),
        bounds.right_bottom() - vec2(GUTTER, 0.),
    );
    let changed = default.as_ref().is_some_and(|v| v != value);
    let mut inner = region::region(ui, name, edit, Layout::left_to_right(Align::Center));
    let title = ui.interact(label, inner.scope_id().with("title"), Sense::hover());
    text::paint(
        ui,
        label,
        name,
        12.5,
        if changed { TEXT } else { MUTED },
        TextWrap::SingleLine,
    );
    title.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, name));
    if let Some(tip) = hint(name) {
        title.on_hover_text(tip);
    } else if text::size(ui, name, 12.5).x > label.width() {
        title.on_hover_text(name);
    }
    if edit.is_positive() {
        draw(&mut inner, value);
    }
    if let Some(initial) = default
        && *value != initial
        && reset(ui, name, bounds)
    {
        *value = initial;
    }
}

fn reset(ui: &Ui, name: &str, bounds: Rect) -> bool {
    Button::flat_icon(Icon::Undo, &format!("Сбросить «{name}»"))
        .icon_size(13.)
        .tint(MUTED)
        .show_at(
            ui,
            bounds.with_min_x(bounds.right() - GUTTER + 2.),
            ("reset", name),
        )
        .clicked()
}

fn drag(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    speed: f32,
    range: RangeInclusive<f32>,
) -> Response {
    let width = ui.available_width();
    let response = ui.add_sized(
        [width, HEIGHT],
        numeric::inspector(value, range, speed.into(), |v| {
            v.max_decimals(4).custom_formatter(|n, decimals| {
                // Quaternion decomposition can produce negative zero. Make
                // the display consistent without editing the underlying value.
                let number = if n == 0. { 0. } else { n };
                if number.abs() >= 10_000_000. || (number != 0. && number.abs() < 0.0001) {
                    format!("{number:.2e}")
                } else {
                    egui::emath::format_with_decimals_in_range(number, decimals)
                }
            })
        }),
    );
    response.widget_info(|| egui::WidgetInfo {
        label: Some(name.into()),
        ..egui::WidgetInfo::drag_value(response.enabled(), *value as f64)
    });
    response
}

pub(super) fn number(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    initial: f32,
    speed: f32,
    range: RangeInclusive<f32>,
) {
    let initial = initial.clamp(*range.start(), *range.end());
    field(ui, name, value, Some(initial), |ui, value| {
        let normalized = range == (0. ..=1.);
        let response = drag(ui, name, value, speed, range);
        if normalized && !response.has_focus() {
            let rect = response.rect.shrink2(vec2(5., 3.));
            let line = rect.bottom();
            ui.painter()
                .hline(rect.x_range(), line, Stroke::new(1.5, EDGE));
            ui.painter().hline(
                rect.left()..=rect.left() + rect.width() * value.clamp(0., 1.),
                line,
                Stroke::new(1.5, if response.hovered() { FOCUS } else { GOLD }),
            );
        }
    });
}

pub(super) fn unit(ui: &mut Ui, name: &str, value: &mut f32, initial: f32) {
    number(ui, name, value, initial, 0.005, 0. ..=1.);
}

pub(super) fn integer<N: egui::emath::Numeric + PartialEq>(
    ui: &mut Ui,
    name: &str,
    value: &mut N,
    initial: N,
    range: RangeInclusive<N>,
) {
    field(ui, name, value, Some(initial), |ui, value| {
        let response = ui.add_sized(
            [ui.available_width(), HEIGHT],
            numeric::inspector(value, range, 0.2, |v| v),
        );
        response.widget_info(|| egui::WidgetInfo {
            label: Some(name.into()),
            ..egui::WidgetInfo::drag_value(response.enabled(), value.to_f64())
        });
    });
}

pub(super) fn vector(
    ui: &mut Ui,
    name: &str,
    values: &mut [f32; 3],
    initial: [f32; 3],
    speed: f32,
) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.), Sense::hover());
    text::paint(ui, row, name, 12.5, MUTED, TextWrap::SingleLine);
    if *values != initial && reset(ui, name, row) {
        *values = initial;
    }
    let (bounds, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let width = (bounds.width() - 8.) / 3.;
    for axis in 0..3 {
        let label = ["X", "Y", "Z"][axis];
        let rect = Rect::from_min_size(
            bounds.min + vec2(axis as f32 * (width + 4.), 0.),
            vec2(width, HEIGHT),
        );
        let input = rect.with_min_x(rect.left() + 16.);
        let mut child = region::region(
            ui,
            (name, axis),
            input,
            Layout::left_to_right(Align::Center),
        );
        ui.painter().rect_filled(rect, 5., WELL);
        let ink = VIEW_AXES[axis].lerp_to_gamma(TEXT, 0.22);
        text::paint(
            ui,
            rect.shrink2(vec2(5., 0.)),
            label,
            11.5,
            ink,
            TextWrap::SingleLine,
        );
        child.spacing_mut().button_padding.x = 2.;
        child.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
        let response = drag(
            &mut child,
            &format!("{name} · {label}"),
            &mut values[axis],
            speed,
            f32::MIN..=f32::MAX,
        );
        let stroke = if response.has_focus() || response.dragged() {
            FOCUS
        } else if response.hovered() {
            MUTED
        } else {
            EDGE
        };
        ui.painter()
            .rect_stroke(rect, 5., Stroke::new(1., stroke), StrokeKind::Inside);
    }
}

fn switch(ui: &Ui, rect: Rect, response: &Response, value: bool) -> Rect {
    let pill = Rect::from_center_size(rect.right_center() - vec2(17., 0.), vec2(34., 18.));
    let fill = if value {
        FOCUS
    } else if response.hovered() {
        HOVER
    } else {
        CHROME
    };
    let border = if response.has_focus() || response.hovered() {
        FOCUS
    } else if value {
        GOLD
    } else {
        MUTED
    };
    ui.painter()
        .rect(pill, 9., fill, Stroke::new(1., border), StrokeKind::Inside);
    ui.painter().circle_filled(
        pill.center() + vec2(if value { 8. } else { -8. }, 0.),
        6.,
        if value { WELL } else { MUTED },
    );
    pill
}

pub(super) fn toggle(ui: &mut Ui, name: &str, value: &mut bool, initial: bool) {
    let (bounds, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let rect = bounds.with_max_x(bounds.right() - GUTTER);
    let response = ui
        .interact(rect, ui.scope_id().with(name), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *value = !*value;
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, response.enabled(), *value, name)
    });
    let pill = switch(ui, rect, &response, *value);
    let label = rect.with_max_x(pill.left() - 5.);
    text::paint(
        ui,
        label,
        name,
        12.5,
        if *value || response.hovered() {
            TEXT
        } else {
            MUTED
        },
        TextWrap::SingleLine,
    );
    if text::size(ui, name, 12.5).x > label.width() {
        response.on_hover_text(name);
    }
    if *value != initial && reset(ui, name, bounds) {
        *value = initial;
    }
}

pub(super) fn edit_text(ui: &mut Ui, name: &str, value: &mut String, hint: &str) -> Response {
    let width = ui.available_width();
    let id = ui.scope_id().with(name);
    let focus = ui.memory(|m| m.has_focus(id));
    let frame = Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .fill(WELL)
        .corner_radius(5.)
        .stroke(Stroke::new(1., if focus { FOCUS } else { EDGE }));
    ui.add(
        egui::TextEdit::singleline(value)
            .id(id)
            .font(egui::FontId::proportional(12.5))
            .min_size(vec2(width, HEIGHT))
            .desired_width(width)
            .hint_text(hint)
            .frame(frame),
    )
}

pub(super) fn string(ui: &mut Ui, name: &str, value: &mut String, hint: &str) {
    field(ui, name, value, None, |ui, value| {
        edit_text(ui, name, value, hint);
    });
}

fn rgb_hex(value: [f32; 3]) -> String {
    let [r, g, b] = value.map(egui::ecolor::gamma_u8_from_linear_f32);
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn parse_hex(value: &str) -> Option<[f32; 3]> {
    let s = value.trim().trim_start_matches('#');
    if !s.is_ascii() || !matches!(s.len(), 3 | 6) {
        return None;
    }
    let digits = s.len() / 3;
    let mut rgb = [0.; 3];
    for (i, x) in rgb.iter_mut().enumerate() {
        let byte = u8::from_str_radix(&s[digits * i..digits * (i + 1)], 16).ok()?;
        *x = egui::ecolor::linear_f32_from_gamma_u8(if digits == 1 { byte * 17 } else { byte });
    }
    Some(rgb)
}

pub(super) fn color(ui: &mut Ui, name: &str, value: &mut [f32; 3], initial: [f32; 3]) {
    field(ui, name, value, Some(initial), |ui, value| {
        let width = (ui.available_width() - 82.).clamp(21., 58.);
        ui.spacing_mut().interact_size.x = width;
        edit_color(ui, value);
        let key = ui.scope_id().with("hex-buffer");
        let actual = rgb_hex(*value);
        let mut draft = ui
            .data(|d| d.get_temp::<String>(key))
            .unwrap_or_else(|| actual.clone());
        let r = edit_text(ui, "hex", &mut draft, "#RRGGBB");
        if r.has_focus() {
            if parse_hex(&draft).is_none() {
                ui.painter().rect_stroke(
                    r.rect,
                    5.,
                    Stroke::new(1., crate::theme::AMBER),
                    StrokeKind::Inside,
                );
            }
            ui.data_mut(|d| d.insert_temp(key, draft));
        } else {
            if r.lost_focus()
                && !ui.input(|i| i.key_pressed(egui::Key::Escape))
                && let Some(rgb) = parse_hex(&draft)
                && rgb_hex(rgb) != actual
            {
                *value = rgb;
            }
            ui.data_mut(|d| d.remove::<String>(key));
        }
        r.on_hover_text("Цвет sRGB в формате #RGB или #RRGGBB");
    });
}

pub(in crate::sidebar) fn dropdown(
    ui: &mut Ui,
    title: &str,
    label: &str,
    glyph: Option<Icon>,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click());
    let edge = if response.has_focus() {
        FOCUS
    } else if response.hovered() {
        MUTED
    } else {
        EDGE
    };
    ui.painter().rect(
        rect,
        5.,
        if response.hovered() { HOVER } else { WELL },
        Stroke::new(1., edge),
        StrokeKind::Inside,
    );
    let mut bounds = rect.shrink2(vec2(7., 0.));
    if let Some(glyph) = glyph {
        icon::paint(ui, glyph, MUTED, bounds.left_center() + vec2(7., 0.), 14.);
        bounds.min.x += 20.;
    }
    icon::paint(
        ui,
        Icon::Down,
        MUTED,
        bounds.right_center() - vec2(6., 0.),
        12.,
    );
    bounds.max.x -= 16.;
    text::paint(ui, bounds, label, 12.5, TEXT, TextWrap::SingleLine);
    button_info(&response, &format!("{title} · {label}"));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    name: &str,
    value: &mut T,
    default: T,
    items: &[(T, &str)],
) {
    field(ui, name, value, Some(default), |ui, value| {
        let label = items
            .iter()
            .find(|(v, _)| v == value)
            .map_or("Выбрать", |(_, name)| *name);
        let response = dropdown(ui, name, label, None).on_hover_text(label);
        menu::popup(&response).show(|ui| {
            ui.set_width(response.rect.width().max(185.));
            for &(option, name) in items {
                if ui
                    .selectable_label(*value == option, RichText::new(name).size(13.))
                    .clicked()
                {
                    *value = option;
                    ui.close();
                }
            }
        });
    });
}

use astrae_assets::materials::TextureSource;
use std::path::PathBuf;

pub(super) fn is_texture(path: &Path) -> bool {
    astrae_assets::files::is_image(path)
        && !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("svg"))
}

pub(super) fn image_field(
    ui: &mut Ui,
    name: &str,
    value: &mut Option<TextureSource>,
    assets: &mut super::InspectorAssets<'_>,
    model: bool,
    is_valid: fn(&Path) -> bool,
) -> Option<Response> {
    let mut control = None;
    field(ui, name, value, Some(None), |ui, value| {
        let full = match &*value {
            Some(TextureSource::File { path, .. }) => Some(path.as_str()),
            _ => None,
        };
        let label = if let Some(path) = full {
            path.rsplit('/').next().unwrap_or(path)
        } else if value.is_some() {
            "Из модели"
        } else {
            "Выбрать"
        };
        let response = dropdown(ui, name, label, Some(Icon::Picture));
        control = Some(response.clone());
        if let Some(path) = full {
            let bounds =
                Rect::from_center_size(response.rect.left_center() + vec2(14., 0.), vec2(18., 18.));
            if !assets.entries.iter().any(|e| e.path == Path::new(path)) {
                ui.painter().rect_stroke(
                    response.rect,
                    5.,
                    Stroke::new(1., crate::theme::AMBER),
                    StrokeKind::Inside,
                );
            } else if ui.is_rect_visible(bounds) {
                texture_icon(ui, bounds, assets, Path::new(path));
            }
            response.clone().on_hover_text(path);
        } else {
            response
                .clone()
                .on_hover_text("Выберите карту или перетащите её из файлов проекта");
        }
        if let Some(path) = response.dnd_hover_payload::<PathBuf>()
            && is_valid(&path)
        {
            ui.painter().rect_stroke(
                response.rect,
                5.,
                Stroke::new(1.5, FOCUS),
                StrokeKind::Inside,
            );
            if let Some(path) = response.dnd_release_payload::<PathBuf>() {
                *value = Some(TextureSource::File {
                    path: path.to_string_lossy().replace('\\', "/"),
                    uid: None,
                });
            }
        }
        menu::popup(&response)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| texture_menu(ui, &response, assets, value, model, is_valid));
    });
    control
}

fn texture_icon(ui: &Ui, rect: Rect, assets: &mut super::InspectorAssets<'_>, path: &Path) {
    let Some(image) = assets.textures.image(
        ui.ctx(),
        assets.root,
        path,
        crate::thumbnails::Kind::Image,
        None,
    ) else {
        icon::paint(ui, Icon::Picture, MUTED, rect.center(), 14.);
        return;
    };
    let texture = image.id();
    let size = image.resolution_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let fit = Rect::from_center_size(rect.center(), size * scale);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3., WELL);
    let tiled = Rect::from_min_size(egui::Pos2::ZERO, fit.size() / 10.);
    painter.image(
        assets.textures.checker(ui.ctx()),
        fit,
        tiled,
        egui::Color32::WHITE,
    );
    painter.image(
        texture,
        fit,
        Rect::from_min_max(egui::Pos2::ZERO, pos2(1., 1.)),
        egui::Color32::WHITE,
    );
}

fn texture_menu(
    ui: &mut Ui,
    response: &Response,
    assets: &mut super::InspectorAssets<'_>,
    value: &mut Option<TextureSource>,
    model: bool,
    is_valid: fn(&Path) -> bool,
) {
    ui.set_width((ui.ctx().content_rect().width() - 30.).clamp(168., 300.));
    let key = response.id.with("texture-search");
    let mut query = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_default();
    if response.clicked() {
        query.clear();
    }
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    let search = input::search(
        ui,
        rect,
        &mut query,
        "Имя или путь",
        key.with("query"),
        SearchStyle::Compact,
    );
    if response.clicked() {
        search.response.request_focus();
    }
    let needle = query.trim().to_lowercase();
    ui.data_mut(|d| d.insert_temp(key, query));
    if needle.is_empty() {
        if ui.selectable_label(value.is_none(), "Без карты").clicked() {
            *value = None;
            ui.close();
        }
        if model
            && ui
                .selectable_label(*value == Some(TextureSource::Model), "Из модели")
                .clicked()
        {
            *value = Some(TextureSource::Model);
            ui.close();
        }
    }
    let files: Vec<_> = assets
        .entries
        .iter()
        .filter(|e| {
            !e.directory
                && is_valid(&e.path)
                && (needle.is_empty() || e.path.to_string_lossy().to_lowercase().contains(&needle))
        })
        .collect();
    if files.is_empty() {
        note(
            ui,
            if needle.is_empty() {
                "В проекте нет подходящих изображений"
            } else {
                "Файлы не найдены"
            },
        );
        return;
    }
    const ROW: f32 = 40.;
    egui::ScrollArea::vertical()
        .id_salt(key.with(needle))
        .max_height((ui.ctx().content_rect().height() * 0.45).min(264.))
        .show_rows(ui, ROW, files.len(), |ui, range| {
            for file in &files[range] {
                let path = file.path.to_string_lossy().replace('\\', "/");
                let checked = matches!(&*value, Some(TextureSource::File{path:p,..}) if p == &path);
                let (rect, row) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                crate::mcp::inspect::response(
                    ui,
                    format_args!("inspector.texture.{path}"),
                    "button",
                    &row,
                );
                if checked {
                    ui.painter().rect_filled(rect, 5., ACTIVE);
                }
                row_surface(ui, &row, 5., None, false);
                button_info(&row, &path);
                let icon =
                    Rect::from_center_size(rect.left_center() + vec2(21., 0.), vec2(34., 34.));
                texture_icon(ui, icon, assets, &file.path);
                let label = rect.with_min_x(rect.left() + 46.);
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", &path));
                let title = if dir.is_empty() {
                    label
                } else {
                    text::paint(
                        ui,
                        label.with_min_y(rect.center().y),
                        dir,
                        11.5,
                        MUTED,
                        TextWrap::SingleLine,
                    );
                    label.with_max_y(rect.center().y + 2.)
                };
                text::paint(
                    ui,
                    title,
                    name,
                    12.5,
                    if checked { FOCUS } else { TEXT },
                    TextWrap::SingleLine,
                );
                if row
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(&path)
                    .clicked()
                {
                    *value = Some(TextureSource::File { path, uid: None });
                    ui.close();
                }
            }
        });
}

pub(super) fn note(ui: &mut Ui, label: &str) {
    ui.add(egui::Label::new(RichText::new(label).size(12.).color(MUTED)).wrap());
}

pub(super) fn overview(ui: &mut Ui, label: &str, value: &str) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::hover());
    let label_width = (row.width() * 0.36)
        .max(text::size(ui, label, 12.5).x + 2.)
        .min((row.width() - 52.).max(0.));
    let label_rect = row.with_max_x(row.left() + label_width);
    text::paint(ui, label_rect, label, 12.5, MUTED, TextWrap::SingleLine);
    text::paint(
        ui,
        row.with_min_x(label_rect.right() + 4.),
        value,
        12.5,
        TEXT,
        TextWrap::SingleLine,
    );
    response.on_hover_text(value);
}

pub(in crate::sidebar) fn action(ui: &mut Ui, label: &str, icon: Icon) -> Response {
    ui.add(
        Button::action(label)
            .icon(icon, true)
            .size([ui.available_width(), HEIGHT + 1.]),
    )
}

pub(in crate::sidebar) fn segments<const N: usize>(
    ui: &mut Ui,
    labels: [(&str, Icon); N],
    selected: &mut usize,
) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::hover());
    ui.painter().rect_filled(row, 6., WELL);
    let width = (row.width() - 4.) / N as f32;
    for (index, (label, glyph)) in labels.into_iter().enumerate() {
        let rect = Rect::from_min_size(
            row.min + vec2(2. + width * index as f32, 2.),
            vec2(width, row.height() - 4.),
        );
        let response = ui
            .interact(rect, ui.scope_id().with((label, index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        crate::mcp::inspect::response(
            ui,
            if index == 0 {
                "inspector.object"
            } else {
                "inspector.material"
            },
            "tab",
            &response,
        );
        if response.clicked() {
            *selected = index;
        }
        let on = *selected == index;
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Tab, response.enabled(), on, label)
        });
        if on || response.hovered() {
            ui.painter()
                .rect_filled(rect, 5., if on { ACTIVE } else { HOVER });
        }
        if response.has_focus() && crate::theme::focus_from_keyboard(ui) {
            ui.painter()
                .rect_stroke(rect, 5., Stroke::new(1., FOCUS), StrokeKind::Inside);
        }
        let ink = if on { FOCUS } else { TEXT };
        let size = text::size(ui, label, 12.5).x;
        let icon_width = if size + 27. <= width { 19. } else { 0. };
        let x = (rect.center().x - (size + icon_width) * 0.5).max(rect.left() + 4.);
        if icon_width > 0. {
            icon::paint(ui, glyph, ink, pos2(x + 7., rect.center().y), 14.);
        }
        text::paint(
            ui,
            rect.with_min_x(x + icon_width),
            label,
            12.5,
            ink,
            TextWrap::SingleLine,
        );
    }
}

fn hint(label: &str) -> Option<&'static str> {
    Some(match label {
        "Металличность" => {
            "У диэлектриков значение обычно 0, у чистых металлов 1. Карта умножается на это значение."
        }
        "Шероховатость" => "Чем меньше значение, тем резче отражение и ярче блик.",
        "Блик" => {
            "Сила отражения неметаллической поверхности. Значение 0,5 даёт отражение около 4 % под прямым углом."
        }
        "Непрозрачность" => {
            "0 полностью пропускает фон, 1 полностью закрывает. В режиме отсечения влияет на порог видимости."
        }
        "Карта высот" => {
            "Имитирует рельеф смещением координат текстуры. Геометрия модели остаётся прежней."
        }
        "Изогнутые нормали" => "Карта направлений для рассеянного света окружения.",
        "Затенение AO" => "Затемняет углубления по карте окружающего затенения.",
        "Цвет объекта" => {
            "Цвет для режима «Сплошной» и моделей без материала. Цвет поверхности задаётся во вкладке «Материал»."
        }
        "Свечение" => {
            "Добавляет собственный свет поверхности. Энергия больше единицы позволяет получить яркий HDR-цвет."
        }
        "Лак" => "Второй глянцевый слой с собственной шероховатостью.",
        "Анизотропия" => {
            "Вытягивает блики вдоль направления обработки металла или волокон."
        }
        "Подповерхностный свет" => {
            "Смягчает границу света и тени, например на коже или воске."
        }
        "Преломление" => "Смещает видимый за материалом фон по нормали поверхности.",
        "UV2" => {
            "Второй набор координат текстуры. Если его нет в модели, используются координаты UV1."
        }
        "Приоритет" => {
            "В пределах одного прохода материалы с большим значением рисуются позже."
        }
        "Энергия" => "Множитель яркости собственного свечения поверхности.",
        "Масштаб" => {
            "Масштаб вдоль локальных осей. Отрицательное значение зеркально отражает геометрию."
        }
        _ => return None,
    })
}
