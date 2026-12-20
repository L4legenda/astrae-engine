//! Pointer gestures shared by numeric widgets and editable numeric drafts.
use egui::{
    CursorIcon, DragValue, Event, Id, Key, Modifiers, MouseWheelUnit, Rect, Response, Sense,
    TextEdit, Ui, Widget,
    emath::Numeric,
    text::{CCursor, CCursorRange},
};
use std::ops::RangeInclusive;

#[cfg(test)]
#[path = "../../../../ai-tests/editor/number.rs"]
mod tests;

const HINT: &str = "Прокрутите колесо или потяните по горизонтали.\nЩёлкните для ввода числа.";

// A single wheel notch is smoothed over multiple frames by egui. Once a
// field used it, don't let the tail scroll its parent even if the mouse moves.
#[derive(Default)]
struct WheelCapture(bool);

impl egui::Plugin for WheelCapture {
    fn debug_name(&self) -> &'static str {
        "Numeric input wheel"
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        if self.0 {
            ui.input_mut(|i| {
                if !i.is_scrolling()
                    || i.events
                        .iter()
                        .any(|e| matches!(e, Event::MouseWheel { .. }))
                {
                    self.0 = false;
                } else {
                    i.smooth_scroll_delta.y = 0.;
                }
            });
        }
    }
}

/// Count raw notches only, accumulating fractional touchpad movement per field.
pub fn wheel(ui: &Ui, response: &Response) -> i64 {
    let id = response.id.with("wheel");
    if !response.enabled() || !response.contains_pointer() {
        ui.data_mut(|d| d.remove::<f32>(id));
        return 0;
    }
    let delta = ui.input_mut(|input| {
        let mut amount = 0.;
        input.events.retain(|e| {
            if let Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } = e
                && delta.y != 0.
                && !modifiers.command
                && !modifiers.ctrl
                && !modifiers.shift
            {
                amount += match unit {
                    MouseWheelUnit::Point => delta.y / 30.,
                    MouseWheelUnit::Line | MouseWheelUnit::Page => delta.y,
                };
                false
            } else {
                true
            }
        });
        if amount != 0. {
            input.smooth_scroll_delta.y = 0.;
        }
        amount
    });
    if delta == 0. {
        return 0;
    }
    ui.ctx().plugin_or_default::<WheelCapture>().lock().0 = true;
    ui.data_mut(|data| {
        let pending = data.get_temp_mut_or_default::<f32>(id);
        *pending += delta;
        let steps = pending.trunc();
        *pending -= steps;
        steps as i64
    })
}

fn arrow_steps(ui: &Ui, id: Id) -> i64 {
    if !ui.is_enabled() || !ui.memory(|m| m.has_focus(id)) {
        return 0;
    }
    ui.input_mut(|i| {
        i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as i64
            - i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as i64
    })
}

// Measure from the press, not from a value rounded on the previous frame.
fn adjust<T: Copy + Send + Sync + 'static>(
    ui: &Ui,
    response: &Response,
    value: T,
    points_per_step: f32,
    keys: i64,
    allow_wheel: bool,
    add: impl FnOnce(T, i64) -> T,
) -> Option<T> {
    if response.dragged_by(egui::PointerButton::Primary) && !response.has_focus() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        let id = response.id.with("origin");
        let x = response.total_drag_delta()?.x;
        // Apply Shift only to new movement. Changing precision halfway
        // through a drag must not jump back toward the original value.
        let fine = ui.input(|i| i.modifiers.shift_only());
        let (start, distance) = ui.data_mut(|d| {
            let initial = (value, 0.0_f32, 0.0_f32);
            let state = d.get_temp_mut_or(id, initial);
            if response.drag_started() {
                *state = initial;
            }
            let (start, last_x, tenths) = state;
            *tenths += (x - *last_x) * if fine { 1. } else { 10. };
            *last_x = x;
            (*start, *tenths / 10.)
        });
        let steps = (distance / points_per_step).trunc();
        return Some(if steps == 0. {
            start
        } else {
            add(start, steps as i64)
        });
    }
    let steps = if allow_wheel {
        wheel(ui, response).saturating_add(keys)
    } else {
        keys
    };
    (steps != 0).then(|| add(value, steps))
}

fn parse(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .replace('−', "-")
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

/// Keep DragValue's keyboard, accessibility and formatting support, but
/// use the same horizontal gesture as the dialogue editor.
pub fn value<N: Numeric>(
    value: &mut N,
    range: RangeInclusive<N>,
    speed: f64,
    configure: impl for<'a> FnOnce(DragValue<'a>) -> DragValue<'a>,
) -> impl Widget {
    value_with_mode(value, range, speed, false, configure)
}

pub fn value_with_mode<N: Numeric>(
    value: &mut N,
    range: RangeInclusive<N>,
    speed: f64,
    deferred: bool,
    configure: impl for<'a> FnOnce(DragValue<'a>) -> DragValue<'a>,
) -> impl Widget {
    value_control(value, range, speed, deferred, true, configure)
}

/// The inspector is a scrolling form. A wheel gesture here must not silently
/// change the value under the pointer.
pub fn inspector<N: Numeric>(
    value: &mut N,
    range: RangeInclusive<N>,
    speed: f64,
    configure: impl for<'a> FnOnce(DragValue<'a>) -> DragValue<'a>,
) -> impl Widget {
    value_control(value, range, speed, true, false, configure)
}

fn value_control<N: Numeric>(
    value: &mut N,
    range: RangeInclusive<N>,
    speed: f64,
    deferred: bool,
    allow_wheel: bool,
    configure: impl for<'a> FnOnce(DragValue<'a>) -> DragValue<'a>,
) -> impl Widget {
    move |ui: &mut Ui| {
        let id = ui.next_auto_id();
        let pending = id.with("pending-number");
        let ctx = ui.ctx().clone();
        if !deferred || !ui.memory(|m| m.has_focus(id)) {
            ui.data_mut(|d| d.remove::<f64>(pending));
        }
        let dragging = ui.ctx().is_being_dragged(id);
        let keys = arrow_steps(ui, id);
        // Slow integer scrubs can take several pixels per unit. Wheel and
        // keyboard steps must still change the value by a whole unit.
        let step = if N::INTEGRAL { speed.max(1.) } else { speed };
        let (min, max) = (range.start().to_f64(), range.end().to_f64());
        let widget = DragValue::from_get_set(|input| {
            if !dragging
                && let Some(v) = input
                && v.is_finite()
            {
                *value = N::from_f64(v.clamp(min, max));
            }
            value.to_f64()
        })
        .range(range)
        .speed(step)
        .clamp_existing_to_range(false);
        // egui keeps DragValue's text private. Track valid drafts through its parser
        // so arrows and wheel step from the visible input before focus is lost.
        let widget = if deferred {
            widget.custom_parser(move |text| {
                let parsed = parse(text);
                if ctx.memory(|m| m.has_focus(id)) {
                    ctx.data_mut(|d| {
                        if let Some(n) = parsed {
                            d.insert_temp(pending, n);
                        } else {
                            d.remove::<f64>(pending);
                        }
                    });
                    None
                } else {
                    parsed
                }
            })
        } else {
            widget.custom_parser(parse)
        };
        let widget = if N::INTEGRAL {
            widget.max_decimals(0)
        } else {
            widget
        };
        let hint = if allow_wheel {
            HINT
        } else {
            "Потяните влево или вправо. Shift для точной настройки.\nНажмите для ввода числа, Enter для подтверждения."
        };
        let mut response = ui.add(configure(widget)).on_hover_text(hint);
        let points = (step / speed) as f32;
        let next = adjust(
            ui,
            &response,
            value.to_f64(),
            points,
            keys,
            allow_wheel,
            |start, steps| {
                // Step from the pending keyboard input, then retire the draft
                // even if we hit a bound.
                let start = if response.has_focus() {
                    ui.data_mut(|d| d.remove_temp::<f64>(pending))
                        .unwrap_or(start)
                } else {
                    start
                };
                (start + steps as f64 * step).clamp(min, max)
            },
        );
        if let Some(next) = next.map(N::from_f64)
            && next != *value
        {
            *value = next;
            response.mark_changed();
            ui.ctx().request_repaint();
        }
        response
    }
}

/// Drafts keep incomplete input (a minus, an empty field, etc.) until the
/// owning form validates it. Integers never pass through a float.
pub enum DraftNumber {
    Integer,
    Decimal {
        range: RangeInclusive<f32>,
        mixed: Option<f32>,
    },
}

pub fn draft(
    ui: &Ui,
    rect: Rect,
    mut edit: Response,
    text: &mut String,
    kind: DraftNumber,
) -> Response {
    let sense = if edit.has_focus() {
        Sense::hover()
    } else {
        Sense::CLICK | Sense::DRAG
    };
    let drag = ui.interact(rect, edit.id.with("drag"), sense);
    if !edit.has_focus() && drag.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if drag.clicked() {
        edit.request_focus();
    }
    if (edit.gained_focus() || drag.clicked())
        && let Some(mut state) = TextEdit::load_state(ui.ctx(), edit.id)
    {
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(text.chars().count()),
        )));
        state.store(ui.ctx(), edit.id);
    }
    let keys = arrow_steps(ui, edit.id);
    let next = match kind {
        DraftNumber::Integer => text.trim().parse::<i64>().ok().and_then(|n| {
            adjust(ui, &drag, n, 6., keys, true, i64::saturating_add)
                .filter(|v| *v != n)
                .map(|v| v.to_string())
        }),
        DraftNumber::Decimal { range, mixed } => {
            let current = if text == "—" {
                mixed
            } else {
                text.trim().replace(',', ".").parse::<f32>().ok()
            };
            current.filter(|n| n.is_finite()).and_then(|n| {
                adjust(ui, &drag, n, 6., keys, true, |start, steps| {
                    (start + steps as f32).clamp(*range.start(), *range.end())
                })
                .filter(|v| *v != n)
                .map(|v| v.to_string())
            })
        }
    };
    if let Some(next) = next {
        *text = next;
        edit.mark_changed();
        ui.ctx().request_repaint();
    }
    edit.union(drag).on_hover_text(HINT)
}
