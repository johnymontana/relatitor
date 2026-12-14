//! X11 sends keys to interested descendants under the pointer, even when
//! the GPUI parent has focus. Subscribe WebKit only while the graph owns
//! the keyboard and focus the page's own X window (not wry's container).
//! Keep text and composition in GTK. Route shortcuts to GPUI's keymap.

use std::{cell::Cell, rc::Rc};

use futures::{
    StreamExt as _,
    channel::mpsc::{UnboundedSender, unbounded},
};
use gpui::{Context, FocusHandle, Keystroke, Modifiers, Window};
use gtk::{gdk, glib::Propagation, prelude::*};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use wry::WebViewExtUnix as _;
use x11rb::{
    connection::Connection as _,
    protocol::xproto::{ConnectionExt as _, InputFocus},
    rust_connection::RustConnection,
};

use crate::graph::{GraphSurface, keys};

pub(in crate::graph) struct Keyboard {
    pub focus: FocusHandle,
    route: Rc<Route>,
    page: gtk::Widget,
    _restore: gpui::Subscription,
}

enum Input {
    Focus,
    Command(Keystroke),
}

/// All graph surfaces share one connection for native focus changes.
struct Display(Rc<RustConnection>);
impl gpui::Global for Display {}

fn display(cx: &mut gpui::App) -> Result<Rc<RustConnection>, String> {
    if let Some(display) = cx.try_global::<Display>() {
        return Ok(display.0.clone());
    }
    let connection = Rc::new(x11rb::connect(None).map_err(|e| e.to_string())?.0);
    cx.set_global(Display(connection.clone()));
    Ok(connection)
}

fn transfer(current: Option<u32>, parent: u32, page: u32, active: bool) -> Option<u32> {
    let (from, to) = if active {
        (parent, page)
    } else {
        (page, parent)
    };
    (current == Some(from)).then_some(to)
}

struct Route {
    x: Rc<RustConnection>,
    parent: u32,
    active: Cell<bool>,
    input: UnboundedSender<Input>,
}

impl Route {
    fn select(&self, page: &gtk::Widget, active: bool, time: u32) {
        if self.active.get() == active && time == 0 {
            return;
        }
        let Some(window) = page
            .window()
            .and_then(|w| w.downcast::<gdkx11::X11Window>().ok())
        else {
            return;
        };
        let page_id = window.xid() as u32;
        // Never take the keyboard back from another application's window.
        let current = self
            .x
            .get_input_focus()
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.focus);
        let next = transfer(current, self.parent, page_id, active);
        if active && next.is_none() {
            return;
        }
        self.active.set(active);
        subscribe(page, active);
        if let Some(next) = next {
            let _ = self.x.set_input_focus(InputFocus::PARENT, next, time);
            let _ = self.x.flush();
        }
        if active {
            page.grab_focus();
            let _ = self.input.unbounded_send(Input::Focus);
        }
    }
}

fn subscribe(page: &gtk::Widget, active: bool) {
    if let Some(w) = page.window() {
        let mut events = w.events();
        events.set(
            gdk::EventMask::KEY_PRESS_MASK | gdk::EventMask::KEY_RELEASE_MASK,
            active,
        );
        w.set_events(events);
        w.display().flush();
    }
}

impl Keyboard {
    pub fn install(
        web: &wry::WebView,
        window: &mut Window,
        cx: &mut Context<GraphSurface>,
    ) -> Result<Self, String> {
        let RawWindowHandle::Xcb(parent) =
            window.window_handle().map_err(|e| e.to_string())?.as_raw()
        else {
            return Err("Expected an X11 parent".into());
        };
        let (input, mut pending) = unbounded();
        let route = Rc::new(Route {
            x: display(cx)?,
            parent: parent.window.get(),
            active: Cell::new(false),
            input,
        });
        let page: gtk::Widget = web.webview().upcast();
        let click = route.clone();
        page.connect_button_press_event(move |widget, event| {
            click.select(widget, true, event.time());
            Propagation::Proceed
        });
        let keys = route.clone();
        page.connect_key_press_event(move |_, event| {
            if let Some(key) = command(event.keyval(), event.state()) {
                let _ = keys.input.unbounded_send(Input::Command(key));
                Propagation::Stop
            } else {
                Propagation::Proceed
            }
        });
        let focus = cx.focus_handle();
        let handle = focus.clone();
        let weak = Rc::downgrade(&route);
        let widget = page.downgrade();
        cx.spawn_in(window, async move |_, cx| {
            while let Some(input) = pending.next().await {
                let (Some(route), Some(widget)) = (weak.upgrade(), widget.upgrade()) else {
                    break;
                };
                if !route.active.get() || !widget.is_mapped() {
                    continue;
                }
                if cx
                    .update(|window, cx| match input {
                        Input::Focus => window.focus(&handle, cx),
                        Input::Command(key) => {
                            if window.dispatch_keystroke(key, cx) {
                                route.select(&widget, false, 0);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        // The command palette gives the previous GPUI focus handle back on Escape.
        let restore = cx.on_focus(&focus, window, move |surface, _, _| {
            if let Some(host) = &surface.host {
                host.keyboard.take();
            }
        });
        Ok(Self {
            focus,
            route,
            page,
            _restore: restore,
        })
    }

    pub fn show(&self) {
        subscribe(&self.page, false)
    }
    pub fn release(&self) {
        self.route.select(&self.page, false, 0)
    }
    pub fn take(&self) {
        if self.page.is_mapped() {
            self.route.select(&self.page, true, 0)
        }
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.release()
    }
}

fn command(key: gdk::keys::Key, state: gdk::ModifierType) -> Option<Keystroke> {
    use gdk::{ModifierType as M, keys::constants as k};
    let modifiers = Modifiers {
        control: state.contains(M::CONTROL_MASK),
        alt: state.contains(M::MOD1_MASK),
        platform: state.intersects(M::SUPER_MASK | M::MOD4_MASK),
        shift: state.contains(M::SHIFT_MASK),
        ..Default::default()
    };
    if !modifiers.control && !modifiers.platform {
        return None;
    }
    let key = match key {
        k::Return | k::KP_Enter => "enter".to_owned(),
        k::ISO_Left_Tab | k::Tab => "tab".to_owned(),
        k::space => "space".to_owned(),
        k::Escape => "escape".to_owned(),
        k::Left | k::Right | k::Up | k::Down | k::BackSpace | k::Delete => {
            key.name()?.to_ascii_lowercase()
        }
        _ => key.to_lower().to_unicode()?.to_string(),
    };
    let stroke = Keystroke {
        modifiers,
        key,
        key_char: None,
    };
    // GTK needs the answer synchronously. Leave unbound commands such as
    // Ctrl+Left to WebKit rather than consuming them before GPUI can reply.
    static COMMANDS: std::sync::OnceLock<std::collections::HashSet<Keystroke>> =
        std::sync::OnceLock::new();
    let commands = COMMANDS.get_or_init(|| {
        crate::shell::registry()
            .all()
            .iter()
            .flat_map(|entry| &entry.shortcuts)
            .filter(|shortcut| matches!(shortcut.context, None | Some(keys::PAGE_CONTEXT)))
            .filter_map(|shortcut| Keystroke::parse(shortcut.keys).ok())
            .filter(keys::is_command)
            .collect()
    });
    commands.contains(&stroke).then_some(stroke)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gdk::{ModifierType as M, keys::constants as k};

    #[test]
    fn plain_keys_and_native_editing_stay_in_the_page() {
        for key in [
            k::a,
            k::Return,
            k::BackSpace,
            k::Escape,
            k::Delete,
            k::Left,
            k::Tab,
        ] {
            assert_eq!(command(key, M::empty()), None);
            assert_eq!(command(key, M::SHIFT_MASK), None);
        }
        for key in [
            k::a,
            k::c,
            k::x,
            k::v,
            k::z,
            k::y,
            k::Left,
            k::Right,
            k::BackSpace,
            k::Delete,
        ] {
            assert_eq!(command(key, M::CONTROL_MASK), None);
        }
        for key in [k::Z, k::Right] {
            assert_eq!(command(key, M::CONTROL_MASK | M::SHIFT_MASK), None);
        }
    }

    #[test]
    fn application_shortcuts_keep_their_key_and_modifiers() {
        let ctrl = M::CONTROL_MASK;
        for (key, state, name) in [
            (k::k, ctrl, "ctrl-k"),
            (k::Tab, ctrl, "ctrl-tab"),
            (k::ISO_Left_Tab, ctrl | M::SHIFT_MASK, "ctrl-shift-tab"),
            (k::_2, ctrl, "ctrl-2"),
            (k::Left, ctrl | M::MOD1_MASK, "ctrl-alt-left"),
        ] {
            let stroke = command(key, state).expect("expected application shortcut");
            assert_eq!(keys::name(&stroke), name);
            assert!(stroke.key_char.is_none());
        }
    }

    #[test]
    fn focus_stays_with_other_windows() {
        let (gpui, page) = (1, 2);
        assert_eq!(transfer(Some(gpui), gpui, page, true), Some(page));
        assert_eq!(transfer(Some(page), gpui, page, false), Some(gpui));
        for other in [None, Some(3)] {
            assert_eq!(transfer(other, gpui, page, true), None);
            assert_eq!(transfer(other, gpui, page, false), None);
        }
    }
}
