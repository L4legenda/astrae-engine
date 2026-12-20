//! Translate mouse and keyboard actions into editor commands after the UI pass.
use super::*;

pub(super) enum Action {
    Enter(PathBuf),
    Back,
    Forward,
    Up,
    Refresh,
    Collapse,
    Expand(PathBuf),
    Choose(PathBuf),
    ClearSelection,
    Place(PathBuf),
    Reveal(PathBuf),
    Relink(String, PathBuf),
    Open(PathBuf),
    EditPicture(PathBuf),
    NewPicture(PathBuf),
    Build,
    Drag(PathBuf),
    Move(PathBuf),
    DropIn(PathBuf, PathBuf),
    ImportFiles(PathBuf, Vec<PathBuf>),
    Convert(PathBuf),
    Duplicate(PathBuf),
    Delete(PathBuf),
    NewFolder(PathBuf),
    Create(PathBuf, crate::editor::creation::Kind),
    NewStory(PathBuf, bool),
}

impl Action {
    pub(super) fn apply(self, editor: &mut Editor, view: &View) {
        match self {
            Self::Enter(path) => editor.browser.enter(path),
            Self::Back => editor.browser.back(),
            Self::Forward => editor.browser.forward(),
            Self::Up => editor.browser.up(),
            Self::Refresh => {
                let result = editor.refresh();
                editor.report(result);
            }
            Self::Collapse => editor.browser.visible = false,
            Self::Expand(path) => {
                if !editor.browser.expanded.remove(&path) {
                    editor.browser.expanded.insert(path);
                }
            }
            Self::Choose(path) => editor.browser.selected = Some(path),
            Self::ClearSelection => editor.browser.selected = None,
            Self::Place(path) => {
                let result = editor.place_asset(path, view.placement());
                editor.report(result);
            }
            Self::Relink(uid, old) => {
                editor.dialog = Some(crate::editor::Dialog::Relink {
                    uid,
                    old,
                    query: String::new(),
                    error: None,
                });
            }
            Self::Reveal(_) if crate::mcp::inspect::synthetic() => {
                crate::mcp::inspect::block("Проводник можно открыть вручную в редакторе");
            }
            Self::Reveal(path) => {
                let result = crate::project_manager::reveal_asset(&editor.root, &path);
                editor.report(result);
            }
            Self::NewPicture(folder) => editor.new_picture(folder),
            Self::Build => {
                let result = editor.build_images();
                editor.report(result);
            }
            Self::EditPicture(path) => {
                let result = editor.open_image(path, true);
                editor.report(result);
            }
            Self::Open(path) => {
                if astrae_assets::files::is_scene_path(&path)
                    || astrae_assets::files::is_image(&path)
                    || astrae_assets::files::is_narrative(&path)
                {
                    let result = editor.open(path);
                    editor.report(result);
                } else if astrae_assets::files::is_model(&path) {
                    let result = editor.open_model(path);
                    editor.report(result);
                }
            }
            Self::Drag(path) => editor.dragged_model = Some(path),
            Self::Move(path) => editor.request_move(path),
            Self::DropIn(path, folder) => {
                editor.dragged_model = None;
                if let Some(name) = path.file_name() {
                    let result = editor.move_file(&path, &folder.join(name));
                    editor.report(result);
                }
            }
            Self::ImportFiles(folder, sources) => {
                let result = editor.import_files(folder, sources, false);
                editor.report(result);
            }
            Self::Convert(path) => {
                let folder = path.parent().unwrap_or(Path::new("")).to_owned();
                let result = editor.import_files(folder, vec![editor.root.join(path)], true);
                editor.report(result);
            }
            Self::Duplicate(path) => {
                let result = editor.duplicate_file(&path);
                editor.report(result);
            }
            Self::Delete(path) => {
                let result = editor.request_delete_file(&path);
                editor.report(result);
            }
            Self::NewFolder(folder) => editor.request_new_folder_in(folder),
            Self::NewStory(folder, character) => {
                let result = editor.create_story_in(folder, character);
                editor.report(result);
            }
            Self::Create(folder, kind) => editor.request_creation(folder, kind),
        }
    }
}

pub(super) fn file_shortcuts(ctx: &egui::Context, editor: &mut Editor, hovered: Option<PathBuf>) {
    use egui::{Key, Modifiers};
    if !editor.browser.under_pointer(ctx)
        || editor.dialog.is_some()
        || ctx.text_edit_focused()
        || egui::Popup::is_any_open(ctx)
        || editor.dragged_model.is_some()
    {
        return;
    }
    let clicked = |key| ctx.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    let ctrl = |key| ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, key));
    let mods = ctx.input(|input| input.modifiers);
    if !mods.shift && ctrl(Key::Z) {
        if editor.can_restore_deleted_file() {
            let result = editor.restore_last_deleted_file(ctx);
            editor.report(result);
        }
        return;
    }
    if clicked(Key::Delete) {
        if let Some(path) = hovered.filter(|path| {
            editor
                .browser
                .entries
                .iter()
                .any(|e| &e.path == path && !e.directory)
        }) {
            let result = editor.request_delete_file(&path);
            editor.report(result);
        }
        return;
    }
    if clicked(Key::F2) {
        if let Some(path) = hovered.filter(|path| !path.as_os_str().is_empty()) {
            editor.request_move(path);
        }
        return;
    }
    if ctrl(Key::D)
        && let Some(path) = hovered.filter(|path| {
            editor
                .browser
                .entries
                .iter()
                .any(|e| &e.path == path && !e.directory)
        })
    {
        let result = editor.duplicate_file(&path);
        editor.report(result);
    }
}
