//! The main window. For now it is empty; the shell fills it in later.

use gpui::{
    App, Bounds, Context, IntoElement, Render, SharedString, TaskExt as _, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use relatitor_core::about::APP_NAME;

/// The window's initial size, in logical pixels.
const INITIAL_SIZE: (f32, f32) = (1280., 800.);

/// The title shown in the window's title bar.
pub fn window_title() -> SharedString {
    SharedString::new_static(APP_NAME)
}

/// The root view of the main window.
pub struct MainWindow;

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

/// Opens the main window, centred on the primary display.
pub fn open_main_window(cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(INITIAL_SIZE.0), px(INITIAL_SIZE.1)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(window_title()),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, |_window, cx| {
        eprintln!("relatitor: opened window {:?}", window_title());
        cx.new(|_| MainWindow)
    })
    .detach_and_log_err(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_is_titled_relatitor() {
        assert_eq!(window_title().as_ref(), "Relatitor");
    }
}
