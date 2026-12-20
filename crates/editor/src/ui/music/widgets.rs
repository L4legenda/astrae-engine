use crate::{
    components::{
        button::Button,
        icon,
        text::{self, TextWrap},
    },
    mcp::inspect,
    theme::{self, EDGE, FOCUS, HOVER, Icon, MUTED, TEXT, WELL},
};
use egui::{
    Color32, FontFamily, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};

pub const SEARCH: &str = "music.search";
pub const PALETTE: [Color32; 7] = [
    Color32::from_rgb(225, 174, 108),
    Color32::from_rgb(116, 201, 192),
    Color32::from_rgb(176, 151, 237),
    Color32::from_rgb(230, 139, 161),
    Color32::from_rgb(123, 177, 234),
    Color32::from_rgb(176, 205, 127),
    Color32::from_rgb(237, 149, 104),
];

pub fn area(rect: Rect, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(rect.min + vec2(x, y), vec2(w.max(0.), h.max(0.)))
}

pub fn clock(seconds: f64) -> String {
    let n = seconds.floor() as u64;
    format!("{}:{:02}", n / 60, n % 60)
}

pub fn plural(n: usize, forms: [&str; 3]) -> String {
    let i = match (n % 100, n % 10) {
        (11..=14, _) => 2,
        (_, 1) => 0,
        (_, 2..=4) => 1,
        _ => 2,
    };
    format!("{n} {}", forms[i])
}

pub fn label(ui: &Ui, r: Rect, s: &str, sz: f32, c: Color32) {
    text::paint(ui, r, s, sz, c, TextWrap::SingleLine);
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("NarrativeBold".into()))
}

pub fn heading(ui: &Ui, r: Rect, s: &str, sz: f32, c: Color32) {
    if !r.is_positive() {
        return;
    }
    let mut job = egui::text::LayoutJob::simple(s.to_owned(), bold(sz), c, r.width());
    job.wrap.max_rows = 1;
    let g = ui.painter().layout_job(job);
    ui.painter_at(r)
        .galley(pos2(r.left(), r.center().y - g.size().y * 0.5), g, c);
}

pub fn focus(ui: &Ui, r: &Response) {
    if theme::keyboard_focused(ui, r) {
        ui.painter().rect_stroke(
            r.rect.shrink(1.),
            5.,
            Stroke::new(1.5_f32, FOCUS),
            StrokeKind::Inside,
        );
    }
}

pub fn hit(ui: &mut Ui, rect: Rect, id: &str, hint: &str, enabled: bool) -> Response {
    let r = ui.interact(
        rect,
        ui.id().with(id),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled && ui.is_enabled(), hint));
    if enabled {
        inspect::response(ui, id, "button", &r);
    }
    if enabled {
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        r
    }
}

pub fn icon_button(ui: &mut Ui, rect: Rect, id: &str, image: Icon, hint: &str) -> bool {
    let r = Button::flat_icon(image, hint)
        .tint(MUTED)
        .show_at(ui, rect, id);
    inspect::response(ui, id, "button", &r);
    r.clicked()
}

/// Keep the music actions legible over the animated backdrop.
pub fn action(
    ui: &mut Ui,
    rect: Rect,
    id: &str,
    image: Option<Icon>,
    title: &str,
    primary: bool,
    enabled: bool,
) -> bool {
    let r = hit(ui, rect, id, title, enabled);
    let hovering = enabled && r.hovered();
    let fill = if !enabled {
        theme::CHROME
    } else if primary {
        if hovering {
            Color32::from_rgb(253, 218, 164)
        } else {
            FOCUS
        }
    } else if hovering {
        HOVER
    } else {
        Color32::from_rgb(27, 28, 35)
    };
    let fg = if !enabled {
        theme::DISABLED_TEXT
    } else if primary {
        WELL
    } else {
        TEXT
    };
    ui.painter().rect_filled(rect, 6., fill);
    if !primary || !enabled {
        ui.painter().rect_stroke(
            rect,
            6.,
            Stroke::new(1.0_f32, if hovering { MUTED } else { EDGE }),
            StrokeKind::Inside,
        );
    }
    let has_label = image.is_none() || rect.width() > 56.;
    let pad = if image.is_some() && has_label {
        22.
    } else {
        0.
    };
    let font = bold(13.);
    let galley = ui.painter().layout_no_wrap(title.to_string(), font, fg);
    let x = rect.center().x - (pad + galley.size().x) * 0.5;
    if let Some(image) = image {
        icon::paint(
            ui,
            image,
            fg,
            if has_label {
                pos2(x + 8., rect.center().y)
            } else {
                rect.center()
            },
            16.,
        );
    }
    if has_label {
        ui.painter_at(rect).galley(
            pos2(x + pad, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }
    focus(ui, &r);
    let click = enabled && r.clicked();
    if !has_label {
        r.on_hover_text(title);
    }
    click
}

pub fn bars(ui: &Ui, rect: Rect, c: Color32, moving: bool) {
    let time = ui.input(|i| i.time as f32);
    for (i, h) in [0.31, 0.65, 1., 0.46, 0.75].into_iter().enumerate() {
        let h = if moving {
            0.6 + (time * 7.3 + i as f32 * 2.1).sin() * 0.39
        } else {
            h
        };
        let center = pos2(
            rect.left() + (i as f32 + 0.5) * rect.width() / 5.,
            rect.center().y,
        );
        ui.painter().rect_filled(
            Rect::from_center_size(center, vec2((rect.width() / 9.).max(1.), rect.height() * h)),
            1.,
            c,
        );
    }
}

/// A hit area larger than the visible line. Arrow keys give keyboard control
/// even when only the compressed transport is visible.
pub fn slider(
    ui: &mut Ui,
    rect: Rect,
    id: &str,
    hint: &str,
    value: f32,
    step: f32,
) -> (Response, Option<f32>) {
    let r = ui
        .interact(rect, ui.id().with(id), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    r.widget_info(|| WidgetInfo::slider(ui.is_enabled(), value as f64, hint));
    inspect::response(ui, id, "slider", &r);
    let mut next = None;
    if (r.clicked() || r.dragged() || r.is_pointer_button_down_on())
        && let Some(p) = r.interact_pointer_pos()
    {
        next = Some(((p.x - rect.left()) / rect.width().max(1.)).clamp(0., 1.));
    }
    if r.has_focus() {
        ui.input_mut(|i| {
            for (key, x) in [
                (egui::Key::ArrowLeft, value - step),
                (egui::Key::ArrowRight, value + step),
                (egui::Key::Home, 0.),
                (egui::Key::End, 1.),
            ] {
                if i.consume_key(egui::Modifiers::NONE, key) {
                    next = Some(x.clamp(0., 1.));
                }
            }
        });
    }
    (r, next)
}
