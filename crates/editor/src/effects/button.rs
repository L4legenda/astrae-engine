use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};

use super::{Uniform, fullscreen};

struct ButtonPipeline {
    manager_srgb: bool,
    pipeline: wgpu::RenderPipeline,
    uniforms: std::collections::HashMap<egui::Id, (u64, Uniform)>,
    frame: u64,
}

pub fn install_buttons(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    manager: bool,
) {
    let shader = if manager {
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/manager_action.wgsl")
        )
    } else {
        concat!(
            include_str!("../shaders/fullscreen.wgsl"),
            include_str!("../shaders/button.wgsl")
        )
    };
    let pipeline = fullscreen(device, format, shader, wgpu::BlendState::ALPHA_BLENDING);
    renderer.callback_resources.insert(ButtonPipeline {
        manager_srgb: manager && format.is_srgb(),
        pipeline,
        uniforms: Default::default(),
        frame: 0,
    });
}

type ButtonUniform = [[f32; 4]; 5];

struct ButtonFx {
    id: egui::Id,
    frame: u64,
    values: ButtonUniform,
}

#[derive(Clone, Default)]
struct ButtonMotion {
    hover: f32,
    press: f32,
    was_pressed: bool,
    keyboard_pulse: bool,
    last_frame: Option<f64>,
    ripple: Option<(f64, egui::Vec2)>,
    activation: Option<(f64, egui::Vec2)>,
    pointer: Option<egui::Vec2>,
}

enum ButtonStyle {
    Editor {
        strength: f32,
        border: f32,
        afterglow: bool,
    },
    Dialogue {
        primary: bool,
        corners: egui::CornerRadius,
    },
    Manager(ManagerActionFx),
}

#[derive(Clone, Copy, Default)]
pub struct ManagerActionFx {
    pub primary: bool,
    pub selected: bool,
    pub keyboard_activation: bool,
}

impl ManagerActionFx {
    pub fn paint(self, ui: &egui::Ui, response: &egui::Response, radius: f32) -> egui::Vec2 {
        paint_button_effect(ui, response, radius, ButtonStyle::Manager(self))
    }
}

pub fn button_fx(ui: &egui::Ui, response: egui::Response) -> egui::Response {
    paint_button_fx(ui, &response, 0.85, 4.);
    response
}

pub fn paint_button_fx(ui: &egui::Ui, response: &egui::Response, strength: f32, radius: f32) {
    paint_editor_button(ui, response, radius, strength, 0., true);
}

pub fn paint_regular_button_fx(ui: &egui::Ui, response: &egui::Response, radius: f32) {
    paint_editor_button(ui, response, radius, 1., 1., false);
}

pub fn paint_outline_button_fx(ui: &egui::Ui, response: &egui::Response, radius: f32) {
    paint_editor_button(ui, response, radius, 0.75, 1., false);
}

/// Let the originating ripple finish while a picker or a modal above the
/// graph owns input. Disabled controls still cannot start a new interaction.
pub fn paint_dialogue_button_fx(
    ui: &egui::Ui,
    response: &egui::Response,
    corners: egui::CornerRadius,
    primary: bool,
) {
    paint_button_effect(ui, response, 0., ButtonStyle::Dialogue { primary, corners });
}

fn paint_editor_button(
    ui: &egui::Ui,
    response: &egui::Response,
    radius: f32,
    strength: f32,
    border: f32,
    afterglow: bool,
) {
    paint_button_effect(
        ui,
        response,
        radius,
        ButtonStyle::Editor {
            strength,
            border,
            afterglow,
        },
    );
}

fn paint_button_effect(
    ui: &egui::Ui,
    response: &egui::Response,
    radius: f32,
    style: ButtonStyle,
) -> egui::Vec2 {
    let rect = response.rect;
    let dialogue = matches!(style, ButtonStyle::Dialogue { .. });
    if (!response.enabled() && !dialogue) || !rect.is_positive() || !ui.is_rect_visible(rect) {
        return egui::Vec2::ZERO;
    }
    let ctx = ui.ctx();
    let id = response.id.with("button_motion");
    let (time, frame_delta, focused, primary_down) = ctx.input(|input| {
        (
            input.time,
            input.stable_dt,
            input.focused,
            input.pointer.primary_down(),
        )
    });
    let manager = matches!(style, ButtonStyle::Manager(_));
    let (strength, ripple_end, click_afterglow, keyboard_shortcut) = match style {
        ButtonStyle::Editor {
            strength,
            afterglow,
            ..
        } => (strength, 1.2, afterglow, false),
        ButtonStyle::Dialogue { primary, .. } => {
            (if primary { 0.6 } else { 1. }, 1.2, false, false)
        }
        ButtonStyle::Manager(fx) => (1., 0.85, false, fx.keyboard_activation),
    };
    let hovered = response.hovered();
    let pressed =
        response.enabled() && response.is_pointer_button_down_on() && (!manager || primary_down);
    let activated = keyboard_shortcut || response.clicked();
    let activated_from_key = manager
        && (keyboard_shortcut || (activated && !response.clicked_by(egui::PointerButton::Primary)));
    let uv = |point: egui::Pos2| {
        ((point - rect.min) / rect.size()).clamp(egui::Vec2::ZERO, egui::Vec2::splat(1.))
    };
    let focus_strength =
        if dialogue && response.enabled() && crate::theme::keyboard_focused(ui, response) {
            0.5
        } else {
            0.
        };
    let hover_target = if hovered { 1. } else { focus_strength };
    let cursor = response.hover_pos().map(uv);
    let activation_at = response.interact_pointer_pos().map(uv);
    let center = egui::Vec2::splat(0.5);
    let values = ctx.data_mut(|memory| {
        if !focused {
            memory.remove::<ButtonMotion>(id);
            return None;
        }
        let mut motion = memory.get_temp::<ButtonMotion>(id).unwrap_or_default();
        let delta = motion
            .last_frame
            .map_or(frame_delta, |last| (time - last) as f32)
            .clamp(0., 0.05);
        let smooth = |value: f32, target: f32, rate: f32| {
            let next = target + (value - target) * (-delta * rate).exp();
            if (next - target).abs() < 0.001 {
                target
            } else {
                next
            }
        };
        if cursor.is_some() {
            motion.pointer = cursor;
        }
        let pointer = motion.pointer.unwrap_or(center);
        if !motion.was_pressed && (pressed || activated) {
            let origin = if manager && !activated_from_key {
                activation_at.or(cursor).unwrap_or(center)
            } else if !activated_from_key && hovered {
                pointer
            } else {
                center
            };
            motion.ripple = Some((time, origin));
            motion.keyboard_pulse = !pressed;
        }
        if activated && click_afterglow {
            let origin = if motion.was_pressed {
                motion.ripple.map_or(pointer, |(_, origin)| origin)
            } else {
                activation_at.unwrap_or(center)
            };
            motion.activation = Some((time, origin));
        }
        let (age, origin) = motion
            .ripple
            .map_or((ripple_end, center), |(start, origin)| {
                (((time - start) as f32).clamp(0., ripple_end), origin)
            });
        let (click_age, click_origin) =
            motion.activation.map_or((0.55, center), |(start, origin)| {
                (((time - start) as f32).clamp(0., 0.55), origin)
            });
        let pressure = if pressed {
            1.
        } else if motion.keyboard_pulse && age < 0.18 {
            0.8 * (1. - age / 0.18)
        } else {
            0.
        };
        motion.hover = smooth(motion.hover, hover_target, 14.);
        motion.press = smooth(motion.press, pressure, 26.);
        motion.was_pressed = pressed;
        motion.last_frame = Some(time);
        if motion.hover == 0.
            && motion.press == 0.
            && age >= ripple_end
            && click_age >= 0.55
            && !hovered
            && !pressed
        {
            memory.remove::<ButtonMotion>(id);
            return None;
        }
        let result = (
            motion.hover,
            motion.press,
            age,
            pointer,
            origin,
            click_age,
            click_origin,
            motion.hover != hover_target
                || motion.press != pressure
                || age < ripple_end
                || click_age < 0.55,
        );
        memory.insert_temp(id, motion);
        Some(result)
    });
    let keyboard_focus = manager && focused && crate::theme::keyboard_focused(ui, response);
    let selection = match style {
        ButtonStyle::Manager(fx) => {
            ctx.animate_bool_with_time(id.with("selection"), fx.selected, 0.22)
        }
        _ => 0.,
    };
    let idle_effect =
        matches!(style, ButtonStyle::Manager(fx) if fx.primary) || selection > 0. || keyboard_focus;
    if values.is_none() && !idle_effect {
        return egui::Vec2::ZERO;
    }
    let (hover, press, age, pointer, origin, click_age, click_origin, animating) =
        values.unwrap_or((0., 0., ripple_end, center, center, 0.55, center, false));
    let scale = ctx.pixels_per_point();
    let details = match style {
        ButtonStyle::Editor { border, .. } => {
            [click_age, click_origin.x, click_origin.y, border * scale]
        }
        ButtonStyle::Dialogue { .. } => [click_age, click_origin.x, click_origin.y, 0.],
        ButtonStyle::Manager(fx) => [
            f32::from(fx.primary),
            selection,
            f32::from(keyboard_focus),
            0.,
        ],
    };
    // Match the individual corners of split controls, including the
    // flat seam between a card's title and its delete button.
    let radii = match style {
        ButtonStyle::Dialogue { corners: c, .. } => {
            [c.nw, c.ne, c.sw, c.se].map(|r| f32::from(r) * scale)
        }
        _ => [radius * scale; 4],
    };
    let values = [
        [hover, press, age, strength],
        [pointer.x, pointer.y, origin.x, origin.y],
        [
            rect.width() * scale,
            rect.height() * scale,
            time as f32,
            radius * scale,
        ],
        details,
        radii,
    ];
    ui.painter().add(Callback::new_paint_callback(
        rect,
        ButtonFx {
            id: response.id,
            frame: ctx.cumulative_frame_nr(),
            values,
        },
    ));
    if animating {
        ctx.request_repaint();
    } else {
        super::request_ambient_frame(ctx);
    }
    egui::vec2(0., 1.4 * press - 0.8 * hover)
}

impl CallbackTrait for ButtonFx {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let effect = resources
            .get_mut::<ButtonPipeline>()
            .expect("installed button effects");
        if effect.frame != self.frame {
            effect.frame = self.frame;
            effect
                .uniforms
                .retain(|_, (last, _)| self.frame.saturating_sub(*last) <= 90);
        }
        let (last, data) = effect.uniforms.entry(self.id).or_insert_with(|| {
            (
                self.frame,
                Uniform::new(device, &effect.pipeline, size_of::<ButtonUniform>() as u64),
            )
        });
        *last = self.frame;
        let mut values = self.values;
        if effect.manager_srgb {
            values[3][3] = 1.;
        }
        data.write(queue, values.as_flattened());
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let effect = resources
            .get::<ButtonPipeline>()
            .expect("installed button effects");
        pass.set_pipeline(&effect.pipeline);
        pass.set_bind_group(0, &effect.uniforms[&self.id].1.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Response, Sense, vec2};

    use super::*;

    #[test]
    fn manager_ripple_tracks_mouse_press_and_centers_keyboard_activation() {
        let ctx = Context::default();
        let frame = |time, events, keyboard_activation| {
            let mut response = None;
            let input = RawInput {
                time: Some(time),
                events,
                ..Default::default()
            };
            crate::checks::ui_frame(&ctx, input, |ui| {
                let button = ui.allocate_response(vec2(120., 36.), Sense::click());
                ManagerActionFx {
                    keyboard_activation,
                    ..Default::default()
                }
                .paint(ui, &button, 6.);
                response = Some(button);
            });
            response.unwrap()
        };
        let motion = |button: &Response| {
            ctx.data(|data| {
                data.get_temp::<ButtonMotion>(button.id.with("button_motion"))
                    .unwrap()
            })
        };
        let idle = frame(0., vec![], false);
        let origin = vec2(0.25, 0.75);
        let point = idle.rect.lerp_inside(origin);
        let hover = frame(0.05, vec![Event::PointerMoved(point)], false);
        assert!(motion(&hover).hover > 0.);
        assert_eq!(motion(&hover).press, 0.);

        let button_event = |pos: Pos2, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let down = frame(0.10, vec![button_event(point, true)], false);
        assert!(motion(&down).press > 0.);
        assert_eq!(motion(&down).ripple.unwrap().1, origin);
        assert_eq!(down.rect, idle.rect);

        let up = frame(0.15, vec![button_event(point + vec2(2., 0.), false)], false);
        assert!(up.clicked());
        assert_eq!(motion(&up).ripple.unwrap().1, origin);
        assert_eq!(up.rect, idle.rect);

        let keyboard = frame(0.20, vec![], true);
        assert_eq!(motion(&keyboard).ripple.unwrap().1, vec2(0.5, 0.5));
    }
}
