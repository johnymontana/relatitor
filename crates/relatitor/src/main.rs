//! Relatitor: the GPUI desktop app.
//!
//! This crate draws the interface. Logic lives in `relatitor-core` (ADR-0004).

mod window;

use gpui::{App, KeyBinding, Menu, MenuItem, actions};

actions!(relatitor, [Quit]);

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([Menu {
            name: relatitor_core::about::APP_NAME.into(),
            items: vec![MenuItem::action("Quit", Quit)],
            disabled: false,
        }]);

        window::open_main_window(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
