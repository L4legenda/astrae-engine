//! Native pen details missing from winit mouse events. Feed one ordered
//! touch / pointer stream to the existing canvas and controls.
use egui::{Event, PointerButton, Pos2, RawInput, TouchPhase};

#[cfg(windows)]
mod barrel;
#[cfg(windows)]
mod wintab;

#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
struct PenPan {
    start: Option<Pos2>,
    point: Pos2,
}

#[derive(Default)]
pub(super) struct Tablet {
    contact: Option<Pos2>,
    #[cfg(any(windows, test))]
    panning: Option<Pos2>,
    #[cfg(any(windows, test))]
    modifiers: egui::Modifiers,
    #[cfg(windows)]
    driver: wintab::Tablet,
}

fn touch(pos: Pos2, pressure: f32, phase: TouchPhase) -> Event {
    Event::Touch {
        device_id: egui::TouchDeviceId(u64::MAX),
        id: egui::TouchId(u64::MAX),
        phase,
        pos,
        force: Some(pressure.clamp(0., 1.)),
    }
}

#[cfg(any(target_os = "macos", test))]
impl Tablet {
    #[cfg(target_os = "macos")]
    pub(super) fn reset(&mut self) {
        self.contact = None;
    }

    #[cfg(target_os = "macos")]
    pub(super) fn annotate(&mut self, input: &mut RawInput, first: usize) {
        use objc2_app_kit::{NSApplication, NSEventSubtype, NSEventType};
        use objc2_foundation::MainThreadMarker;
        if !input.focused {
            self.reset();
            return;
        }
        if first >= input.events.len()
            || !matches!(
                input.events.last(),
                Some(
                    Event::PointerButton {
                        button: PointerButton::Primary,
                        ..
                    } | Event::PointerMoved(_)
                )
            )
        {
            return;
        }
        let pressure = MainThreadMarker::new()
            .and_then(|main| NSApplication::sharedApplication(main).currentEvent())
            .and_then(|event| {
                // SAFETY: read the current AppKit event on its main thread. Only
                // tablet points carry stylus pressure, never ordinary trackpad clicks.
                unsafe {
                    match event.r#type() {
                        NSEventType::TabletPoint => Some(event.pressure()),
                        NSEventType::LeftMouseDown
                        | NSEventType::LeftMouseDragged
                        | NSEventType::LeftMouseUp
                            if event.subtype() == NSEventSubtype::TabletPoint =>
                        {
                            Some(event.pressure())
                        }
                        _ => None,
                    }
                }
            });
        self.tag_mouse(input, pressure);
    }

    /// Preserve winit's window coordinates, modifiers and focus handling.
    fn tag_mouse(&mut self, input: &mut RawInput, pressure: Option<f32>) {
        let pressure = pressure.filter(|p| p.is_finite());
        let (pos, phase) = match input.events.last() {
            Some(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                ..
            }) if pressure.is_some() => {
                self.contact = Some(*pos);
                (*pos, TouchPhase::Start)
            }
            Some(Event::PointerMoved(pos)) if self.contact.is_some() && pressure.is_some() => {
                self.contact = Some(*pos);
                (*pos, TouchPhase::Move)
            }
            Some(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                ..
            }) if self.contact.take().is_some() => (*pos, TouchPhase::End),
            _ => return,
        };
        input.events.insert(
            input.events.len() - 1,
            touch(pos, pressure.unwrap_or(0.), phase),
        );
    }
}

#[cfg(any(windows, test))]
impl Tablet {
    #[cfg(windows)]
    pub(super) fn collect(
        &mut self,
        window: &winit::window::Window,
        density: f32,
        input: &mut RawInput,
        editing: bool,
    ) {
        self.update_modifiers(input);
        if !editing {
            if self.contact.is_some() || self.panning.is_some() {
                self.release(input);
            }
            self.driver = Default::default();
            return;
        }
        let (pan, handled) = barrel::poll(window, density);
        let samples = self.driver.poll(window, density);
        self.route(input, &samples, pan, handled);
    }

    fn update_modifiers(&mut self, input: &RawInput) {
        for event in &input.events {
            match event {
                Event::ModifiersChanged(modifiers) => self.modifiers = *modifiers,
                Event::WindowFocused(false) => self.modifiers = egui::Modifiers::NONE,
                _ => {}
            }
        }
    }

    fn button(&self, input: &mut RawInput, pos: Pos2, button: PointerButton, pressed: bool) {
        input.events.push(Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: self.modifiers,
        });
    }
    fn release(&mut self, input: &mut RawInput) {
        if let Some(pos) = self.contact.take() {
            input.events.push(touch(pos, 0., TouchPhase::End));
            self.button(input, pos, PointerButton::Primary, false);
        }
        if let Some(pos) = self.panning.take() {
            self.button(input, pos, PointerButton::Middle, false);
        }
    }
    fn route(
        &mut self,
        input: &mut RawInput,
        packets: &[(Pos2, f32)],
        pan: Option<PenPan>,
        handled: bool,
    ) {
        let panning = handled || pan.is_some() || self.panning.is_some();
        if !panning && self.contact.is_none() && !packets.iter().any(|(_, p)| *p > 0.) {
            return; // Ordinary mouse, hover or Windows Ink with no WinTab packets.
        }
        // A tablet can also produce mouse and Ink events for every native packet.
        input.events.retain(|e| {
            !matches!(
                e,
                Event::PointerButton {
                    button: PointerButton::Primary | PointerButton::Secondary,
                    ..
                } | Event::Touch { .. }
                    | Event::PointerMoved(_)
                    | Event::PointerGone
            )
        });
        if !input.focused {
            self.release(input);
            return;
        }
        if let Some(pan) = pan {
            if self.panning.is_none() {
                self.release(input);
                let start = pan.start.unwrap_or(pan.point);
                input.events.push(Event::PointerMoved(start));
                self.button(input, start, PointerButton::Middle, true);
            }
            self.panning = Some(pan.point);
            input.events.push(Event::PointerMoved(pan.point));
            return;
        }
        if panning {
            self.release(input);
            return;
        }
        for &(pos, pressure) in packets {
            if pressure > 0. {
                let start = self.contact.replace(pos).is_none();
                let phase = if start {
                    TouchPhase::Start
                } else {
                    TouchPhase::Move
                };
                input.events.push(touch(pos, pressure, phase));
                input.events.push(Event::PointerMoved(pos));
                if start {
                    self.button(input, pos, PointerButton::Primary, true);
                }
            } else if self.contact.take().is_some() {
                input.events.push(touch(pos, 0., TouchPhase::End));
                self.button(input, pos, PointerButton::Primary, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn pen_preserves_modifiers_across_frames_until_focus_loss() {
        let mut tablet = Tablet::default();
        let mut raw = RawInput::default();
        raw.events
            .push(Event::ModifiersChanged(egui::Modifiers::SHIFT));
        tablet.update_modifiers(&raw);
        raw.events.clear();
        tablet.update_modifiers(&raw);
        tablet.route(&mut raw, &[(Pos2::ZERO, 1.)], None, false);
        assert!(
            matches!(raw.events.last(), Some(Event::PointerButton { modifiers, .. }) if modifiers.shift)
        );
        raw.events.push(Event::WindowFocused(false));
        tablet.update_modifiers(&raw);
        assert_eq!(tablet.modifiers, egui::Modifiers::NONE);
    }

    #[test]
    fn pen_samples_replace_duplicate_mouse_clicks_and_never_paint_with_side_button() {
        let mut tablet = Tablet::default();
        let mut raw = RawInput::default();
        let a = pos2(10., 10.);
        let b = pos2(20., 30.);
        tablet.button(&mut raw, a, PointerButton::Primary, true);
        tablet.route(
            &mut raw,
            &[(a, 0.), (a, 0.25), (b, 0.8), (b, 0.)],
            None,
            false,
        );
        assert!(matches!(
            &raw.events[..],
            [
                Event::Touch {
                    phase: TouchPhase::Start,
                    force: Some(0.25),
                    ..
                },
                Event::PointerMoved(_),
                Event::PointerButton { pressed: true, .. },
                Event::Touch {
                    phase: TouchPhase::Move,
                    force: Some(0.8),
                    ..
                },
                Event::PointerMoved(_),
                Event::Touch {
                    phase: TouchPhase::End,
                    ..
                },
                Event::PointerButton { pressed: false, .. }
            ]
        ));
        raw.events.clear();
        tablet.button(&mut raw, a, PointerButton::Primary, true);
        tablet.route(
            &mut raw,
            &[(a, 1.)],
            Some(PenPan {
                start: Some(a),
                point: b,
            }),
            true,
        );
        assert!(matches!(
            &raw.events[..],
            [
                Event::PointerMoved(_),
                Event::PointerButton {
                    button: PointerButton::Middle,
                    pressed: true,
                    ..
                },
                Event::PointerMoved(_)
            ]
        ));
        raw.events.clear();
        tablet.route(&mut raw, &[(a, 1.)], None, true);
        assert!(matches!(
            &raw.events[..],
            [Event::PointerButton {
                button: PointerButton::Middle,
                pressed: false,
                ..
            }]
        ));
    }

    #[test]
    fn mouse_without_pressure_stays_a_mouse_and_tablet_release_survives_loss_of_force() {
        let mut tablet = Tablet::default();
        let mut raw = RawInput::default();
        tablet.button(&mut raw, Pos2::ZERO, PointerButton::Primary, true);
        tablet.tag_mouse(&mut raw, None);
        assert_eq!(raw.events.len(), 1);
        tablet.tag_mouse(&mut raw, Some(0.7));
        assert!(matches!(
            raw.events[0],
            Event::Touch {
                phase: TouchPhase::Start,
                force: Some(0.7),
                ..
            }
        ));
        tablet.button(&mut raw, Pos2::ZERO, PointerButton::Primary, false);
        tablet.tag_mouse(&mut raw, None);
        assert!(matches!(
            raw.events[2],
            Event::Touch {
                phase: TouchPhase::End,
                ..
            }
        ));
        assert!(tablet.contact.is_none());
    }
}
