use winit::window::{Icon, Window, WindowAttributes};

pub const LOGO_SIDE: u16 = 48;
pub const LOGO: &[u8; LOGO_SIDE as usize * LOGO_SIDE as usize * 4] = include_bytes!("../logo.rgba");

#[cfg(any(windows, target_os = "macos"))]
const CORNER_RADIUS: f64 = 14.0;

/// Window defaults shared by the Astrae editor, project manager and player.
pub fn astrae_attributes() -> WindowAttributes {
    let side = u32::from(LOGO_SIDE);
    let icon = Icon::from_rgba(LOGO.to_vec(), side, side).ok();
    let attributes = Window::default_attributes();
    #[cfg(windows)]
    let attributes = {
        use winit::platform::windows::WindowAttributesExtWindows;
        attributes.with_taskbar_icon(icon.clone())
    };
    attributes.with_window_icon(icon)
}

/// Platform-specific window attributes for the borderless editor chrome.
pub fn attributes(attributes: WindowAttributes) -> WindowAttributes {
    #[cfg(windows)]
    let attributes = {
        use winit::platform::windows::WindowAttributesExtWindows;
        // Winit reserves a visible 1 px strip above the client area for this shadow.
        attributes.with_undecorated_shadow(false)
    };
    #[cfg(target_os = "macos")]
    {
        macos::attributes(attributes)
    }
    #[cfg(not(target_os = "macos"))]
    attributes
}

pub fn round_corners(window: &Window) {
    #[cfg(target_os = "macos")]
    macos::round_corners(window);

    #[cfg(target_os = "windows")]
    windows::round_corners(window);

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = window;
}

/// Fit the window into the current screen work area. Returns whether it changed.
pub fn fit(window: &Window, maximize: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::fit(window, maximize)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, maximize);
        false
    }
}

#[cfg(windows)]
pub use windows::cursor_position;

#[cfg(target_os = "windows")]
mod windows {
    use std::ffi::c_void;
    use winit::{
        raw_window_handle::{HasWindowHandle, RawWindowHandle},
        window::Window,
    };

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateRoundRectRgn(
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
            ellipse_width: i32,
            ellipse_height: i32,
        ) -> *mut c_void;
        fn DeleteObject(object: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowRgn(hwnd: *mut c_void, region: *mut c_void, redraw: i32) -> i32;
        fn GetCursorPos(point: *mut Point) -> i32;
        fn ScreenToClient(hwnd: *mut c_void, point: *mut Point) -> i32;
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    /// OLE file drags can suppress normal cursor movement events.
    pub fn cursor_position(window: &Window) -> Option<winit::dpi::PhysicalPosition<i32>> {
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return None;
        };
        let mut point = Point { x: 0, y: 0 };
        // SAFETY: Both calls use a writable POINT and the live window's HWND.
        unsafe {
            if GetCursorPos(&mut point) == 0
                || ScreenToClient(handle.hwnd.get() as *mut c_void, &mut point) == 0
            {
                return None;
            }
        }
        Some(winit::dpi::PhysicalPosition::new(point.x, point.y))
    }

    pub fn round_corners(window: &Window) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get() as *mut c_void;
        let size = window.outer_size();
        let diameter = (2.0 * super::CORNER_RADIUS * window.scale_factor()).round() as i32;
        // SAFETY: Winit owns the live HWND. Windows takes ownership of the
        // region on success. A null region restores the full window bounds.
        unsafe {
            if window.is_maximized() || window.fullscreen().is_some() {
                SetWindowRgn(hwnd, std::ptr::null_mut(), 1);
                return;
            }
            // GDI excludes the bottom and right edges of the rounded rectangle.
            let region = CreateRoundRectRgn(
                0,
                0,
                size.width as i32 + 1,
                size.height as i32 + 1,
                diameter,
                diameter,
            );
            if !region.is_null() && SetWindowRgn(hwnd, region, 1) == 0 {
                DeleteObject(region);
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::{Drag, ResizeDrag, set_application_icon};

#[cfg(target_os = "macos")]
mod macos {
    use objc2::ClassType;
    use objc2_app_kit::{
        NSApplication, NSBitmapFormat, NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage, NSView,
        NSWindow,
    };
    use objc2_foundation::{MainThreadMarker, NSSize};
    use winit::{
        dpi::{LogicalPosition, PhysicalPosition},
        platform::macos::WindowAttributesExtMacOS,
        raw_window_handle::{HasWindowHandle, RawWindowHandle},
        window::{ResizeDirection, Window, WindowAttributes},
    };

    pub(super) fn attributes(attributes: WindowAttributes) -> WindowAttributes {
        attributes.with_accepts_first_mouse(true)
    }

    /// Set the icon shown in the Dock, including for a standalone Cargo binary.
    pub fn set_application_icon(rgba: &[u8], width: u16, height: u16) {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let stride = usize::from(width) * 4;
        if width == 0 || height == 0 || rgba.len() != stride * usize::from(height) {
            return;
        }
        // SAFETY: AppKit allocates the RGBA plane when the planes pointer is null.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                width as isize,
                height as isize,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                NSBitmapFormat::AlphaNonpremultiplied,
                stride as isize,
                32,
            )
        };
        let Some(bitmap) = bitmap else { return };
        // SAFETY: The owned bitmap keeps the allocated plane alive and has the validated stride.
        unsafe {
            let pixels = bitmap.bitmapData();
            if pixels.is_null() {
                return;
            }
            pixels.copy_from_nonoverlapping(rgba.as_ptr(), rgba.len());
            let size = NSSize::new(f64::from(width), f64::from(height));
            let image = NSImage::initWithSize(NSImage::alloc(), size);
            image.addRepresentation(&bitmap);
            NSApplication::sharedApplication(main).setApplicationIconImage(Some(&image));
        }
    }

    pub(super) fn round_corners(window: &Window) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        // SAFETY: The live winit window owns this view, and this runs on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        // SAFETY: Metal has attached its rendering layer to this view.
        let Some(layer) = (unsafe { view.layer() }) else {
            return;
        };
        window.set_transparent(true);
        layer.setOpaque(false);
        layer.setCornerRadius(super::CORNER_RADIUS);
        layer.setMasksToBounds(true);
        if let Some(native_window) = view.window() {
            native_window.setHasShadow(true);
            // SAFETY: Refresh the shadow for the live native window on the main thread.
            unsafe { native_window.invalidateShadow() };
        }
    }

    pub(super) fn fit(window: &Window, maximize: bool) -> bool {
        let Ok(handle) = window.window_handle() else {
            return false;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return false;
        };
        // SAFETY: The live winit window owns this view, and this runs on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let Some(window) = view.window() else {
            return false;
        };
        let Some(screen) = window.screen() else {
            return false;
        };
        let visible = screen.visibleFrame();
        let mut frame = window.frame();
        if maximize {
            frame = visible;
        } else {
            frame.size.width = frame.size.width.min(visible.size.width);
            frame.size.height = frame.size.height.min(visible.size.height);
            frame.origin.x = frame.origin.x.clamp(
                visible.origin.x,
                visible.origin.x + (visible.size.width - frame.size.width),
            );
            frame.origin.y = frame.origin.y.clamp(
                visible.origin.y,
                visible.origin.y + (visible.size.height - frame.size.height),
            );
        }
        window.setFrame_display(frame, true);
        true
    }

    fn with_native_window<T>(window: &Window, callback: impl FnOnce(&NSWindow) -> T) -> Option<T> {
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: The live winit window owns this view, and this runs on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        view.window().map(|native| callback(&native))
    }

    /// Winit does not implement programmatic drag-resize on macOS. Track the
    /// pointer in screen coordinates so moving the frame cannot feed back into
    /// the mouse delta when its left or top edge is dragged.
    pub struct ResizeDrag {
        direction: ResizeDirection,
        anchor: LogicalPosition<f64>,
        event_origin: LogicalPosition<f64>,
        origin: [f64; 2],
        size: [f64; 2],
        minimum: [f64; 2],
    }

    impl ResizeDrag {
        pub fn begin(
            window: &Window,
            direction: ResizeDirection,
            cursor: PhysicalPosition<f64>,
        ) -> Option<Self> {
            let scale = window.scale_factor();
            let event_origin = window.outer_position().ok()?.to_logical::<f64>(scale);
            let cursor = cursor.to_logical::<f64>(scale);
            with_native_window(window, |native| {
                let frame = native.frame();
                // SAFETY: Window events and these AppKit calls run on the main thread.
                let minimum = unsafe { native.contentMinSize() };
                Self {
                    direction,
                    anchor: LogicalPosition::new(
                        event_origin.x + cursor.x,
                        event_origin.y + cursor.y,
                    ),
                    event_origin,
                    origin: [frame.origin.x, frame.origin.y],
                    size: [frame.size.width, frame.size.height],
                    minimum: [minimum.width, minimum.height],
                }
            })
        }

        pub fn direction(&self) -> ResizeDirection {
            self.direction
        }

        pub fn window_moved(&mut self, window: &Window, origin: PhysicalPosition<i32>) {
            self.event_origin = origin.to_logical(window.scale_factor());
        }

        pub fn follow_pointer(&self, window: &Window, cursor: PhysicalPosition<f64>) {
            use ResizeDirection::*;
            let cursor = cursor.to_logical::<f64>(window.scale_factor());
            let [left, bottom] = self.origin;
            let [width, height] = self.size;
            let dx = self.event_origin.x + cursor.x - self.anchor.x;
            // AppKit frame coordinates increase upward.
            let dy = self.anchor.y - (self.event_origin.y + cursor.y);
            let (x, width) = resize_axis(
                left,
                width,
                self.minimum[0],
                dx,
                matches!(self.direction, West | NorthWest | SouthWest),
                matches!(self.direction, East | NorthEast | SouthEast),
            );
            let (y, height) = resize_axis(
                bottom,
                height,
                self.minimum[1],
                dy,
                matches!(self.direction, South | SouthEast | SouthWest),
                matches!(self.direction, North | NorthEast | NorthWest),
            );
            with_native_window(window, |native| {
                let mut frame = native.frame();
                if (
                    frame.origin.x,
                    frame.origin.y,
                    frame.size.width,
                    frame.size.height,
                ) != (x, y, width, height)
                {
                    frame.origin.x = x;
                    frame.origin.y = y;
                    frame.size.width = width;
                    frame.size.height = height;
                    native.setFrame_display(frame, false);
                }
            });
        }
    }

    fn resize_axis(
        origin: f64,
        length: f64,
        min: f64,
        delta: f64,
        move_start: bool,
        move_end: bool,
    ) -> (f64, f64) {
        if move_start {
            let next_length = (length - delta).max(min);
            (origin + (length - next_length), next_length)
        } else if move_end {
            (origin, (length + delta).max(min))
        } else {
            (origin, length)
        }
    }

    pub struct Drag {
        local_anchor: LogicalPosition<f64>,
        event_origin: LogicalPosition<f64>,
        requested_origin: LogicalPosition<f64>,
    }

    impl Drag {
        pub fn begin(window: &Window, cursor: PhysicalPosition<f64>) -> Option<Self> {
            let scale = window.scale_factor();
            let origin = window.outer_position().ok()?.to_logical(scale);
            Some(Self {
                local_anchor: cursor.to_logical(scale),
                event_origin: origin,
                requested_origin: origin,
            })
        }

        pub fn window_moved(&mut self, window: &Window, origin: PhysicalPosition<i32>) {
            self.event_origin = origin.to_logical(window.scale_factor());
        }

        pub fn follow_pointer(&mut self, window: &Window, cursor: PhysicalPosition<f64>) {
            // Cursor events queued before Moved still use the previous window origin.
            let cursor = cursor.to_logical::<f64>(window.scale_factor());
            let target = LogicalPosition::new(
                self.event_origin.x + (cursor.x - self.local_anchor.x),
                self.event_origin.y + (cursor.y - self.local_anchor.y),
            );
            if target != self.requested_origin {
                self.requested_origin = target;
                window.set_outer_position(target);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::resize_axis;

        #[test]
        fn dragging_an_edge_preserves_the_opposite_edge_at_minimum_size() {
            assert_eq!(
                resize_axis(20., 500., 300., 400., true, false),
                (220., 300.)
            );
            assert_eq!(
                resize_axis(20., 500., 300., -400., false, true),
                (20., 300.)
            );
        }
    }
}
