//! Keyboard scoping between GPUI and the graph page (ADR-0010).
//!
//! The web view is a GPUI `NativeView`. While its focus handle is focused, which a
//! click on the graph does, the page has the keyboard: it sees each key first, and
//! AppKit hands back to GPUI every key the page does not use. GPUI then dispatches
//! that key from the web view's element, so a binding whose key context is anywhere
//! above the graph (the window's focus scope, a workspace, a pane) would fire. That
//! is how Backspace in the page triggered a delete binding in the spike.
//!
//! [`guard`] closes that path. While the page has the keyboard it stops every plain
//! key before GPUI matches it to a binding, so no GPUI action fires; command
//! shortcuts ([`is_command`]) go on to GPUI's bindings as from anywhere else.
//!
//! A command shortcut holds Command, or holds Control. On macOS, Control with a
//! letter is the exception: it is a plain key, because text fields there use
//! Control-A, Control-E, Control-K and the rest for editing, so the guard stops
//! it while the page has the keyboard. Control with anything else (Tab, a digit,
//! an arrow) is still a command shortcut. On Windows and Linux Control is the
//! command key, so Control with a letter is a command shortcut there.
//!
//! A plain key is any other: letters, digits, Backspace, Delete, arrows, Escape,
//! Tab, Enter and Space, alone or with Shift or Option. The page tells Rust of a
//! plain key it did not use with `FromPage::UnhandledKey`, so Rust can still
//! choose to act on one, such as Delete on a selection in edit mode. A modifier
//! going down by itself ([`is_modifier_only`]) is stopped too, but is not
//! reported as blocked, and the page does not report it.
//!
//! The rule for bindings, checked by the tests here and in `ui::tests`: plain keys
//! are bound only inside a component's key context, and a binding with no context
//! is a command shortcut.
//!
//! [`PAGE_CONTEXT`] is the key context of the graph surface, for bindings that
//! belong to the graph, such as a future command shortcut that acts on its selection.

use gpui::{App, FocusHandle, Keystroke, Subscription, Window};

/// The key context of the graph surface.
pub const PAGE_CONTEXT: &str = "GraphPage";

/// Whether a keystroke is a command shortcut, which reaches GPUI's bindings even
/// while the page has the keyboard: Command is held, or Control is held, except
/// Control with a letter on macOS, which is a plain key (see the module docs).
pub fn is_command(keystroke: &Keystroke) -> bool {
    let m = &keystroke.modifiers;
    m.platform || (m.control && !(cfg!(target_os = "macos") && is_letter(&keystroke.key)))
}

/// One ASCII letter, as GPUI names the key: `a` to `z`.
fn is_letter(key: &str) -> bool {
    matches!(key.as_bytes(), [b'a'..=b'z'])
}

/// Whether a keystroke is a modifier key going down by itself (Shift, Control,
/// Option, Command, Fn or Caps Lock), with no other key. Such a key is no
/// shortcut and no text, so it is neither acted on nor reported as blocked.
pub fn is_modifier_only(keystroke: &Keystroke) -> bool {
    matches!(
        keystroke.key.as_str(),
        "" | "shift" | "control" | "alt" | "platform" | "function" | "capslock"
    )
}

/// A keystroke as text, in the form key bindings are written, the same on every
/// platform: `cmd-shift-z`, `backspace`.
pub fn name(keystroke: &Keystroke) -> String {
    let m = &keystroke.modifiers;
    let mut name = String::new();
    for (held, modifier) in [
        (m.control, "ctrl-"),
        (m.alt, "alt-"),
        (m.platform, "cmd-"),
        (m.shift, "shift-"),
        (m.function, "fn-"),
    ] {
        if held {
            name.push_str(modifier);
        }
    }
    name + &keystroke.key
}

/// Keeps plain keys from GPUI's bindings while `page` is focused, which is while the
/// page has the keyboard. `on_blocked` hears each key it stops, for logs and probes.
///
/// The subscription is app-wide: drop it with the page.
pub fn guard(
    page: FocusHandle,
    on_blocked: impl Fn(&Keystroke, &mut Window, &mut App) + 'static,
    cx: &mut App,
) -> Subscription {
    cx.intercept_keystrokes(move |event, window, cx| {
        if page.is_focused(window) && !is_command(&event.keystroke) {
            if !is_modifier_only(&event.keystroke) {
                on_blocked(&event.keystroke, window, cx);
            }
            cx.stop_propagation();
        }
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ptr::NonNull;
    use std::rc::Rc;

    use gpui::{
        Context, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding, NativeView,
        ParentElement, Render, Styled, TestAppContext, actions, div,
    };

    use super::*;

    actions!(key_scoping_tests, [Erase, Shortcut, KillLine]);

    /// A window like the app's: a focus scope at the root with a plain-key binding
    /// in its context, a GPUI element, and the page as a native view.
    struct Probe {
        page: NativeView,
        element: FocusHandle,
        actions: Rc<RefCell<Vec<&'static str>>>,
        _guard: Subscription,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let erase = self.actions.clone();
            let shortcut = self.actions.clone();
            div()
                .key_context("Root")
                .size_full()
                .on_action(move |_: &Erase, _, _| erase.borrow_mut().push("erase"))
                .on_action(move |_: &Shortcut, _, _| shortcut.borrow_mut().push("shortcut"))
                .on_action({
                    let kill = self.actions.clone();
                    move |_: &KillLine, _, _| kill.borrow_mut().push("kill")
                })
                .child(div().track_focus(&self.element).size_full())
                .child(
                    div()
                        .key_context(PAGE_CONTEXT)
                        .size_full()
                        .child(self.page.clone()),
                )
        }
    }

    fn open(cx: &mut TestAppContext) -> (gpui::WindowHandle<Probe>, Rc<RefCell<Vec<String>>>) {
        cx.update(|cx| {
            cx.bind_keys([
                // A plain key in an ancestor's context: the case ADR-0010 is about.
                KeyBinding::new("backspace", Erase, Some("Root")),
                KeyBinding::new("cmd-j", Shortcut, None),
                KeyBinding::new("ctrl-k", KillLine, Some("Root")),
            ])
        });
        let blocked = Rc::new(RefCell::new(Vec::new()));
        let log = blocked.clone();
        let window = cx.add_window(|window, cx| {
            // SAFETY: the test platform never reads the view it is given.
            let page = unsafe { NativeView::new(NonNull::dangling(), window, cx) }
                .expect("the test platform attaches native views");
            let _guard = guard(
                page.focus_handle(cx),
                move |keystroke, _, _| log.borrow_mut().push(name(keystroke)),
                cx,
            );
            Probe {
                page,
                element: cx.focus_handle(),
                actions: Rc::default(),
                _guard,
            }
        });
        (window, blocked)
    }

    fn actions(window: gpui::WindowHandle<Probe>, cx: &mut TestAppContext) -> Vec<&'static str> {
        window
            .update(cx, |probe, _, _| {
                std::mem::take(&mut *probe.actions.borrow_mut())
            })
            .unwrap()
    }

    #[gpui::test]
    fn backspace_in_the_page_fires_no_gpui_action(cx: &mut TestAppContext) {
        let (window, blocked) = open(cx);
        window
            .update(cx, |probe, window, cx| {
                window.focus(&probe.page.focus_handle(cx), cx)
            })
            .unwrap();
        // The page left these keys, so the platform hands them to GPUI.
        cx.simulate_keystrokes(window.into(), "backspace a shift-left escape");
        assert_eq!(actions(window, cx), Vec::<&str>::new());
        assert_eq!(
            *blocked.borrow(),
            ["backspace", "a", "shift-left", "escape"]
        );
    }

    #[gpui::test]
    fn the_same_binding_fires_with_a_gpui_element_focused(cx: &mut TestAppContext) {
        let (window, blocked) = open(cx);
        window
            .update(cx, |probe, window, cx| window.focus(&probe.element, cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "backspace");
        assert_eq!(actions(window, cx), ["erase"]);
        assert!(blocked.borrow().is_empty());
    }

    #[gpui::test]
    fn command_shortcuts_fire_from_both(cx: &mut TestAppContext) {
        let (window, blocked) = open(cx);
        window
            .update(cx, |probe, window, cx| {
                window.focus(&probe.page.focus_handle(cx), cx)
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "cmd-j");
        assert_eq!(actions(window, cx), ["shortcut"]);
        window
            .update(cx, |probe, window, cx| window.focus(&probe.element, cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "cmd-j");
        assert_eq!(actions(window, cx), ["shortcut"]);
        assert!(blocked.borrow().is_empty());
    }

    #[gpui::test]
    fn control_with_a_letter_in_the_page_follows_the_platform(cx: &mut TestAppContext) {
        let (window, blocked) = open(cx);
        window
            .update(cx, |probe, window, cx| {
                window.focus(&probe.page.focus_handle(cx), cx)
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-k");
        if cfg!(target_os = "macos") {
            assert_eq!(actions(window, cx), Vec::<&str>::new());
            assert_eq!(*blocked.borrow(), ["ctrl-k"]);
        } else {
            assert_eq!(actions(window, cx), ["kill"]);
            assert!(blocked.borrow().is_empty());
        }
        // From a GPUI element the binding fires on every platform.
        window
            .update(cx, |probe, window, cx| window.focus(&probe.element, cx))
            .unwrap();
        cx.simulate_keystrokes(window.into(), "ctrl-k");
        assert_eq!(actions(window, cx), ["kill"]);
    }

    #[gpui::test]
    fn a_modifier_alone_is_stopped_without_a_report(cx: &mut TestAppContext) {
        let (window, blocked) = open(cx);
        window
            .update(cx, |probe, window, cx| {
                window.focus(&probe.page.focus_handle(cx), cx)
            })
            .unwrap();
        for (key, modifiers) in [
            ("alt", gpui::Modifiers::alt()),
            ("shift", gpui::Modifiers::shift()),
        ] {
            cx.dispatch_keystroke(
                window.into(),
                Keystroke {
                    modifiers,
                    key: key.into(),
                    ..Keystroke::default()
                },
            );
        }
        cx.simulate_keystrokes(window.into(), "a");
        assert_eq!(actions(window, cx), Vec::<&str>::new());
        assert_eq!(*blocked.borrow(), ["a"]);
    }

    #[gpui::test]
    fn the_guard_ends_with_its_subscription(cx: &mut TestAppContext) {
        let (window, _) = open(cx);
        window
            .update(cx, |probe, window, cx| {
                probe._guard = Subscription::new(|| {});
                window.focus(&probe.page.focus_handle(cx), cx)
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "backspace");
        assert_eq!(actions(window, cx), ["erase"], "no guard, no scoping");
    }

    #[test]
    fn keystrokes_are_named_as_bindings_are_written() {
        for key in ["backspace", "cmd-shift-z", "ctrl-alt-delete", "shift-left"] {
            assert_eq!(name(&Keystroke::parse(key).unwrap()), key);
        }
    }

    #[test]
    fn command_shortcuts_hold_command_or_control() {
        for key in [
            "cmd-c",
            "cmd-shift-z",
            "cmd-k",
            "ctrl-alt-delete",
            "ctrl-tab",
            "ctrl-1",
            "ctrl-left",
        ] {
            assert!(is_command(&Keystroke::parse(key).unwrap()), "{key}");
        }
        for key in [
            "backspace",
            "delete",
            "a",
            "shift-a",
            "alt-backspace",
            "escape",
            "tab",
        ] {
            assert!(!is_command(&Keystroke::parse(key).unwrap()), "{key}");
        }
    }

    #[test]
    fn control_with_a_letter_is_plain_on_macos_only() {
        for key in ["ctrl-a", "ctrl-k", "ctrl-e", "ctrl-shift-a", "ctrl-alt-z"] {
            let keystroke = Keystroke::parse(key).unwrap();
            #[cfg(target_os = "macos")]
            assert!(!is_command(&keystroke), "{key} is plain on macOS");
            #[cfg(not(target_os = "macos"))]
            assert!(is_command(&keystroke), "{key} is a command shortcut here");
        }
        // Command with a letter is a command shortcut everywhere, with or
        // without Control.
        assert!(is_command(&Keystroke::parse("ctrl-cmd-f").unwrap()));
    }

    #[test]
    fn modifier_keys_alone_are_modifier_only() {
        for key in ["shift", "control", "alt", "platform", "function", "capslock"] {
            let keystroke = Keystroke {
                key: key.into(),
                ..Keystroke::default()
            };
            assert!(is_modifier_only(&keystroke), "{key}");
        }
        for key in ["a", "shift-a", "alt-backspace", "escape", "cmd-k", "ctrl-a"] {
            assert!(!is_modifier_only(&Keystroke::parse(key).unwrap()), "{key}");
        }
    }

    #[test]
    fn every_global_binding_is_a_command_shortcut() {
        let mut bindings = crate::ui::key_bindings();
        bindings.push(KeyBinding::new("cmd-q", crate::Quit, None));
        for binding in &bindings {
            if binding.predicate().is_none() {
                assert!(
                    binding
                        .keystrokes()
                        .iter()
                        .all(|k| is_command(k.inner())),
                    "{} has no key context, so it must be a command shortcut (ADR-0010)",
                    binding.action().name()
                );
            }
        }
    }
}
