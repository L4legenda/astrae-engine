use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::{
    components::{icon, panel::PanelBackground},
    editor::Editor,
    effects::paint_button_fx,
    theme::{self, AMBER, CHROME, EDGE, FOCUS, Icon, MUTED, OK, PANEL, TEXT},
};

pub(super) fn footer(
    ui: &mut Ui,
    editor: &mut Editor,
    shell: &mut super::Shell,
    scene: &crate::preview::PreviewScene,
) {
    let music = &mut shell.music;
    let animations = &mut shell.animations;

    let rect = ui.max_rect();
    let painter = ui.painter_at(rect);
    PanelBackground::chrome().paint(ui, rect);
    painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, EDGE));

    let has_animations = super::animations::Animations::show_button(editor, scene);
    let narrow = rect.width() < if has_animations { 710. } else { 535. };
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
    if theme::keyboard_focused(ui, &toggle) {
        painter.rect_stroke(
            browser.shrink(2.),
            3.,
            Stroke::new(1., FOCUS),
            egui::StrokeKind::Inside,
        );
    }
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
    if media_tab(
        ui,
        sound,
        "footer.music",
        "Музыка",
        (!narrow).then_some("Ctrl+M"),
        music.open,
    )
    .on_hover_text("Ctrl+M · Открыть или свернуть музыку")
    .clicked()
    {
        music.toggle(editor);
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
    let mut notice_left = sound.right() + 8.;
    if has_animations {
        let slot = Rect::from_min_size(
            sound.right_top(),
            vec2(if narrow { 116. } else { 185. }, browser.height()),
        );
        if media_tab(
            ui,
            slot,
            "footer.animations",
            "Анимации",
            (!narrow).then_some(super::animations::SHORTCUT),
            animations.open && !music.open && !editor.browser.visible,
        )
        .on_hover_text("Ctrl+Shift+A · Просмотр анимаций в 3D-виде")
        .clicked()
        {
            animations.toggle(editor, music);
        }
        icon::paint(
            ui,
            Icon::Pose,
            FOCUS,
            slot.left_center() + vec2(18., 0.),
            18.,
        );
        notice_left = slot.right() + 8.;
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
        pos2(notice_left, rect.top()),
        pos2(notice_right, rect.bottom()),
    );
    let progress = editor.game_progress();
    let message = progress.as_deref().unwrap_or(&editor.status);
    if progress.is_some() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
    if !message.is_empty() && notice.is_positive() {
        use crate::components::text::{self, TextWrap};
        let width = text::size(ui, message, 11.).x;
        let line = notice.with_min_x((notice.right() - width - 1.).max(notice.left()));
        text::paint(ui, line, message, 11., MUTED, TextWrap::SingleLine);
        if width > notice.width() {
            ui.interact(notice, ui.scope_id().with("editor-status"), Sense::hover())
                .on_hover_text(message);
        }
    }
}

fn media_tab(
    ui: &Ui,
    rect: Rect,
    id: &str,
    title: &str,
    shortcut: Option<&str>,
    open: bool,
) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    crate::mcp::inspect::response(ui, id, "button", &response);
    let active = open != response.clicked();
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, response.enabled(), active, title)
    });
    let painter = ui.painter_at(rect);
    if active {
        PanelBackground::new([theme::ACTIVE, CHROME, PANEL]).paint(ui, rect);
        painter.hline(rect.x_range(), rect.top(), Stroke::new(2., FOCUS));
    } else if response.hovered() {
        painter.rect_filled(rect, 0., theme::HOVER);
    }
    paint_button_fx(ui, &response, 1., 0.);
    crate::components::transport::focus(ui, &response);
    let caption = painter.text(
        rect.left_center() + vec2(34., 0.),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(13.),
        if active { FOCUS } else { TEXT },
    );
    if let Some(shortcut) = shortcut {
        painter.text(
            caption.right_center() + vec2(10., 0.),
            Align2::LEFT_CENTER,
            shortcut,
            FontId::proportional(10.),
            MUTED,
        );
    }
    response
}
