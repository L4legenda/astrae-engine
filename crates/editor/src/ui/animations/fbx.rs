//! Read an external motion on a worker, then attach it only to the original
//! instance. No resource or scene edits are necessary for a preview.
use super::{AnimationTarget, Animations, Editor, PreviewScene, Rig, picker};
use crate::{
    components::{button::Button, input, menu},
    editor::images::Task,
    files::paths::checked,
    mcp::inspect,
    theme::Icon,
    ui::file_dialog::OpenFile,
};
use astrae_assets::model::{ModelAnimation, MotionTarget};
use egui::{Rect, Response, Sense, Ui, emath::RectAlign, vec2};
use std::path::{Path, PathBuf};

struct Imported {
    path: PathBuf,
    clips: Vec<ModelAnimation>,
}

pub(super) struct Import {
    owner: (u64, Rig),
    job: Task<Option<Imported>>,
}

enum Source {
    Project(PathBuf),
    File(PathBuf),
    Browse,
}

fn is_fbx(path: &Path) -> bool {
    use astrae_assets::files::ModelFormat;
    ModelFormat::of_path(path) == Some(ModelFormat::Fbx)
}

impl Source {
    fn load(self, root: PathBuf, skeleton: MotionTarget) -> anyhow::Result<Option<Imported>> {
        let path = match self {
            Source::Browse => {
                let Some(path) = OpenFile::Animation.choose()? else {
                    return Ok(None);
                };
                path
            }
            Source::Project(file) => root.join(checked(&root, &file.to_string_lossy())?),
            Source::File(file) => file,
        };
        anyhow::ensure!(is_fbx(&path) && path.is_file(), "Выберите файл FBX");
        let path = path.canonicalize()?;
        let clips = skeleton.load_fbx(&path)?;
        Ok(Some(Imported { path, clips }))
    }
}

impl Animations {
    pub(in crate::ui) fn poll(&mut self, editor: &mut Editor, scene: &mut PreviewScene) {
        self.poll_deletion(editor, scene);
        let Some(import) = &self.import else {
            return;
        };
        let owner = import.owner;
        let Some(result) = import.job.poll() else {
            return;
        };
        self.import = None;
        let (tab, rig) = owner;
        if !self.open
            || self.bound != Some(owner)
            || editor.active_tab().is_none_or(|t| t.id != tab)
        {
            return;
        }
        match result {
            Ok(Some(Imported { path, clips })) => {
                let count = clips.len();
                if let Some(index) = scene.attach_fbx(tab, rig, path, clips) {
                    self.play_import = Some(index);
                    self.query.clear();
                    editor.status = format!("Загружено клипов FBX · {count}");
                }
            }
            Ok(None) => {}
            Err(error) => {
                self.error = Some(format!("{error:#}"));
            }
        }
    }

    pub(super) fn show_error(&mut self, ui: &Ui, error_rect: Rect) -> bool {
        let Some(error) = &self.error else {
            return false;
        };
        let close_error =
            Rect::from_center_size(error_rect.right_center() - vec2(15., 0.), vec2(28., 28.));
        crate::components::text::paint(
            ui,
            error_rect.with_max_x(close_error.left() - 4.),
            error,
            13.,
            crate::theme::ERROR,
            crate::components::text::TextWrap::SingleLine,
        );
        ui.interact(
            error_rect.with_max_x(close_error.left()),
            ui.scope_id().with("fbx-error"),
            egui::Sense::hover(),
        )
        .on_hover_text(error);
        let dismiss = Button::icon_only(Icon::Close, "Закрыть сообщение").show_at(
            ui,
            close_error,
            "animation.error",
        );
        inspect::response(ui, "animation.error", "button", &dismiss);
        if dismiss.clicked() {
            self.error = None;
        }
        self.player.last_tick = None;
        true
    }

    pub(super) fn fbx(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        editor: &Editor,
        scene: &PreviewScene,
        target: &AnimationTarget,
    ) {
        let Some(owner) = self.bound else {
            return;
        };
        let label = if self.import.is_some() {
            "Чтение…"
        } else {
            "+ FBX"
        };
        let button = Button::action(label)
            .tooltip("Загрузить анимации FBX для выбранной модели")
            .show_at(ui, rect, "animation.fbx");
        inspect::response(ui, "animation.fbx", "button", &button);
        if self.deletion.confirm || self.import.is_some() || !ui.is_enabled() {
            return;
        }
        if let Some(source) = pick(ui, &button, editor, &mut self.fbx_query) {
            let skeleton = scene.motion_target(target);
            let root = editor.root.clone();
            self.error = None;
            self.import = Some(Import {
                owner,
                job: Task::spawn(Some(ui.ctx()), move || source.load(root, skeleton)),
            });
        }
    }
}

fn pick(ui: &Ui, button: &Response, editor: &Editor, query: &mut String) -> Option<Source> {
    let mut selection = None;
    if ui.input(|i| {
        i.pointer
            .hover_pos()
            .is_some_and(|p| ui.max_rect().contains(p))
    }) {
        selection = ui.input_mut(|i| {
            let files = &mut i.raw.dropped_files;
            if files.len() == 1 && is_fbx(files[0].path()) {
                return files.pop().map(|f| Source::File(f.path().to_owned()));
            }
            None
        });
    }
    let width = (ui.ctx().content_rect().width() - 32.).min(440.);
    menu::popup(button)
        .align(RectAlign::TOP_END)
        .width(width)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            let browse = ui.add(Button::menu(Icon::Open, "Открыть FBX с диска…", ""));
            inspect::response(ui, "animation.fbx.open", "button", &browse);
            if browse.clicked() {
                selection = Some(Source::Browse);
                ui.close();
            }
            let entries = &editor.browser.entries;
            let mut files = entries
                .iter()
                .filter(|e| !e.directory && is_fbx(&e.path))
                .peekable();
            if files.peek().is_none() {
                return;
            }
            menu::header(ui, "FBX В ПРОЕКТЕ");
            if button.clicked() {
                query.clear();
            }
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
            let search = input::search(
                ui,
                r,
                query,
                "Поиск по имени или папке…",
                ui.scope_id().with("fbx-search"),
                input::SearchStyle::Compact,
            );
            inspect::response(ui, "animation.fbx.search", "input", &search.response);
            if button.clicked() {
                search.response.request_focus();
            }
            let needle = query.trim().to_lowercase();
            let rows: Vec<_> = files
                .filter(|e| {
                    needle.is_empty() || e.path.to_string_lossy().to_lowercase().contains(&needle)
                })
                .collect();
            if rows.is_empty() {
                ui.label("Файлы не найдены");
                return;
            }
            if search.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                selection = Some(Source::Project(rows[0].path.clone()));
                ui.close();
                return;
            }
            let mut scroll = egui::ScrollArea::vertical()
                .max_height((button.rect.top() - 122.).clamp(58., 260.));
            if button.clicked() || search.changed {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            scroll.show_rows(ui, 29., rows.len(), |ui, range| {
                for i in range {
                    let path = &rows[i].path;
                    if picker::option(
                        ui,
                        "animation.fbx.file",
                        i,
                        &path.to_string_lossy(),
                        "",
                        false,
                    ) {
                        selection = Some(Source::Project(path.clone()));
                    }
                }
            });
        });
    selection
}
