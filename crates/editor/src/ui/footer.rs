use egui::{Color32, Rect, Ui, Vec2};

use crate::{
    components::{icon, panel::PanelBackground},
    editor::Editor,
    effects::paint_button_fx,
    theme::{self, AMBER, EDGE, FOCUS, Icon, MUTED, OK, PANEL, TEXT},
};

pub(super) fn footer(ui: &mut Ui, editor: &mut Editor) {
    use egui::{Align2, FontId, Sense, Stroke, pos2, vec2};

    let rect = ui.max_rect();
    let painter = ui.painter_at(rect);
    PanelBackground::chrome().paint(ui, rect);
    painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, EDGE));

    let browser = Rect::from_min_size(
        pos2(rect.left(), rect.top() + 1.),
        vec2(230., rect.height() - 1.),
    );
    let toggle = ui.interact(browser, ui.scope_id().with("browser_toggle"), Sense::click())
        .on_hover_text("Ctrl+Space · Открыть или свернуть ассеты проекта.\nВерхний край панели можно перетаскивать.");
    toggle.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            true,
            editor.browser.visible,
            "Файловый менеджер · Ctrl+Space",
        )
    });
    if toggle.clicked() {
        editor.browser.visible = !editor.browser.visible;
    }
    if editor.browser.visible || toggle.hovered() {
        if editor.browser.visible {
            PanelBackground::new([theme::ACTIVE, Color32::from_rgb(32, 30, 35), PANEL])
                .paint(ui, browser);
        } else {
            painter.rect_filled(browser, 0., Color32::from_rgb(40, 38, 47));
        }
    }
    paint_button_fx(ui, &toggle, 1., 0.);
    let center = browser.center().y;
    let icon = Rect::from_center_size(pos2(browser.left() + 18., center), Vec2::splat(16.));
    icon::paint_rect(ui, Icon::Folder, theme::FOLDER, icon);
    let caption = painter.text(
        pos2(icon.right() + 8., center),
        Align2::LEFT_CENTER,
        "Файловый менеджер",
        FontId::proportional(13.),
        TEXT,
    );
    painter.text(
        pos2(caption.right() + 8., center),
        Align2::LEFT_CENTER,
        "Ctrl+Space",
        FontId::proportional(10.),
        TEXT,
    );

    let generation = Rect::from_min_size(
        pos2(browser.right() + 8., browser.top()),
        vec2(127., browser.height()),
    );
    ui.interact(
        generation,
        ui.scope_id().with("generation_unavailable"),
        Sense::hover(),
    )
    .on_hover_text("3D-генерация пока недоступна в Astrae");
    let icon = Rect::from_center_size(pos2(generation.left() + 18., center), Vec2::splat(16.));
    icon::paint_rect(ui, Icon::Box, FOCUS, icon);
    painter.text(
        pos2(icon.right() + 7., center),
        Align2::LEFT_CENTER,
        "3D генерация",
        FontId::proportional(13.),
        TEXT,
    );

    let notice_right = if let Some(dirty) = editor
        .active_scene()
        .map(|t| t.dirty_for_display())
        .or_else(|| editor.stories.current().map(|t| t.dirty()))
        .or_else(|| editor.images.current().map(|t| t.dirty()))
    {
        let (state, color) = if dirty {
            ("Изменено", AMBER)
        } else {
            ("Сохранено", OK)
        };
        let status = painter.text(
            pos2(rect.right() - 8., center),
            Align2::RIGHT_CENTER,
            state,
            FontId::proportional(11.),
            color,
        );
        let dot = pos2(status.left() - 7., center);
        painter.circle_filled(dot, 2.3, color);
        dot.x - 12.
    } else {
        rect.right() - 8.
    };
    let notice = Rect::from_min_max(
        pos2(generation.right() + 8., rect.top()),
        pos2(notice_right, rect.bottom()),
    );
    if !editor.status.is_empty() && notice.is_positive() {
        painter.with_clip_rect(notice).text(
            pos2(notice.right(), center),
            Align2::RIGHT_CENTER,
            &editor.status,
            FontId::proportional(11.),
            MUTED,
        );
    }
}
