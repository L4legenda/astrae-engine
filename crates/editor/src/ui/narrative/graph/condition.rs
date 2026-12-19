//! Compact condition control for start and line headers.
use super::*;
use crate::components::icon;
use astrae_dialogue::conditions::{Catalog, Condition, Rule, Value};
use egui::Response;

pub(super) fn compatible(rule: &Rule, catalog: &Catalog) -> bool {
    catalog
        .variables
        .get(&rule.variable)
        .is_some_and(|v| std::mem::discriminant(&v.default) == std::mem::discriminant(&rule.value))
}

pub(super) fn tooltip(r: Response, condition: &Condition, catalog: &Catalog) -> Response {
    let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    if condition.is_empty() {
        return r.on_hover_text("Добавить условие");
    }
    r.on_hover_ui(|ui| {
        if condition.rules.len() > 1 {
            let mode = if condition.any {
                "Хотя бы одно"
            } else {
                "Все условия"
            };
            ui.colored_label(FOCUS, mode);
        }
        for rule in &condition.rules {
            let name = catalog
                .variables
                .get(&rule.variable)
                .map_or("Переменная отсутствует", |v| {
                    v.name.as_str()
                });
            let text = format!("{name} {} {}", rule.operator.label(), rule.value.label());
            if compatible(rule, catalog) {
                ui.label(text);
            } else {
                ui.colored_label(theme::ERROR, format!("{text} · выберите переменную заново"));
            }
        }
    })
}

pub(super) fn style(condition: &Condition, catalog: &Catalog) -> (Icon, Color32) {
    if condition.rules.iter().any(|r| !compatible(r, catalog)) {
        return (Icon::Alert, theme::ERROR);
    }
    match condition.rules.first().map(|r| r.value) {
        Some(Value::Flag(_)) => (Icon::Flag, OK),
        Some(Value::Number(_)) => (Icon::Hash, BLUE),
        None => (Icon::Filter, MUTED),
    }
}

pub(super) fn button(
    ui: &Ui,
    id: Id,
    card: &Card,
    bounds: std::ops::RangeInclusive<f32>,
    condition: &Condition,
    catalog: &Catalog,
) -> Response {
    let z = card.z;
    let active = !condition.is_empty();
    let (name, mut comparison) = match condition.rules.first() {
        Some(rule) => {
            let name = catalog
                .variables
                .get(&rule.variable)
                .map_or("Нет переменной", |v| v.name.as_str());
            (
                name,
                format!("{} {}", rule.operator.label(), rule.value.label()),
            )
        }
        None => ("Условие", String::new()),
    };
    let (symbol, tint) = if active {
        style(condition, catalog)
    } else {
        (Icon::Plus, MUTED)
    };
    if condition.rules.len() > 1 {
        comparison.push_str(&format!("  ·  ещё {}", condition.rules.len() - 1));
    }

    // Measure at the actual zoom. Reserve the comparison before eliding the name.
    let font = egui::FontId::proportional(12. * z);
    let measure = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), font.clone(), TEXT)
            .size()
            .x
            / z
    };
    let tail = if active { 24. } else { 10. };
    let right = *bounds.end();
    let available = right - bounds.start() - 28. - tail;
    let gap = if active { 6. } else { 0. };
    let value_width = if active {
        (measure(&comparison) + 1.).min(available - gap)
    } else {
        0.
    };
    let name_width = (measure(name) + 1.).min(available - value_width - gap);
    let width = 28. + name_width + gap + value_width + tail;
    let rect = card.area(right - width, 9., width, 28.);
    let r = ui.interact(rect, id, Sense::click());
    let hot = r.hovered() || r.is_pointer_button_down_on();
    let border = if hot {
        tint
    } else if active {
        tint.gamma_multiply(0.38)
    } else {
        EDGE
    };
    let radius = 8. * z;
    if active {
        ui.painter()
            .rect_filled(rect, radius, tint.gamma_multiply(0.10));
    }
    widgets::plate(ui, &r, radius, false);
    if !theme::keyboard_focused(ui, &r) {
        ui.painter()
            .rect_stroke(rect, radius, Stroke::new(z, border), StrokeKind::Inside);
    }
    let left = rect.left_center();
    let ink = if active || hot { TEXT } else { MUTED };
    let mark = left + vec2(15., 0.) * z;
    icon::paint(ui, symbol, tint, mark, 14. * z);
    let text = rect.with_min_x(left.x + 28. * z);
    widgets::clipped(
        ui,
        text.with_max_x(text.left() + name_width * z),
        name,
        font.size,
        ink,
    );
    if active {
        let value = card.area(right - tail - value_width, 9., value_width, 28.);
        widgets::clipped(ui, value, &comparison, font.size, tint);
        icon::paint(
            ui,
            Icon::Down,
            if hot { TEXT } else { MUTED },
            card.pt(right - 13., 23.),
            12. * z,
        );
    }
    r.widget_info(|| {
        let title = format!("{name} {comparison}");
        egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), title.trim_end())
    });
    tooltip(r, condition, catalog)
}
