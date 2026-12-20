//! Document mode, canvas context and file information. Keep secondary
//! controls reachable in the mode menu when the header gets narrow.
use super::*;

pub(super) fn header(
    ui: &mut Ui,
    toolbar: Rect,
    tab: &ImageTab,
    page: &mut Page,
    can_animate: bool,
) -> (Rect, Option<bool>) {
    let p = ui.painter().clone();
    let mut mode = None;
    let compact = tab.editing && toolbar.width() < 840.;
    let switch = Rect::from_min_size(
        toolbar.min + vec2(12., 6.),
        vec2(
            if compact {
                42.
            } else if tab.editing {
                136.
            } else {
                96.
            },
            32.,
        ),
    );
    let show_bg = !tab.editing || toolbar.width() >= 1000.;
    let r = box_at(ui, switch, "mode", false);
    identify(&r, "Режим изображения", false);
    if compact {
        icon::paint(
            ui,
            Icon::Pencil,
            TEXT,
            switch.left_center() + vec2(13., 0.),
            15.,
        );
        r.clone().on_hover_text("Редактирование · сменить режим");
    } else {
        label(
            &p,
            switch.left_center() + vec2(10., 0.),
            Align2::LEFT_CENTER,
            if tab.editing {
                "Редактирование"
            } else {
                "Просмотр"
            },
            13.,
            TEXT,
        );
    }
    icon::paint(
        ui,
        Icon::Down,
        TEXT,
        switch.right_center() - vec2(if compact { 10. } else { 16. }, 0.),
        13.,
    );
    dropdown_menu(ui, &r).show(|ui| {
        if menu::item(ui, Icon::Visible, "Просмотр", "") {
            mode = Some(false);
            ui.close();
        }
        ui.add_enabled_ui(editable(&tab.path), |ui| {
            if menu::item(ui, Icon::Pencil, "Редактирование", "") {
                mode = Some(true);
                ui.close();
            }
        });
        if !show_bg && menu::item(ui, Icon::Picture, "Сменить фон холста", "") {
            page.view.background();
            ui.close();
        }
    });
    let gap = if compact { 6. } else { 12. };
    let width = if compact {
        34.
    } else if tab.editing {
        102.
    } else {
        144.
    };
    let anim = Rect::from_min_size(switch.right_top() + vec2(gap, 0.), vec2(width, 32.));
    if !page.animation.visible {
        page.animation.suspend();
    }
    if !tab.editing && editable(&tab.path) {
        let edit = box_at(ui, anim, "edit-image", false);
        identify(&edit, "Редактировать", false);
        icon::paint(
            ui,
            Icon::Pencil,
            FOCUS,
            anim.left_center() + vec2(17., 0.),
            16.,
        );
        label(
            &p,
            anim.left_center() + vec2(32., 0.),
            Align2::LEFT_CENTER,
            "Редактировать",
            13.,
            FOCUS,
        );
        if edit.clicked() {
            mode = Some(true);
        }
    } else if can_animate {
        let r = box_at(ui, anim, "animation", page.animation.visible);
        identify(&r, "Анимация", page.animation.visible);
        let color = if page.animation.visible { FOCUS } else { TEXT };
        icon::paint(
            ui,
            Icon::Play,
            color,
            anim.left_center() + vec2(18., 0.),
            13.,
        );
        if !compact {
            label(
                &p,
                anim.left_center() + vec2(30., 0.),
                Align2::LEFT_CENTER,
                "Анимация",
                13.,
                color,
            );
        }
        if r.on_hover_text("Анимация · показать или скрыть кадры")
            .clicked()
        {
            page.animation.toggle();
        }
    }
    if show_bg {
        let bg = Rect::from_min_size(toolbar.right_top() + vec2(-158., 6.), vec2(146., 32.));
        let r = ui.interact(bg, ui.scope_id().with("backdrop"), Sense::click());
        identify(&r, "Сменить фон холста", false);
        keyboard_ring(ui, &r);
        label(
            &p,
            bg.right_center() - vec2(9., 0.),
            Align2::RIGHT_CENTER,
            ["Фон: шахматный", "Фон: тёмный", "Фон: светлый"][page.view.backdrop as usize],
            13.,
            if r.hovered() { FOCUS } else { TEXT },
        );
        if r.clicked() {
            page.view.background();
        }
    }
    let context = Rect::from_min_max(
        anim.right_top() + vec2(10., 0.),
        toolbar.right_bottom() - vec2(if show_bg { 163. } else { 8. }, 6.),
    );
    (context, mode)
}

fn file_info(
    ui: &mut Ui,
    rect: Rect,
    root: &Path,
    tab: &ImageTab,
    info: &str,
    notice: &mut Option<String>,
) {
    use crate::components::text::{TextWrap, paint};
    let r = ui.interact(
        rect.shrink(3.),
        ui.scope_id().with("image-files"),
        Sense::click(),
    );
    identify(&r, "Файлы изображения", false);
    let color = if r.hovered() { FOCUS } else { MUTED };
    let width = crate::components::text::size(ui, info, 11.).x;
    let text = rect.shrink2(vec2(14., 0.)).with_max_x(rect.right() - 30.);
    paint(ui, text, info, 11., color, TextWrap::SingleLine);
    icon::paint(
        ui,
        Icon::Down,
        color,
        pos2(text.left() + width.min(text.width()) + 12., rect.center().y),
        11.,
    );
    keyboard_ring(ui, &r);
    let r = r.on_hover_text("Состав документа и папка с файлами");
    dropdown_menu(ui, &r).width(300.).show(|ui| {
        let native = astrae_assets::images::is_document(&tab.path);
        ui.strong("Файлы изображения");
        ui.label(tab.path.display().to_string());
        if native {
            ui.small("Документ со слоями и кадрами");
        } else {
            let companion = astrae_assets::images::companion(&tab.path);
            let exists = root.join(&companion).is_file();
            if exists || tab.book.is_some() {
                ui.small("Сводное изображение первого кадра");
                ui.separator();
                ui.label(companion.display().to_string());
                ui.small(if exists {
                    "Слои, маски и все кадры. Для передачи проекта скопируйте оба файла."
                } else {
                    "Файл со слоями, масками и кадрами появится при сохранении изменений."
                });
            }
        }
        ui.separator();
        if menu::item(ui, Icon::Folder, "Показать в папке", "") {
            if crate::mcp::inspect::synthetic() {
                crate::mcp::inspect::block("Из теста нельзя открыть системный файловый менеджер");
                return;
            }
            let folder = root.join(tab.path.parent().unwrap_or(Path::new("")));
            if let Err(e) = crate::project_manager::reveal_folder(&folder) {
                *notice = Some(format!("Не удалось открыть папку · {e:#}"));
            }
            ui.close();
        }
    });
}

pub(super) fn status(
    ui: &mut Ui,
    status: Rect,
    root: &Path,
    tab: &ImageTab,
    page: &mut Page,
    tools: &controls::Tools,
) {
    let editing = tab.editing && tab.book.is_some();
    let info = format!(
        "{} · {} · {} × {} px · {}{}",
        tab.path.display(),
        tab.path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_uppercase(),
        tab.dimensions.x as u32,
        tab.dimensions.y as u32,
        crate::browser_ui::file_size(tab.bytes),
        if tab.book.is_none() && tab.dimensions.max_elem() > 4096. {
            " · Превью до 4096 px"
        } else {
            ""
        }
    );
    let left = Rect::from_min_max(status.min, pos2(status.center().x, status.bottom()));
    file_info(ui, left, root, tab, &info, &mut page.notice);
    let mut mask_hint = None;
    if editing && !tools.sizeable() {
        mask_hint = tab
            .book
            .as_ref()
            .and_then(|b| controls::mask_label(&b.live));
    }
    let advice = if tab.saving() {
        "Сохранение…"
    } else if editing
        && tab
            .book
            .as_ref()
            .is_some_and(|book| page.pose.selected(&book.live))
    {
        page.pose.status_hint()
    } else if let Some(mask) = mask_hint.as_deref() {
        mask
    } else if editing && let Some(hint) = tools.focus_hint {
        hint
    } else if editing && status.width() < 700. {
        "Ctrl+Z — отменить · Ctrl+S — сохранить"
    } else if !editing && status.width() < 700. {
        "← → — листать · Колесо — масштаб"
    } else if editing && status.width() >= 1050. {
        "Пробел или два пальца — панорама · Щипок — масштаб · Ctrl+Z — отменить · Ctrl+S — сохранить"
    } else if editing {
        "Пробел — панорама · Ctrl+Z — отменить · Ctrl+S — сохранить"
    } else if status.width() >= 1050. {
        "← → — листать · Два пальца — панорама · Щипок или колесо — масштаб · Ctrl+W — закрыть вкладку"
    } else {
        "← → — листать · Колесо — масштаб · Ctrl+W — закрыть вкладку"
    };
    let notice = page.notice.as_deref().unwrap_or(advice);
    let right =
        Rect::from_min_max(pos2(left.right(), left.top()), status.max).shrink2(vec2(8., 0.));
    let color = if page.notice.is_some() {
        ERROR
    } else if mask_hint.is_some() {
        FOCUS
    } else {
        MUTED
    };
    let width = crate::components::text::size(ui, notice, 11.).x;
    let rect = right.with_min_x((right.right() - width - 2.).max(right.left()));
    crate::components::text::paint(
        ui,
        rect,
        notice,
        11.,
        color,
        crate::components::text::TextWrap::SingleLine,
    );
    if width > right.width() {
        ui.interact(right, ui.scope_id().with("image-notice"), Sense::hover())
            .on_hover_text(notice);
    }
}
