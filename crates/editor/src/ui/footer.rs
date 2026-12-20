use egui::{Color32, Rect, Ui, Vec2};

use crate::{
    components::{icon, panel::PanelBackground},
    editor::Editor,
    effects::paint_button_fx,
    theme::{self, AMBER, EDGE, FOCUS, Icon, MUTED, OK, PANEL, TEXT},
};

pub(super) fn footer(ui: &mut Ui, editor: &mut Editor, music: &mut super::music::Music) {
    use egui::{Align2, FontId, Sense, Stroke, pos2, vec2};

    let rect = ui.max_rect();
    let painter = ui.painter_at(rect);
    PanelBackground::chrome().paint(ui, rect);
    painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, EDGE));

    let narrow = rect.width() < 535.;
    let browser = Rect::from_min_size(
        pos2(rect.left(), rect.top() + 1.),
        vec2(if narrow { 172. } else { 230. }, rect.height() - 1.),
    );
    let toggle = ui.interact(browser, ui.scope_id().with("browser_toggle"), Sense::click())
        .on_hover_text("Ctrl+Space · Открыть или свернуть ассеты проекта.\nВерхний край панели можно перетаскивать.");
    crate::mcp::inspect::response(ui, "footer.browser", "button", &toggle);
    toggle.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            true,
            editor.browser.visible,
            "Файловый менеджер · Ctrl+Space",
        )
    });
    if toggle.clicked() {
        music.set_open(false);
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
    if !narrow {
        painter.text(
            pos2(caption.right() + 8., center),
            Align2::LEFT_CENTER,
            "Ctrl+Space",
            FontId::proportional(10.),
            TEXT,
        );
    }

    let sound = Rect::from_min_size(
        browser.right_top(),
        vec2(if narrow { 105. } else { 144. }, browser.height()),
    );
    let button = ui
        .interact(sound, ui.scope_id().with("music_toggle"), Sense::click())
        .on_hover_text("Ctrl+M · Открыть или свернуть музыку");
    crate::mcp::inspect::response(ui, "footer.music", "button", &button);
    button
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, music.open, "Музыка"));
    if button.clicked() {
        music.toggle(editor);
    }
    if music.open {
        PanelBackground::new([theme::ACTIVE, Color32::from_rgb(35, 30, 36), PANEL])
            .paint(ui, sound);
        painter.hline(sound.x_range(), sound.top(), Stroke::new(2.0_f32, FOCUS));
    } else if button.hovered() {
        painter.rect_filled(sound, 0., theme::HOVER);
    }
    paint_button_fx(ui, &button, 1., 0.);
    if theme::keyboard_focused(ui, &button) {
        painter.rect_stroke(
            sound.shrink(2.),
            3.,
            Stroke::new(1.0_f32, FOCUS),
            egui::StrokeKind::Inside,
        );
    }
    let moving = music.busy() || music.playing();
    let time = ui.input(|i| i.time as f32);
    for (i, h) in [4., 9., 15., 10., 6.].into_iter().enumerate() {
        let h = if moving {
            9. + 6. * (time * 8. + i as f32 * 1.6).sin()
        } else {
            h
        };
        let center = pos2(sound.left() + 13. + i as f32 * 3., center);
        painter.rect_filled(
            Rect::from_center_size(center, vec2(1.9, h)),
            1.,
            if moving { theme::OK } else { FOCUS },
        );
    }
    if moving {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }
    let name = painter.text(
        pos2(sound.left() + 34., center),
        Align2::LEFT_CENTER,
        "Музыка",
        FontId::proportional(13.),
        if music.open { FOCUS } else { TEXT },
    );
    if !narrow {
        painter.text(
            pos2(name.right() + 10., center),
            Align2::LEFT_CENTER,
            "Ctrl+M",
            FontId::proportional(10.),
            MUTED,
        );
    }
    let mut end = sound.right();
    if rect.width() >= 650. {
        let generation = Rect::from_min_size(
            pos2(sound.right() + 5., browser.top()),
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
        end = generation.right();
    }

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
        pos2(end + 8., rect.top()),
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
