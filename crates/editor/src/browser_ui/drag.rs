//! OS imports, project moves and the single drop target for this frame.
use super::*;

#[derive(Clone)]
pub(super) struct DropHint {
    folder: PathBuf,
    copy: bool,
    reason: Option<&'static str>,
}

pub(super) fn hint_id() -> egui::Id {
    egui::Id::unique("astrae_asset_drop")
}

pub(super) fn drop_hint(
    ctx: &egui::Context,
    folder: &Path,
    copy: bool,
    reason: Option<&'static str>,
) {
    ctx.data_mut(|data| {
        data.insert_temp(
            hint_id(),
            DropHint {
                folder: folder.to_owned(),
                copy,
                reason,
            },
        )
    });
}

pub(super) fn draw_drop_hint(ui: &Ui, root: &Path, hint: DropHint) {
    let Some(cursor) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let collision = !hint.copy
        && egui::DragAndDrop::payload::<PathBuf>(ui.ctx()).is_some_and(|path| {
            let Some(name) = path.file_name() else {
                return true;
            };
            let t = root.join(&hint.folder).join(name);
            t.exists()
                || (astrae_assets::files::is_glb(&t) && t.with_extension("editdata").exists())
        });
    let error = hint
        .reason
        .or(collision.then_some("Имя уже занято в папке назначения"));
    let verb = if hint.copy {
        "Копировать в"
    } else {
        "Переместить в"
    };
    let text = match error {
        Some(reason) => reason.to_owned(),
        None => format!("{verb} «{}»", asset_location(&hint.folder)),
    };
    let color = if error.is_some() {
        theme::ERROR
    } else {
        theme::GOLD
    };
    let bounds = ui.ctx().content_rect().shrink(6.);
    let painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, hint_id()));
    let galley = painter.layout(
        text,
        FontId::proportional(13.),
        theme::TEXT,
        (bounds.width() - 32.).clamp(10., 410.),
    );
    let size = galley.size() + vec2(24., 16.);
    let min = (cursor + vec2(16., 20.))
        .min(bounds.max - size)
        .max(bounds.min);
    let rect = Rect::from_min_size(min, size);
    painter.rect(
        rect,
        7.,
        theme::CHROME,
        Stroke::new(1.0_f32, color),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(12., 8.), galley, theme::TEXT);
}

// Folder targets get first choice. Consume the OS drop once, even if egui repeats layout.
pub(super) fn external_drop(
    ctx: &egui::Context,
    rect: Rect,
    folder: &Path,
    action: &mut Option<Action>,
) -> bool {
    ctx.input_mut(|input| {
        if !input
            .pointer
            .hover_pos()
            .is_some_and(|pos| rect.contains(pos))
        {
            return false;
        }
        if !input.raw.dropped_files.is_empty() {
            let paths = std::mem::take(&mut input.raw.dropped_files)
                .into_iter()
                .map(|file| file.path().to_owned())
                .collect();
            *action = Some(Action::ImportFiles(folder.to_owned(), paths));
            return true;
        }
        !input.raw.hovered_files.is_empty()
    })
}

pub(super) fn folder_drop(
    response: &egui::Response,
    folder: &Path,
    action: &mut Option<Action>,
) -> bool {
    if !response.enabled() {
        return false;
    }
    if external_drop(&response.ctx, response.interact_rect, folder, action) {
        drop_hint(&response.ctx, folder, true, None);
        return true;
    }
    let Some(path) = response.dnd_hover_payload::<PathBuf>() else {
        return false;
    };
    let reason = if folder.starts_with(path.as_path()) {
        Some("Нельзя переместить папку внутрь себя")
    } else if path.parent() == Some(folder) {
        Some("Ресурс уже в этой папке")
    } else {
        None
    };
    drop_hint(&response.ctx, folder, false, reason);
    if response.dnd_release_payload::<PathBuf>().is_some() && reason.is_none() {
        *action = Some(Action::DropIn(path.as_ref().clone(), folder.to_owned()));
    }
    reason.is_none()
}
