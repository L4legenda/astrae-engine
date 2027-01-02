//! Opt-in, immediate-mode diagnostics for windowed players.
//! Games supply their widgets through the closure passed to [DebugMenu::draw].
mod layer;
mod panel;
mod stats;

use astrae_render::Gpu;
pub use egui;
use layer::Layer;
use stats::History;
use std::time::Instant;
use winit::{
    event::{DeviceId, ElementState, Modifiers, WindowEvent},
    keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey},
    window::Window,
};

/// Choose how much of the shared diagnostics to show around project widgets.
#[derive(Clone, Copy, Debug, Default)]
pub enum DebugLayout {
    #[default]
    Full,
    /// A pinnable FPS readout and optional time controls. Omit playback on
    /// screens where there is no simulation, such as a game's main menu.
    Compact { playback: bool },
}

/// One decision per simulation frame. Rendering and wall-clock measurements
/// continue even when the simulation is paused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tick {
    Run(f64),
    Pause,
    Step,
}

impl Tick {
    /// Variable-rate games can use this for both their clamped frame interval
    /// and their independent, uncapped animation timers.
    pub fn seconds(self, elapsed: f64) -> Option<f64> {
        match self {
            Self::Run(speed) => Some(elapsed * speed),
            Self::Pause => None,
            Self::Step => Some(1. / 60.),
        }
    }
}

#[derive(Default)]
struct Controls {
    open: bool,
    escape_to_widgets: bool,
    pinned: bool,
    paused: bool,
    step: bool,
    speed: usize,
    system: bool,
}

const SPEEDS: [(f64, &str); 4] = [(1., "1×"), (0.25, "0.25×"), (0.5, "0.5×"), (2., "2×")];

impl Controls {
    fn escape_closes(&self, key: &Key) -> bool {
        self.open && !self.escape_to_widgets && matches!(key, Key::Named(NamedKey::Escape))
    }

    fn close_hint(&self) -> &'static str {
        if self.escape_to_widgets {
            "Закрыть (Ё / ~)"
        } else {
            "Закрыть (Ё / ~ или Esc)"
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.paused = false;
        self.step = false;
    }

    fn tick(&mut self) -> Tick {
        if !self.paused {
            Tick::Run(SPEEDS[self.speed].0)
        } else if std::mem::take(&mut self.step) {
            Tick::Step
        } else {
            Tick::Pause
        }
    }
}

fn toggle_key(
    physical: PhysicalKey,
    logical: &Key,
    modifiers: ModifiersState,
    editing: bool,
) -> bool {
    !editing
        && !modifiers
            .intersects(ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SUPER)
        && (physical == PhysicalKey::Code(KeyCode::Backquote)
            || matches!(logical, Key::Character(s) if matches!(s.as_str(), "ё" | "Ё" | "`" | "~")))
}

fn enabled(debug: bool, preview: Option<&str>) -> bool {
    debug || preview == Some("1")
}

/// Drop queued clicks and held controls when moving input between two egui layers.
pub fn cancel_input(input: &mut egui_winit::State) {
    input.egui_input_mut().events.clear();
    let ctx = input.egui_ctx();
    ctx.stop_dragging();
    ctx.input_mut(|i| {
        i.pointer = Default::default();
        i.keys_down.clear();
        i.modifiers = Default::default();
    });
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
}

/// Create once per player window. No graphics or input resources are allocated
/// until the menu is first opened.
pub struct DebugMenu {
    enabled: bool,
    controls: Controls,
    history: History,
    last: Option<Instant>,
    modifiers: Modifiers,
    cursor: Option<(DeviceId, winit::dpi::PhysicalPosition<f64>)>,
    layer: Option<Box<Layer>>,
}

impl Default for DebugMenu {
    fn default() -> Self {
        Self {
            enabled: enabled(
                cfg!(debug_assertions),
                std::env::var("ASTRAE_EDITOR_PREVIEW").ok().as_deref(),
            ),
            controls: Controls::default(),
            history: History::default(),
            last: None,
            modifiers: Modifiers::default(),
            cursor: None,
            layer: None,
        }
    }
}

impl DebugMenu {
    /// Keep this menu open on Escape. Its widgets can use Escape to cancel an
    /// edit without passing the key through to the game underneath.
    pub fn with_escape_for_widgets(mut self) -> Self {
        self.controls.escape_to_widgets = true;
        self
    }

    pub fn is_open(&self) -> bool {
        self.controls.open
    }

    pub fn tick(&mut self) -> Tick {
        self.controls.tick()
    }

    /// Route before any other input. Return true to stop propagation. Clear
    /// held game controls on entry. Window lifecycle events always pass through.
    pub fn on_window_event(
        &mut self,
        window: &Window,
        event: &WindowEvent,
        editing_text: bool,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        match event {
            WindowEvent::ModifiersChanged(state) => self.modifiers = *state,
            WindowEvent::CursorMoved {
                device_id,
                position,
            } => self.cursor = Some((*device_id, *position)),
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::Focused(false) => {
                self.modifiers = Modifiers::default();
                self.cursor = None;
                self.last = None;
            }
            WindowEvent::Resized(_) | WindowEvent::Occluded(_) | WindowEvent::Focused(true) => {
                self.last = None
            }
            WindowEvent::KeyboardInput {
                event: key,
                is_synthetic,
                ..
            } => {
                let open = self.is_open();
                let editing = if open {
                    self.layer.as_ref().is_some_and(|l| l.editing())
                } else {
                    editing_text
                };
                let toggle = toggle_key(
                    key.physical_key,
                    &key.logical_key,
                    self.modifiers.state(),
                    editing,
                );
                if toggle || self.controls.escape_closes(&key.logical_key) {
                    if !is_synthetic && key.state == ElementState::Pressed && !key.repeat {
                        if open {
                            self.controls.close();
                            if let Some(layer) = &mut self.layer {
                                layer.release(window);
                            }
                        } else {
                            self.controls.open = true;
                            let layer = self
                                .layer
                                .get_or_insert_with(|| Box::new(Layer::new(window)));
                            // A lazily created egui-winit state missed the initial focus
                            // and cursor events. A stationary mouse must work immediately.
                            layer.event(window, &WindowEvent::Focused(window.has_focus()));
                            layer.event(window, &WindowEvent::ModifiersChanged(self.modifiers));
                            if let Some((device_id, position)) = self.cursor {
                                layer.event(
                                    window,
                                    &WindowEvent::CursorMoved {
                                        device_id,
                                        position,
                                    },
                                );
                            } else {
                                layer.event(
                                    window,
                                    &WindowEvent::CursorLeft {
                                        device_id: DeviceId::dummy(),
                                    },
                                );
                            }
                        }
                        window.request_redraw();
                    }
                    return true;
                }
            }
            _ => {}
        }
        if let Some(layer) = &mut self.layer
            && (self.controls.open || matches!(event, WindowEvent::ScaleFactorChanged { .. }))
        {
            layer.event(window, event);
        }
        self.is_open()
            && matches!(
                event,
                WindowEvent::KeyboardInput { .. }
                    | WindowEvent::Ime(_)
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::MouseWheel { .. }
                    | WindowEvent::CursorMoved { .. }
                    | WindowEvent::CursorLeft { .. }
                    | WindowEvent::CursorEntered { .. }
                    | WindowEvent::Touch(_)
                    | WindowEvent::PinchGesture { .. }
                    | WindowEvent::RotationGesture { .. }
                    | WindowEvent::PanGesture { .. }
                    | WindowEvent::DoubleTapGesture { .. }
            )
    }

    /// Call after submitting the scene and before presenting its texture.
    /// Like all egui code the callback may run more than once during layout.
    /// Collect game actions here and apply them once after this call.
    pub fn draw(
        &mut self,
        window: &Window,
        gpu: &Gpu,
        target: &wgpu::TextureView,
        game_ui: impl FnMut(&mut egui::Ui),
    ) {
        self.draw_with_layout(window, gpu, target, DebugLayout::Full, game_ui);
    }

    /// Like [Self::draw], with a layout chosen for the current game screen.
    pub fn draw_with_layout(
        &mut self,
        window: &Window,
        gpu: &Gpu,
        target: &wgpu::TextureView,
        layout: DebugLayout,
        mut game_ui: impl FnMut(&mut egui::Ui),
    ) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.last.replace(now) {
            self.history.push((now - last).as_secs_f32() * 1000.);
        }
        let controls = &mut self.controls;
        if !(controls.open || controls.pinned || controls.speed != 0) {
            return;
        }
        let Some(layer) = &mut self.layer else { return };
        let was_open = controls.open;
        let size = [target.texture().width(), target.texture().height()];
        layer.paint(window, gpu, target, was_open, |ctx, adapter| {
            panel::show(
                ctx,
                controls,
                &mut self.history,
                size,
                adapter,
                layout,
                &mut game_ui,
            );
        });
        if was_open && !controls.open {
            layer.release(window);
        }
    }
}

#[cfg(test)]
mod tests;
