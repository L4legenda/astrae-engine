//! Preview embedded clips and standalone FBX motions directly in the current scene or model tab.
mod controls;
mod deletion;
mod fbx;
mod picker;

use crate::{
    components::{button::Button, panel::PanelBackground},
    editor::Editor,
    mcp::inspect,
    preview::{AnimationSample, AnimationTarget, PreviewScene, Rig},
    selection::Target,
    theme::{EDGE, Icon, MUTED, TEXT},
};
use egui::{Align2, Context, FontId, Key, Modifiers, Rect, Stroke, Ui, pos2, vec2};

pub(super) const SHORTCUT: &str = "Ctrl+Shift+A";

#[derive(Default)]
pub(super) struct Animations {
    pub open: bool,
    bound: Option<(u64, Rig)>,
    player: Player,
    deletion: deletion::Deletion,
    query: String,
    fbx_query: String,
    import: Option<fbx::Import>,
    error: Option<String>,
    play_import: Option<usize>,
}

struct Player {
    clip: usize,
    time: f32,
    active: bool,
    last_tick: Option<f64>,
    repeat: bool,
    speed: f32,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            clip: 0,
            time: 0.,
            active: false,
            last_tick: None,
            repeat: true,
            speed: 1.,
        }
    }
}

impl Player {
    fn stop(&mut self) {
        self.last_tick = None;
        self.time = 0.;
        self.active = false;
    }

    fn start(&mut self, target: &AnimationTarget, clip: usize, now: f64) {
        self.clip = clip;
        self.time = 0.;
        self.active = true;
        self.last_tick = (target.clips[clip].duration > 0.).then_some(now);
    }

    fn toggle(&mut self, duration: f32, now: f64) {
        if self.last_tick.take().is_some() {
            return;
        }
        if self.time >= duration {
            self.time = 0.;
        }
        self.active = true;
        self.last_tick = (duration > 0.).then_some(now);
    }

    fn seek(&mut self, time: f32) {
        self.time = time;
        self.active = true;
        self.last_tick = None;
    }

    fn advance(&mut self, duration: f32, now: f64) {
        let Some(last) = self.last_tick.as_mut() else {
            return;
        };
        self.time += (now - *last).max(0.) as f32 * self.speed;
        *last = now;
        if self.time >= duration {
            if self.repeat && duration > 0. {
                self.time %= duration;
            } else {
                self.seek(duration);
            }
        }
    }
}

impl Animations {
    pub fn show_button(editor: &Editor, scene: &PreviewScene) -> bool {
        editor.active_tab().is_some_and(|tab| {
            !tab.is_image()
                && scene
                    .animation_targets(tab)
                    .iter()
                    .any(|target| !target.clips.is_empty() || (tab.is_preview() && target.skinned))
        })
    }

    // A bare rig still accepts a first external motion via Ctrl+Shift+A.
    fn available(editor: &Editor, scene: &PreviewScene) -> bool {
        editor
            .active_tab()
            .is_some_and(|tab| !tab.is_image() && !scene.animation_targets(tab).is_empty())
    }

    pub fn toggle(&mut self, editor: &mut Editor, music: &mut super::music::Music) {
        self.open = !self.open;
        if self.open {
            editor.browser.visible = false;
            music.set_open(false);
        } else {
            self.player.stop();
        }
    }

    pub fn shortcut(
        &mut self,
        ctx: &Context,
        editor: &mut Editor,
        music: &mut super::music::Music,
        scene: &PreviewScene,
    ) -> bool {
        if self.deletion.confirm {
            return true;
        }
        if Self::available(editor, scene)
            && !ctx.text_edit_focused()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::A))
        {
            self.toggle(editor, music);
            return true;
        }
        false
    }

    pub fn sample(&self) -> Option<AnimationSample> {
        let (tab, rig) = self.bound?;
        (self.open && self.player.active).then_some(AnimationSample {
            tab,
            rig,
            clip: self.player.clip,
            time: self.player.time,
        })
    }

    fn bind(&mut self, current: Option<(u64, Rig)>) {
        if self.bound != current {
            self.bound = current;
            self.deletion.confirm = false;
            self.import = None;
            self.error = None;
            self.play_import = None;
            self.player.stop();
            self.player.clip = 0;
            self.query.clear();
        }
    }

    fn resolve(
        &mut self,
        tab: u64,
        selected: Option<u64>,
        targets: &[AnimationTarget],
    ) -> Option<usize> {
        let index = targets
            .iter()
            .position(|t| Some(t.rig.node) == selected)
            .or_else(|| {
                targets
                    .iter()
                    .position(|t| self.bound == Some((tab, t.rig)))
            })
            // Prefer an actor over an animated prop, even if the prop came first.
            .or_else(|| targets.iter().position(|t| t.character))
            .or_else(|| (!targets.is_empty()).then_some(0));
        self.bind(index.map(|i| (tab, targets[i].rig)));
        index
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        scene: &PreviewScene,
        allow_keys: bool,
    ) -> Option<astrae_assets::model::MeshBounds> {
        let mut focus = None;
        if !Self::available(editor, scene) || editor.browser.visible {
            self.bind(None);
            self.open = false;
        }
        if !self.open || editor.dialog.is_some() {
            self.deletion.confirm = false;
        }
        if !self.open {
            self.import = None;
            self.play_import = None;
            self.error = None;
            self.player.stop();
        }
        let narrow = ui.available_width() < 912.;
        let small = ui.available_height() < 305.;
        let height = match (narrow, small) {
            (true, false) => 132.,
            (true, true) => 100.,
            (false, _) => 102.,
        };
        let mut open = self.open;
        egui::Panel::bottom("animations")
            .frame(egui::Frame::NONE)
            .show_separator_line(false)
            .exact_size(height)
            .resizable(false)
            .show_collapsible(ui, &mut open, |ui| {
                let r = ui.max_rect();
                let p = ui.painter_at(r);
                PanelBackground::panel().paint(ui, r);
                p.hline(r.x_range(), r.top(), Stroke::new(1., EDGE));
                if !self.open || editor.dialog.is_some() {
                    ui.disable();
                }
                inspect::target(ui, "animation.panel", "panel", r);
                let close = Rect::from_min_size(r.right_top() + vec2(-40., 7.), vec2(32., 32.));
                let fold = Button::icon_only(Icon::Down, "Свернуть анимации")
                    .tint(MUTED)
                    .show_at(ui, close, "animation.close");
                inspect::response(ui, "animation.close", "button", &fold);
                let keys = allow_keys
                    && !self.deletion.confirm
                    && ui.is_enabled()
                    && !ui.ctx().text_edit_focused()
                    && !egui::Popup::is_any_open(ui.ctx());
                if fold.clicked()
                    || (keys && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)))
                {
                    self.open = false;
                    self.player.stop();
                    ui.ctx().request_repaint();
                    return;
                }
                let Some(tab) = editor.active_tab() else {
                    return;
                };
                let targets = scene.animation_targets(tab);
                let Some(mut index) = self.resolve(tab.id, tab.selected_node(), targets) else {
                    let c = r.center();
                    p.text(
                        c - vec2(0., 11.),
                        Align2::CENTER_CENTER,
                        "Нет доступных анимаций",
                        FontId::proportional(14.),
                        TEXT,
                    );
                    p.text(
                        c + vec2(0., 12.),
                        Align2::CENTER_CENTER,
                        "Покажите модель со скелетом или клипами GLB / FBX.",
                        FontId::proportional(12.),
                        MUTED,
                    );
                    return;
                };
                if self.deletion.busy() {
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        "Удаление анимации…",
                        FontId::proportional(14.),
                        MUTED,
                    );
                    return;
                }
                let now = ui.input(|i| i.time);
                let left = r.left() + 14.;
                let top = r.top() + 8.;
                let right = close.left() - 8.;
                let controls_width = if narrow { 0. } else { 415. };
                let width = (right - left - controls_width).max(1.);
                let character_w = (width * 0.33).clamp(146., 284.);
                let character = Rect::from_min_size(pos2(left, top), vec2(character_w - 36., 30.));
                if let Some(next) = picker::target(ui, character, targets, index) {
                    index = next;
                    self.bind(Some((tab.id, targets[next].rig)));
                    let selected = Target::Node(targets[next].rig.node);
                    let tab = editor.tab();
                    tab.selection.replace(Some(selected));
                    tab.reveal_in_tree = Some(selected);
                }
                let target = &targets[index];
                let fit = Rect::from_min_size(character.right_top() + vec2(6., 0.), vec2(30., 30.));
                if allow_keys {
                    let response = Button::icon_only(Icon::Fit, "Показать модель целиком")
                        .tint(MUTED)
                        .show_at(ui, fit, "animation.fit");
                    inspect::response(ui, "animation.fit", "button", &response);
                    if response.clicked() {
                        focus = Some(scene.animation_bounds(target));
                    }
                }
                let field = Rect::from_min_max(
                    fit.right_top() + vec2(8., 0.),
                    pos2(left + width, top + 30.),
                );
                let clip = if target.skinned {
                    let import = field.with_min_x(field.right() - 74.);
                    self.fbx(ui, import, editor, scene, target);
                    field.with_max_x(import.left() - 6.)
                } else {
                    field
                };
                let error_rect =
                    Rect::from_min_max(pos2(left, top + 36.), r.right_bottom() - vec2(14., 4.));
                if self.show_error(ui, error_rect) {
                    return;
                }
                if target.clips.is_empty() {
                    p.text(
                        error_rect.center(),
                        Align2::CENTER_CENTER,
                        "Выберите «+ FBX» или перетащите файл сюда.",
                        FontId::proportional(12.),
                        MUTED,
                    );
                    return;
                }
                self.player.clip = self.player.clip.min(target.clips.len() - 1);
                let trash = clip.with_min_x(clip.right() - 30.);
                let clip = clip.with_max_x(trash.left() - 6.);
                if let Some(index) = self.play_import.take().filter(|&i| i < target.clips.len()) {
                    self.player.start(target, index, now);
                }
                self.player
                    .advance(target.clips[self.player.clip].duration, now);
                if let Some(next) =
                    picker::clip(ui, clip, target, self.player.clip, &mut self.query)
                {
                    self.player.start(target, next, now);
                }
                if self.import.is_none() {
                    self.delete_button(ui, trash, editor, scene, target);
                }
                let controls = if narrow {
                    Rect::from_min_max(pos2(left, top + 35.), pos2(r.right() - 14., top + 69.))
                } else {
                    Rect::from_min_max(pos2(field.right() + 14., top - 2.), pos2(right, top + 32.))
                };
                if keys
                    && !ui.ctx().egui_wants_keyboard_input()
                    && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space))
                {
                    self.player
                        .toggle(target.clips[self.player.clip].duration, now);
                }
                self.player.transport(ui, controls, target, now);
                let timeline = Rect::from_min_max(
                    pos2(left + 4., controls.bottom() + 3.),
                    r.right_bottom() - vec2(18., 5.),
                );
                self.player
                    .timeline(ui, timeline, target.clips[self.player.clip].duration);
                if self.player.last_tick.is_some() {
                    ui.ctx().request_repaint();
                }
            });
        focus
    }
}

#[cfg(test)]
#[path = "../../../../ai-tests/editor/checks/animation_ui.rs"]
mod tests;
