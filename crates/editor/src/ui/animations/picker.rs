use super::{AnimationTarget, controls::seconds};
use crate::{
    components::{
        icon, input, menu,
        surface::{Effect, Surface},
        text::{self, TextWrap},
    },
    mcp::inspect,
    theme::{EDGE, FOCUS, Icon, MUTED, TEXT, WELL},
};
use egui::{
    Align2, FontId, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    emath::RectAlign, vec2,
};

fn field(
    ui: &Ui,
    rect: Rect,
    key: &str,
    title: &str,
    image: Option<Icon>,
    count: &str,
) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(key), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, response.enabled(), title));
    inspect::response(ui, key, "combobox", &response);
    let p = ui.painter_at(rect);
    p.rect(rect, 6., WELL, Stroke::new(1., EDGE), StrokeKind::Inside);
    Surface::new(6.)
        .effect(Effect::Editor { strength: 0.9 })
        .paint(ui, &response);
    let mut body = rect.shrink2(vec2(10., 0.));
    if let Some(icon) = image {
        icon::paint(ui, icon, FOCUS, rect.left_center() + vec2(18., 0.), 17.);
        body.min.x += 23.;
    }
    icon::paint(
        ui,
        Icon::Up,
        MUTED,
        rect.right_center() - vec2(14., 0.),
        14.,
    );
    body.max.x -= 16.;
    if !count.is_empty() && rect.width() > 210. {
        let label = p.text(
            body.right_center(),
            Align2::RIGHT_CENTER,
            count,
            FontId::proportional(11.),
            MUTED,
        );
        body.max.x = label.left() - 10.;
    }
    text::paint(ui, body, title, 13., TEXT, TextWrap::SingleLine);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn option(
    ui: &mut Ui,
    key: &str,
    index: usize,
    title: &str,
    suffix: &str,
    selected: bool,
) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.), Sense::hover());
    let response = ui.interact(r, ui.scope_id().with((key, index)), Sense::click());
    inspect::response(ui, format_args!("{key}.{index}"), "option", &response);
    response
        .widget_info(|| WidgetInfo::selected(Role::Button, response.enabled(), selected, title));
    Surface::new(5.)
        .active(selected)
        .effect(Effect::Editor { strength: 0.8 })
        .paint(ui, &response);
    if selected {
        icon::paint(ui, Icon::Check, FOCUS, r.left_center() + vec2(13., 0.), 15.);
    }
    let mut body = r.shrink2(vec2(7., 0.));
    body.min.x += 19.;
    if !suffix.is_empty() {
        let label = ui.painter_at(r).text(
            body.right_center(),
            Align2::RIGHT_CENTER,
            suffix,
            FontId::proportional(11.),
            MUTED,
        );
        body.max.x = label.left() - 10.;
    }
    text::paint(
        ui,
        body,
        title,
        13.,
        if selected { FOCUS } else { TEXT },
        TextWrap::SingleLine,
    );
    if text::size(ui, title, 13.).x > body.width() {
        response.clone().on_hover_text(title);
    }
    if response.clicked() {
        ui.close();
        true
    } else {
        false
    }
}

pub(super) fn target(
    ui: &mut Ui,
    rect: Rect,
    targets: &[AnimationTarget],
    selected: usize,
) -> Option<usize> {
    let title = &targets[selected].name;
    let image = if targets[selected].character {
        Icon::Person
    } else {
        Icon::Box
    };
    let key = "animation.target";
    if targets.len() == 1 {
        icon::paint(ui, image, FOCUS, rect.left_center() + vec2(12., 0.), 18.);
        text::paint(
            ui,
            rect.with_min_x(rect.left() + 29.),
            title,
            13.,
            TEXT,
            TextWrap::SingleLine,
        );
        ui.interact(rect, ui.scope_id().with(key), Sense::hover())
            .on_hover_text(title);
        return None;
    }
    let button = field(ui, rect, key, title, Some(image), "")
        .on_hover_text(format!("Выбрать модель · {title}"));
    let mut next = None;
    menu::popup(&button)
        .align(RectAlign::TOP_START)
        .width(270.)
        .show(|ui| {
            egui::ScrollArea::vertical()
                .max_height((rect.top() - 20.).clamp(80., 315.))
                .show_rows(ui, 29., targets.len(), |ui, range| {
                    for i in range {
                        let target = &targets[i];
                        if option(
                            ui,
                            key,
                            i,
                            &target.name,
                            &format!("#{}", target.rig.node),
                            selected == i,
                        ) {
                            next = Some(i);
                        }
                    }
                });
        });
    next
}

pub(super) fn clip(
    ui: &mut Ui,
    rect: Rect,
    target: &AnimationTarget,
    selected: usize,
    query: &mut String,
) -> Option<usize> {
    let key = "animation.clip";
    let title = &target.clips[selected].name;
    let count = format!("{} / {}", selected + 1, target.clips.len());
    let button = field(ui, rect, key, title, Some(Icon::Pose), &count)
        .on_hover_text(format!("Выбрать анимацию · {title}"));
    let mut next = None;
    let width = rect
        .width()
        .clamp(320., 550.)
        .min(ui.ctx().content_rect().width() - 32.);
    menu::popup(&button)
        .align(RectAlign::TOP_START)
        .width(width)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            let mut height = (rect.top() - 24.).min(370.);
            let mut scroll = egui::ScrollArea::vertical().id_salt(("clips", target.rig.node));
            let mut enter = false;
            if target.clips.len() > 7 {
                if button.clicked() {
                    query.clear()
                }
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
                let search = input::search(
                    ui,
                    r,
                    query,
                    "Поиск анимации…",
                    ui.scope_id().with("clip-search"),
                    input::SearchStyle::Compact,
                );
                inspect::response(ui, "animation.search", "input", &search.response);
                if button.clicked() {
                    search.response.request_focus();
                }
                if search.changed {
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                enter =
                    search.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                height -= 34.;
            }
            let needle = query.trim().to_lowercase();
            let rows = target
                .clips
                .iter()
                .enumerate()
                .filter(|(_, clip)| needle.is_empty() || clip.name.to_lowercase().contains(&needle))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if rows.is_empty() {
                ui.label("Анимации не найдены");
            } else if enter {
                next = rows.first().copied();
                ui.close();
            } else {
                if button.clicked() {
                    scroll =
                        scroll.vertical_scroll_offset((selected.saturating_sub(3) as f32) * 31.);
                }
                scroll
                    .max_height(height.max(65.))
                    .show_rows(ui, 29., rows.len(), |ui, range| {
                        for &i in &rows[range] {
                            let clip = &target.clips[i];
                            let suffix = if clip.duration > 0. {
                                format!("{} с", seconds(clip.duration))
                            } else {
                                "Поза".into()
                            };
                            if option(ui, key, i, &clip.name, &suffix, selected == i) {
                                next = Some(i);
                            }
                        }
                    });
            }
        });
    next
}

pub(super) fn speed(ui: &mut Ui, rect: Rect, value: &mut f32) {
    let key = "animation.speed";
    let label = |n: f32| format!("{n}×").replace('.', ",");
    let button =
        field(ui, rect, key, &label(*value), None, "").on_hover_text("Скорость воспроизведения");
    menu::popup(&button)
        .align(RectAlign::TOP_START)
        .width(90.)
        .show(|ui| {
            for (i, speed) in [0.25, 0.5, 0.75, 1., 1.5, 2.].into_iter().enumerate() {
                if option(ui, key, i, &label(speed), "", *value == speed) {
                    *value = speed;
                }
            }
        });
}
