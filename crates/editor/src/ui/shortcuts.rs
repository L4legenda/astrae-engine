use winit::keyboard::KeyCode;

use crate::{
    editor::{Dialog, Editor},
    navigation::SceneInput,
    selection::Target,
    transform,
    view::{Tool, View},
};

pub(super) fn shortcuts(
    ctx: &egui::Context,
    editor: &mut Editor,
    view: &mut View,
    keys: &SceneInput,
) {
    use egui::{Key, Modifiers};
    if editor.stories.current().is_some_and(|tab| {
        tab.text_edit.is_some() || tab.popup.is_some() || editor.stories.show_variables
    }) {
        return;
    }
    let clicked = |key| ctx.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    let ctrl = |key| ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, key));
    let mods = ctx.input(|input| input.modifiers);
    if let Some(tab) = editor.stories.current_mut()
        && tab.preview.is_some()
    {
        if clicked(Key::F5) || clicked(Key::Escape) {
            tab.preview = None;
        }
        return;
    }
    if ctrl(Key::Space) {
        view.cancel_gesture(editor);
        editor.browser.visible = !editor.browser.visible;
    }
    if editor.browser.visible
        && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::N))
    {
        view.cancel_gesture(editor);
        editor.request_new_folder();
        return;
    }
    if editor.browser.visible
        && !view.piloting()
        && !view.interacting()
        && !egui::Popup::is_any_open(ctx)
        && clicked(Key::Escape)
    {
        editor.browser.visible = false;
    }
    if let Some(id) = editor.images.active {
        let command = |key| {
            ctx.input_mut(|i| {
                i.consume_key(Modifiers::COMMAND, key) || i.consume_key(Modifiers::CTRL, key)
            })
        };
        if !egui::Popup::is_any_open(ctx) && !ctx.text_edit_focused() {
            if clicked(Key::F5) {
                let result = editor.toggle_play();
                editor.report(result);
                return;
            }
            if command(Key::W) {
                editor.close_image(id);
                return;
            }
            if command(Key::S) {
                let result = editor.save_image(id, None);
                editor.report(result);
                return;
            }
            if command(Key::O) {
                editor.browser.visible = true;
                return;
            }
            if command(Key::Space) {
                editor.browser.visible = !editor.browser.visible;
                return;
            }
            if !editor.browser.visible && editor.images.current().is_some_and(|t| !t.editing) {
                if clicked(Key::ArrowLeft) {
                    editor.step_image(false);
                } else if clicked(Key::ArrowRight) {
                    editor.step_image(true);
                }
            }
        }
        if !editor.browser.visible {
            return;
        }
    }
    if let Some(id) = editor.stories.active {
        if ctrl(Key::S) {
            let result = editor.save_story(id);
            editor.report(result);
            return;
        }
        if ctrl(Key::W) {
            editor.close_story(id);
            return;
        }
        if clicked(Key::F5) {
            let result = editor.preview_story();
            editor.report(result);
            return;
        }
        if !editor.browser.visible {
            if !ctx.text_edit_focused() && !egui::Popup::is_any_open(ctx) {
                let tab = editor.stories.current_mut().unwrap();
                if clicked(Key::Escape) {
                    tab.preview = None;
                    tab.link = None;
                    editor.stories.show_variables = false;
                } else if ctrl(Key::Y)
                    || ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Z))
                {
                    tab.history(true);
                } else if ctrl(Key::Z) {
                    tab.history(false);
                } else if clicked(Key::Delete) {
                    tab.delete_node();
                } else if clicked(Key::F) {
                    tab.fitted_size = Some(egui::Vec2::ZERO);
                } else if ctrl(Key::O) {
                    editor.browser.visible = true;
                } else if ctrl(Key::N) {
                    editor.create();
                }
            }
            return;
        }
    }
    let has_scene = editor.active_scene().is_some();
    if (has_scene || editor.playing()) && clicked(Key::F5) {
        view.cancel_gesture(editor);
        let result = editor.toggle_play();
        editor.report(result);
    }
    if egui::Popup::is_any_open(ctx) {
        return;
    }
    if mods.ctrl && !ctx.text_edit_focused() && ctrl(Key::O) {
        view.cancel_gesture(editor);
        editor.browser.visible = true;
    }
    if !ctx.text_edit_focused() && ctrl(Key::N) {
        view.clear_interaction(editor);
        editor.create();
        return;
    }
    if has_scene && ctrl(Key::S) {
        view.finish_editing(editor);
        let result = editor.begin_save(editor.active, false);
        editor.report(result);
    }
    if ctx.text_edit_focused() {
        return;
    }
    if editor.browser.visible && editor.browser.hovered_inside {
        if mods.ctrl && !mods.shift && editor.can_restore_deleted_file() && ctrl(Key::Z) {
            let result = editor.restore_last_deleted_file(ctx);
            editor.report(result);
            return;
        }
        if let Some(path) = editor
            .browser
            .hovered
            .clone()
            .or_else(|| editor.browser.selected.clone())
            && editor
                .browser
                .entries
                .iter()
                .any(|entry| entry.path == path && !entry.directory)
            && clicked(Key::Delete)
        {
            let result = editor.request_delete_file(&path);
            editor.report(result);
            return;
        }
    }
    if editor.active_tab().is_some() && ctrl(Key::W) {
        view.finish_editing(editor);
        editor.ask_close(editor.active);
        return;
    }
    if !has_scene {
        return;
    }
    if mods.ctrl
        && mods.shift
        && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Z))
        || ctrl(Key::Y)
    {
        view.cancel_gesture(editor);
        editor.tab().redo();
    } else if ctrl(Key::Z) {
        view.cancel_gesture(editor);
        editor.tab().undo();
    }
    if view.interacting() || view.piloting() || editor.dragged_model.is_some() {
        return;
    }
    if ctrl(Key::D) {
        let result = editor.duplicate_selection();
        editor.report(result);
    }
    if clicked(Key::Delete) {
        editor.tab().delete_selected();
    }
    if clicked(Key::F2)
        && let Some(tab) = editor.active_scene()
        && let Some(id) = tab.selected_node()
        && let Some(node) = tab.document.nodes.iter().find(|node| node.id == id)
    {
        editor.dialog = Some(Dialog::Rename {
            tab: tab.id,
            node: id,
            name: node.name.clone(),
            focus: true,
        });
        return;
    }
    if mods.ctrl || mods.command {
        return;
    }
    for (key, tool) in [
        (KeyCode::KeyQ, Tool::Select),
        (KeyCode::KeyW, Tool::Move),
        (KeyCode::KeyE, Tool::Rotate),
        (KeyCode::KeyR, Tool::Scale),
    ] {
        if keys.pressed(key) {
            if mods.alt {
                transform::reset(editor.tab(), key);
            } else if !mods.shift {
                view.tool = tool;
            }
        }
    }
    if !mods.alt && !mods.shift {
        if keys.pressed(KeyCode::KeyF) || keys.pressed(KeyCode::NumpadDecimal) {
            view.focus_on_selection(editor.tab());
        }
        if keys.pressed(KeyCode::KeyG) {
            view.grid = !view.grid;
        }
        if keys.pressed(KeyCode::KeyN)
            && matches!(
                editor.tab().selection.active(),
                Some(Target::Node(_) | Target::Camera)
            )
        {
            view.toggle_panel();
        }
    }
}
