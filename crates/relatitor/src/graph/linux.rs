//! Linux graph host support (ADR-0012). GPUI and GTK use the same X server,
//! including on Wayland desktops, where DISPLAY points to XWayland.

pub(super) mod keyboard;

use std::time::Duration;

use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
};

/// Select both backends before either toolkit opens a window. Do not change the
/// user's environment or force other programs launched from here to use X11.
pub fn application() -> gpui::Application {
    gtk::gdk::set_allowed_backends("x11");
    if let Err(error) = gtk::init() {
        eprintln!(
            "Relatitor needs X11. Check DISPLAY or enable XWayland on Wayland. GTK failed to start: {error}"
        );
        std::process::exit(1);
    }
    gpui_platform::linux(gpui::WindowingModes::X11)
}

/// GPUI owns the main loop. WebKit, GTK and their callbacks must run on this
/// same thread. Share one pump across all windows and limit the work per turn
/// so a busy page cannot starve GPUI of input, timers or paints.
pub fn dispatch_gtk(cx: &mut gpui::App) {
    cx.spawn(async move |cx| {
        let context = gtk::glib::MainContext::default();
        loop {
            for _ in 0..64 {
                if !context.iteration(false) {
                    break;
                }
            }
            cx.background_executor()
                .timer(Duration::from_millis(8))
                .await;
        }
    })
    .detach();
}

pub fn backend() -> &'static str {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"));
    if wayland {
        "XWayland · WebKitGTK"
    } else {
        "X11 · WebKitGTK"
    }
}

/// GPUI gives us an XCB handle. wry 0.58.2 accepts only the Xlib spelling
/// of the same X11 window id when building a WebKitGTK child.
pub struct Parent<'a>(pub &'a dyn HasWindowHandle);

impl HasWindowHandle for Parent<'_> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = self.0.window_handle()?;
        let RawWindowHandle::Xcb(xcb) = handle.as_raw() else {
            return Err(HandleError::NotSupported);
        };
        let mut xlib = XlibWindowHandle::new(xcb.window.get().into());
        xlib.visual_id = xcb.visual_id.map_or(0, |id| id.get().into());
        // SAFETY: these are the same X11 resource ids on the same display.
        // The returned handle cannot outlive the borrowed GPUI window.
        Ok(unsafe { WindowHandle::borrow_raw(xlib.into()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_window_handle::XcbWindowHandle;

    #[test]
    fn the_xlib_parent_keeps_both_x11_resource_ids() {
        // Keep the high bit set to catch an accidental signed conversion.
        let xid = (1_u32 << 31) + 2;
        let mut xcb = XcbWindowHandle::new(xid.try_into().unwrap());
        xcb.visual_id = 42_u32.try_into().ok();
        // SAFETY: these test ids never reach an X server or a native API.
        let handle = unsafe { WindowHandle::borrow_raw(xcb.into()) };
        let RawWindowHandle::Xlib(xlib) = Parent(&handle).window_handle().unwrap().as_raw() else {
            panic!("expected an Xlib parent");
        };
        assert_eq!(xlib.window, std::ffi::c_ulong::from(xid));
        assert_eq!(xlib.visual_id, 42);
    }
}
