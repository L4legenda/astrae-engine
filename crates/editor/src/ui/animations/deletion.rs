use super::{AnimationTarget, Animations, Editor, PreviewScene, Rig};
use crate::{
    components::{button::Button, modal::Modal},
    editor::images::Task,
    files::animation::Saved,
    mcp::inspect,
    theme::{ERROR, Icon, MUTED},
};
use astrae_assets::registry::Changes;
use egui::{Id, Rect, RichText, Ui};

#[derive(Default)]
pub(super) struct Deletion {
    pub confirm: bool,
    detach: Option<(u64, Rig, usize)>,
    saving: Option<Task<(Saved, anyhow::Result<Changes>)>>,
}

impl Deletion {
    pub fn busy(&self) -> bool {
        self.saving.is_some() || self.detach.is_some()
    }
}

impl Animations {
    pub(super) fn poll_deletion(&mut self, editor: &mut Editor, scene: &mut PreviewScene) {
        if let Some((tab, rig, index)) = self.deletion.detach.take()
            && scene.detach_motion(tab, rig, index)
        {
            editor.status = "Клип убран из предпросмотра".into();
        }
        if let Some(result) = self.deletion.saving.as_ref().and_then(Task::poll) {
            self.deletion.saving = None;
            match result {
                Ok((saved, changes)) => {
                    scene.animation_saved(&saved);
                    editor.animation_saved(&saved, changes);
                }
                Err(err) => {
                    let message = format!("Не удалось удалить анимацию · {err:#}");
                    editor.status.clone_from(&message);
                    self.error = Some(message);
                }
            }
        }
    }

    pub(super) fn delete_button(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        editor: &Editor,
        scene: &PreviewScene,
        target: &AnimationTarget,
    ) {
        let index = self.player.clip;
        let clip = &target.clips[index];
        let external = clip.is_external();
        let button = Button::icon_only(
            Icon::Trash,
            if external {
                "Убрать из предпросмотра"
            } else {
                "Удалить анимацию из модели"
            },
        )
        .tint(ERROR)
        .show_at(ui, r, "animation.delete");
        inspect::response(ui, "animation.delete", "button", &button);
        if button.clicked() {
            self.deletion.confirm = true;
        }
        if !self.deletion.confirm {
            return;
        }
        let edit = scene.embedded_removal(target, index);
        let (title, detail, action) = if external {
            (
                "Убрать анимацию?",
                "Клип исчезнет из списка этого персонажа. Файл FBX останется без изменений."
                    .to_owned(),
                "Убрать",
            )
        } else if let Some(edit) = &edit {
            let file = edit.path.strip_prefix(&editor.root).unwrap_or(&edit.path);
            (
                "Удалить анимацию?",
                format!(
                    "Клип будет удалён из файла «{}» и исчезнет из всех сцен с этой моделью. Отменить удаление нельзя.",
                    file.display()
                ),
                "Удалить",
            )
        } else {
            self.deletion.confirm = false;
            self.error = Some("Не найден файл модели. Обновите ресурсы.".into());
            return;
        };
        let width = (ui.ctx().content_rect().width() - 60.).clamp(200., 396.);
        let modal = Modal::new(Id::unique("animation.delete"), width)
            .margin(18)
            .spacing(10.)
            .show(ui.ctx(), |ui| {
                ui.label(RichText::new(title).strong().size(19.));
                ui.add(egui::Label::new(format!("{} · {}", index + 1, clip.name)).truncate())
                    .on_hover_text(&clip.name);
                ui.label(RichText::new(detail).color(MUTED));
                ui.horizontal(|ui| {
                    let cancel = ui.add(Button::dialog("Отмена", false));
                    let delete = ui.add(
                        Button::dialog(action, false)
                            .icon(Icon::Trash, true)
                            .tint(ERROR),
                    );
                    inspect::response(ui, "animation.delete.cancel", "button", &cancel);
                    inspect::response(ui, "animation.delete.confirm", "button", &delete);
                    (cancel.clicked(), delete.clicked())
                })
                .inner
            });
        if modal.inner.0 || modal.should_close() {
            self.deletion.confirm = false;
        } else if modal.inner.1 {
            self.deletion.confirm = false;
            if external {
                self.deletion.detach = self.bound.map(|(tab, rig)| (tab, rig, index));
            } else if let Some(edit) = edit {
                if inspect::allow_write().is_err() {
                    return;
                }
                self.deletion.saving = Some(editor.remove_animation(ui.ctx(), edit));
            }
            self.player.stop();
            self.query.clear();
            ui.ctx().request_repaint();
        }
    }
}
