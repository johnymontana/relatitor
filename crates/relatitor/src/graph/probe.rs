//! The key probe: `relatitor --key-probe`, for the hands-on keyboard checks of
//! ADR-0010 that need a person's keyboard, pointer and trackpad.
//!
//! The window shows the graph surface with an in-page text field, a GPUI element
//! that takes the keyboard when clicked, and a log of what GPUI received: every
//! keystroke with the action it fired, every plain key the page left that GPUI kept
//! from its bindings, and every key and right click the page reported. The page
//! shows its own log of every key and editing event it saw, at its top left. Each
//! GPUI line is printed to stdout too.
//!
//! Bindings, as in the self-test: Backspace fires `ProbeErase` from a key context
//! above the graph, and Cmd-J fires `ProbeShortcut` from anywhere. The checklist in
//! `docs/architecture.md` says what to press and what to expect.

use std::collections::VecDeque;
use std::io::Write as _;

use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable as _, IntoElement, Render, Subscription,
    TaskExt as _, TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};

use super::bridge::{FromPage, ToPage};
use super::{BlockedKey, GraphSurface, SurfaceOptions, keys, page};
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::text_input::TextInput;

/// The key context of the probe window's root.
const ROOT_CONTEXT: &str = "KeyProbe";

/// How many log lines the window shows.
const LOG_LINES: usize = 22;

gpui::actions!(key_probe, [ProbeErase, ProbeShortcut]);

/// Opens the key probe window.
pub fn open_window(cx: &mut App) {
    crate::ui::text_clipboard::isolate(cx);
    cx.bind_keys([
        gpui::KeyBinding::new("backspace", ProbeErase, Some(ROOT_CONTEXT)),
        gpui::KeyBinding::new("cmd-j", ProbeShortcut, None),
    ]);
    let bounds = Bounds::centered(None, size(px(1200.), px(760.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Relatitor key probe".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| cx.new(|cx| KeyProbe::new(window, cx)))
        .detach_and_log_err(cx);
}

struct KeyProbe {
    surface: Entity<GraphSurface>,
    element: FocusHandle,
    input: Entity<TextInput>,
    prevent_default: bool,
    log: VecDeque<String>,
    _subscriptions: Vec<Subscription>,
}

impl KeyProbe {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let options = SurfaceOptions {
            key_probe: true,
            ..SurfaceOptions::default()
        };
        let surface = cx.new(|cx| GraphSurface::new(options, page::sample_graph(), window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&surface, window, |this, _, msg: &FromPage, _, cx| {
                this.on_page(msg, cx)
            }),
            cx.subscribe(&surface, |this, _, key: &BlockedKey, cx| {
                this.line(
                    format!("gpui kept from bindings (page left it): {}", key.0),
                    cx,
                );
            }),
            cx.observe_keystrokes(|this, event, window, cx| {
                let action = event
                    .action
                    .as_ref()
                    .map_or("no action".to_string(), |a| a.name().to_string());
                let page = this.surface.read(cx).page_has_focus(window, cx);
                let holder = if page { "page" } else { "gpui" };
                this.line(
                    format!(
                        "gpui keystroke {} -> {action} (keyboard: {holder})",
                        keys::name(&event.keystroke)
                    ),
                    cx,
                );
            }),
            crate::theme::observe_system_appearance(window),
        ];
        Self {
            surface,
            element: cx.focus_handle(),
            input: cx.new(|cx| TextInput::new(cx).placeholder("GPUI text field")),
            prevent_default: false,
            log: VecDeque::new(),
            _subscriptions: subscriptions,
        }
    }

    fn line(&mut self, line: String, cx: &mut Context<Self>) {
        println!("KEYPROBE {line}");
        let _ = std::io::stdout().flush();
        self.log.push_front(line);
        self.log.truncate(LOG_LINES);
        cx.notify();
    }

    fn on_page(&mut self, msg: &FromPage, cx: &mut Context<Self>) {
        match msg {
            FromPage::Ready { .. } => self.send_probe(cx),
            FromPage::UnhandledKey { key, modifiers, .. } => {
                let held = if modifiers.is_command() {
                    "cmd/ctrl+"
                } else {
                    ""
                };
                self.line(format!("page unhandledKey {held}{key}"), cx);
            }
            FromPage::ContextMenu { at, target, .. } => self.line(
                format!(
                    "page contextMenu at {:.0},{:.0} target {target:?}",
                    at.x, at.y
                ),
                cx,
            ),
            FromPage::Error { message } => self.line(format!("page error {message}"), cx),
            _ => {}
        }
    }

    fn send_probe(&mut self, cx: &mut Context<Self>) {
        let body = ToPage::KeyProbe {
            field: true,
            prevent_default: self.prevent_default,
        };
        self.surface.update(cx, |surface, _| surface.send(body));
    }
}

impl Render for KeyProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let page = self.surface.read(cx).page_has_focus(window, cx);
        let element_focused = self.element.is_focused(window);
        let holder = if page {
            "the page"
        } else if self.input.read(cx).focus_handle(cx).is_focused(window) {
            "the GPUI text field"
        } else if element_focused {
            "the GPUI focus target"
        } else {
            "GPUI (nothing focused)"
        };
        let toggle = cx.entity().downgrade();
        let panel = div()
            .flex_none()
            .w(px(420.))
            .h_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .bg(theme.ground)
            .border_r_1()
            .border_color(theme.line)
            .text_color(theme.text)
            .child(SMALL.apply(div()).child(
                "Backspace is bound above the graph; Cmd-J is bound everywhere. \
                 Click the graph or the target to move the keyboard.",
            ))
            .child(SMALL.apply(div()).child(format!("Keyboard: {holder}")))
            .child(self.input.clone())
            .child(
                SMALL
                    .apply(div())
                    .child("GPUI and macOS page fields use a private test clipboard."),
            )
            .child(
                div()
                    .id("gpui-focus-target")
                    .track_focus(&self.element)
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.element, cx);
                        cx.notify();
                    }))
                    .p_2()
                    .border_1()
                    .border_color(if element_focused {
                        theme.accent
                    } else {
                        theme.line
                    })
                    .child("GPUI focus target: click, then type"),
            )
            .child(
                Button::new(
                    "toggle-prevent-default",
                    if self.prevent_default {
                        "Page preventDefault: on"
                    } else {
                        "Page preventDefault: off"
                    },
                )
                .on_click(move |_, _, cx| {
                    toggle
                        .update(cx, |this, cx| {
                            this.prevent_default = !this.prevent_default;
                            this.send_probe(cx);
                            let state = this.prevent_default;
                            this.line(format!("probe page preventDefault={state}"), cx);
                        })
                        .ok();
                }),
            )
            .child(
                MONO.apply(div())
                    .flex()
                    .flex_col()
                    .children(self.log.iter().map(|line| div().child(line.clone()))),
            );
        div()
            .key_context(ROOT_CONTEXT)
            .on_action(cx.listener(|this, _: &ProbeErase, _, cx| {
                this.line("gpui action ProbeErase (Backspace)".into(), cx)
            }))
            .on_action(cx.listener(|this, _: &ProbeShortcut, _, cx| {
                this.line("gpui action ProbeShortcut (Cmd-J)".into(), cx)
            }))
            .size_full()
            .flex()
            .bg(theme.deep)
            .child(panel)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.surface.clone()),
            )
    }
}
