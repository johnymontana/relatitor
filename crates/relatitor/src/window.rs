//! The main window: the app shell ([`crate::shell`]). Each database opened in it
//! gets its own graph surface on first need (ADR-0047).
//!
//! The window reopens where it was, at the size it was, if that is still on a
//! screen; otherwise it opens centred at a size that fits. It cannot be made
//! smaller than the shell's minimum, so the layout stays intact.

use std::path::PathBuf;

use gpui::{
    App, AppContext as _, Bounds, SharedString, TaskExt as _, TitlebarOptions, WindowBounds,
    WindowOptions, point, px, size,
};
use relatitor_core::about::APP_NAME;
use relatitor_core::settings::SettingsStore;
use relatitor_core::shell::{
    MIN_WINDOW, Rect, ShellLayout, WindowPlacement, default_size, initial_placement,
};

use crate::shell::{self, Shell, SurfacePolicy};
use crate::theme;

/// The title shown in the window's title bar and the window list.
pub fn window_title() -> SharedString {
    SharedString::new_static(APP_NAME)
}

/// Debug builds only: words that put the shell into a state, for checking
/// screens by eye without a pointer, such as `RELATITOR_SHELL_START=query,ask-panel`
/// or `RELATITOR_SHELL_START=open:fixtures/out/basic,query,run:MATCH (n) RETURN n;`.
/// The core reads them (`relatitor_core::shell::parse_start`) and
/// [`Shell::start_from`] runs them in order; AGENTS.md lists every word.
#[cfg(debug_assertions)]
const START_VAR: &str = "RELATITOR_SHELL_START";

/// The settings store for this run ([`crate::settings_dir`]) and the layout saved
/// in it, or defaults if there is none. The store was read once, before this, when
/// the theme was set up; this reads the copy in memory. Prints how long after the
/// process started the layout was known, and the store's notice if it has one.
fn saved_layout(cx: &App) -> (Option<SettingsStore>, ShellLayout) {
    let Some(store) = crate::settings_dir::store(cx) else {
        return (None, ShellLayout::default());
    };
    let layout = store.load_app().shell.sanitized();
    let ms = crate::started().elapsed().as_millis();
    crate::log_file::notice(&format!("settings: layout known after {ms} ms"));
    if let Some(notice) = store.notice() {
        crate::settings_dir::report_store_notice(&notice);
    }
    (Some(store), layout)
}

fn to_rect(bounds: Bounds<gpui::Pixels>) -> Rect {
    Rect::new(
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    )
}

fn to_bounds(rect: Rect) -> Bounds<gpui::Pixels> {
    Bounds::new(
        point(px(rect.x), px(rect.y)),
        size(px(rect.width), px(rect.height)),
    )
}

/// Where the window opens: where it was if that is still on a screen, otherwise
/// centred on the main screen.
fn opening_bounds(saved: Option<&WindowPlacement>, cx: &App) -> WindowBounds {
    let displays: Vec<Rect> = cx
        .displays()
        .iter()
        .map(|display| to_rect(display.bounds()))
        .collect();
    match initial_placement(saved, &displays) {
        Some(WindowPlacement {
            bounds,
            maximized: true,
        }) => WindowBounds::Maximized(to_bounds(bounds)),
        Some(WindowPlacement { bounds, .. }) => WindowBounds::Windowed(to_bounds(bounds)),
        None => {
            let screen = cx.primary_display().map(|display| {
                let bounds = display.bounds();
                (f32::from(bounds.size.width), f32::from(bounds.size.height))
            });
            let (width, height) = default_size(screen);
            WindowBounds::Windowed(Bounds::centered(None, size(px(width), px(height)), cx))
        }
    }
}

/// The window's options. On macOS the shell draws the title bar itself, under the
/// system's window buttons, and moves the window when it is dragged.
fn window_options(bounds: WindowBounds) -> WindowOptions {
    let mac = cfg!(target_os = "macos");
    let (light_x, light_y) = shell::TRAFFIC_LIGHTS_POSITION;
    WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some(window_title()),
            appears_transparent: mac,
            traffic_light_position: mac.then(|| point(px(light_x), px(light_y))),
        }),
        app_owns_titlebar_drag: mac,
        window_min_size: Some(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1))),
        ..Default::default()
    }
}

/// Both the shortcut and the menu dispatch Quit. Wait for action dispatch
/// to release the window, including when a native graph has keyboard focus.
pub fn quit(_: &crate::Quit, cx: &mut App) {
    cx.defer(|cx| {
        if let Some(window) = cx.windows().iter().find_map(|w| w.downcast::<Shell>()) {
            let _ = window.update(cx, Shell::request_quit);
        } else {
            // The gallery and probes have no workspace.
            cx.quit();
        }
    });
}

/// Opens the main window, and in it the stores at `paths` (from the command
/// line), read-only.
pub fn open_main_window(
    paths: Vec<PathBuf>,
    #[cfg(target_os = "macos")] finder: Option<crate::finder::Requests>,
    cx: &mut App,
) {
    cx.bind_keys(shell::key_bindings());
    let (store, layout) = saved_layout(cx);
    let options = window_options(opening_bounds(layout.window.as_ref(), cx));
    cx.open_window(options, move |window, cx| {
        #[cfg(target_os = "macos")]
        forward_accessibility_focus();
        let appearance = theme::observe_system_appearance(window);
        cx.new(|cx| {
            let mut shell = Shell::new(layout, store, SurfacePolicy::Create, window, cx);
            shell.hold(appearance);
            shell.load_recents(cx);
            shell.open_paths(paths, cx);
            #[cfg(target_os = "macos")]
            if let Some(requests) = finder {
                crate::finder::listen(requests, window, cx);
            }
            #[cfg(debug_assertions)]
            if let Ok(start) = std::env::var(START_VAR) {
                shell.start_from(&start, window, cx);
            }
            shell
        })
    })
    .detach_and_log_err(cx);
}

/// GPUI hosts the AccessKit tree on the content view. macOS can ask the
/// window itself for the focused element, in particular after leaving a graph.
#[cfg(target_os = "macos")]
fn forward_accessibility_focus() {
    use objc2::{runtime::AnyClass, sel};
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        // The window has already been created. Only extend GPUI's own class,
        // and leave any implementation supplied by GPUI intact.
        let Some(class) = AnyClass::get(c"GPUIWindow") else {
            return;
        };
        if class
            .superclass()
            .is_some_and(|parent| parent.name() == c"NSWindow")
            && !class
                .instance_methods()
                .iter()
                .any(|m| m.name() == sel!(accessibilityFocusedUIElement))
        {
            // SAFETY: checked NSWindow subclass above. AccessKit is statically
            // linked into this executable and remains loaded for its lifetime.
            unsafe { accesskit_macos::add_focus_forwarder_to_window_class("GPUIWindow") };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_is_titled_relatitor() {
        assert_eq!(window_title().as_ref(), "Relatitor");
    }

    #[test]
    fn the_window_has_the_shell_minimum_size() {
        let options = window_options(WindowBounds::Windowed(to_bounds(Rect::new(
            0., 0., 1280., 800.,
        ))));
        assert_eq!(
            options.window_min_size,
            Some(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1)))
        );
        let titlebar = options.titlebar.expect("a title bar");
        assert_eq!(titlebar.title.as_deref(), Some("Relatitor"));
        assert_eq!(titlebar.appears_transparent, cfg!(target_os = "macos"));
    }

    #[test]
    fn rects_and_bounds_convert_both_ways() {
        let rect = Rect::new(12.5, 40., 1300., 820.);
        assert_eq!(to_rect(to_bounds(rect)), rect);
    }
}
