use std::time::{Duration, Instant};

use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, MouseButton, WindowEvent},
    window::{ResizeDirection, Window},
};

#[cfg(target_os = "macos")]
use astrae_platform::window::{Drag, ResizeDrag};

#[derive(Default)]
pub struct ChromeInput {
    cursor: Option<PhysicalPosition<f64>>,
    last_press: Option<(egui::Pos2, Instant)>,
    #[cfg(target_os = "macos")]
    drag: Option<Drag>,
    #[cfg(target_os = "macos")]
    resize: Option<ResizeDrag>,
}

impl ChromeInput {
    pub fn event(
        &mut self,
        can_drag: impl FnOnce(egui::Pos2) -> bool,
        placement: &mut Placement,
        window: &Window,
        ctx: &egui::Context,
        event: &WindowEvent,
    ) -> bool {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(*position);
                #[cfg(target_os = "macos")]
                if let Some(resize) = &self.resize {
                    resize.follow_pointer(window, *position);
                    return true;
                }
                let point = position.to_logical::<f32>(ctx.pixels_per_point().into());
                if self
                    .last_press
                    .is_some_and(|(start, _)| start.distance(egui::pos2(point.x, point.y)) > 5.)
                {
                    self.last_press = None;
                }
                #[cfg(target_os = "macos")]
                if let Some(drag) = &mut self.drag {
                    drag.follow_pointer(window, *position);
                    return true;
                }
            }
            #[cfg(target_os = "macos")]
            WindowEvent::Moved(position) => {
                if let Some(resize) = &mut self.resize {
                    resize.window_moved(window, *position);
                }
                if let Some(drag) = &mut self.drag {
                    drag.window_moved(window, *position);
                }
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::Focused(false) => {
                self.cursor = None;
                self.last_press = None;
                #[cfg(target_os = "macos")]
                {
                    self.drag = None;
                    self.resize = None;
                }
            }
            #[cfg(target_os = "macos")]
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if self.resize.take().is_some() {
                    return true;
                }
                return self.drag.take().is_some();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if let Some(position) = self.cursor => {
                if let Some(direction) = self.resize_edge(window, placement) {
                    self.last_press = None;
                    #[cfg(target_os = "macos")]
                    {
                        self.resize = ResizeDrag::begin(window, direction, position);
                        return self.resize.is_some();
                    }
                    #[cfg(not(target_os = "macos"))]
                    return window.drag_resize_window(direction).is_ok();
                }
                let point = position.to_logical::<f32>(ctx.pixels_per_point().into());
                let point = egui::pos2(point.x, point.y);
                let previous = self.last_press.take();
                if can_drag(point) && !egui::Popup::is_any_open(ctx) {
                    let now = Instant::now();
                    if previous.is_some_and(|(start, time)| {
                        start.distance(point) <= 5.
                            && now.duration_since(time) <= Duration::from_millis(350)
                    }) {
                        placement.toggle(window);
                        return true;
                    }
                    self.last_press = Some((point, now));
                    #[cfg(target_os = "macos")]
                    if !placement.maximized(window) {
                        self.drag = Drag::begin(window, position);
                        if self.drag.is_some() {
                            return true;
                        }
                    }
                    // Win32 and Wayland need the original mouse-down for a system drag.
                    return window.drag_window().is_ok();
                }
            }
            _ => {}
        }
        false
    }

    fn resize_edge(&self, window: &Window, placement: &Placement) -> Option<ResizeDirection> {
        if !window.is_resizable() || placement.maximized(window) || window.fullscreen().is_some() {
            return None;
        }
        hit_resize_edge(self.cursor?, window.inner_size(), window.scale_factor())
    }

    pub fn resize_cursor(
        &self,
        window: &Window,
        placement: &Placement,
    ) -> Option<egui::CursorIcon> {
        #[cfg(target_os = "macos")]
        let direction = self
            .resize
            .as_ref()
            .map(|resize| resize.direction())
            .or_else(|| self.resize_edge(window, placement))?;
        #[cfg(not(target_os = "macos"))]
        let direction = self.resize_edge(window, placement)?;
        use ResizeDirection::*;
        Some(match direction {
            North | South => egui::CursorIcon::ResizeVertical,
            East | West => egui::CursorIcon::ResizeHorizontal,
            NorthEast | SouthWest => egui::CursorIcon::ResizeNeSw,
            NorthWest | SouthEast => egui::CursorIcon::ResizeNwSe,
        })
    }
}

fn hit_resize_edge(
    cursor: PhysicalPosition<f64>,
    size: winit::dpi::PhysicalSize<u32>,
    scale: f64,
) -> Option<ResizeDirection> {
    use ResizeDirection::*;
    let x = cursor.x;
    let y = cursor.y;
    let right = f64::from(size.width) - x;
    let bottom = f64::from(size.height) - y;
    if x < 0. || y < 0. || right < 0. || bottom < 0. {
        return None;
    }
    let edge = 5. * scale;
    let corner = 16. * scale;
    match () {
        _ if (x < edge && y < corner) || (x < corner && y < edge) => Some(NorthWest),
        _ if (right < edge && y < corner) || (right < corner && y < edge) => Some(NorthEast),
        _ if (x < edge && bottom < corner) || (x < corner && bottom < edge) => Some(SouthWest),
        _ if (right < edge && bottom < corner) || (right < corner && bottom < edge) => {
            Some(SouthEast)
        }
        _ if x < edge => Some(West),
        _ if right < edge => Some(East),
        _ if y < edge => Some(North),
        _ if bottom < edge => Some(South),
        _ => None,
    }
}

#[derive(Default)]
pub struct Placement {
    #[cfg(target_os = "macos")]
    restored: Option<(PhysicalPosition<i32>, winit::dpi::PhysicalSize<u32>)>,
}

impl Placement {
    pub fn fit(window: &Window) {
        #[cfg(target_os = "macos")]
        astrae_platform::window::fit(window, false);
        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }

    pub fn maximized(&self, window: &Window) -> bool {
        #[cfg(target_os = "macos")]
        {
            let _ = window;
            self.restored.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        window.is_maximized()
    }

    pub fn toggle(&mut self, window: &Window) {
        // Winit temporarily toggles the title bar when checking zoom on a
        // borderless Mac window. Use the screen work area without changing the style.
        #[cfg(target_os = "macos")]
        if let Some((origin, size)) = self.restored.take() {
            let _ = window.request_inner_size(size);
            window.set_outer_position(origin);
            Self::fit(window);
        } else if let Ok(origin) = window.outer_position() {
            let size = window.inner_size();
            if astrae_platform::window::fit(window, true) {
                self.restored = Some((origin, size));
            }
        }

        #[cfg(not(target_os = "macos"))]
        window.set_maximized(!window.is_maximized());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalSize;

    #[test]
    fn resize_hit_regions_cover_each_side_and_corner_at_retina_scale() {
        use ResizeDirection::*;
        let size = PhysicalSize::new(1600, 1200);
        for (x, y, expected) in [
            (8., 600., Some(West)),
            (1592., 600., Some(East)),
            (800., 8., Some(North)),
            (800., 1192., Some(South)),
            (8., 28., Some(NorthWest)),
            (1572., 8., Some(NorthEast)),
            (28., 1192., Some(SouthWest)),
            (1592., 1172., Some(SouthEast)),
            (40., 60., None),
            (-2., 600., None),
        ] {
            assert_eq!(
                hit_resize_edge(PhysicalPosition::new(x, y), size, 2.),
                expected
            );
        }
    }
}
