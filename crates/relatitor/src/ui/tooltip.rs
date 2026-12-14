//! Tooltips: a short label, and a keyboard shortcut when the action has one.
//!
//! ```ignore
//! div().id("run").tooltip(Tooltip::text("Run", Some("⌘↵")))
//! ```
//!
//! GPUI shows the tooltip after the pointer rests on the element and draws it in a
//! layer above everything else. The shortcut is set in the mono face, because
//! Public Sans has no ⌘, ⇧ or ⌥.

use gpui::{AnyView, App, Context, SharedString, Window, div, prelude::*, px};

use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};

use super::interaction::overlay_shadow;

/// The view GPUI draws as a tooltip.
pub struct Tooltip {
    text: SharedString,
    shortcut: Option<SharedString>,
}

impl Tooltip {
    /// Show the unabridged label on keyboard focus as well as hover.
    /// The deferred layer can extend beyond a clipped chip or table cell.
    pub fn on_focus_and_hover(
        element: gpui::Stateful<gpui::Div>,
        key: impl Into<gpui::ElementId>,
        text: impl Into<SharedString>,
        below: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let key = key.into();
        let text = text.into();
        let focus = window.with_id(key.clone(), |window| {
            window
                .use_keyed_state("tooltip-focus", cx, |_, cx| {
                    cx.focus_handle().tab_index(0).tab_stop(true)
                })
                .read(cx)
                .clone()
        });
        let visible = focus.is_focused(window) && window.last_input_was_keyboard();
        element
            .track_focus(&focus)
            .aria_description(text.clone())
            .tooltip(Self::text(text.clone(), None))
            .when(visible, |el| {
                el.child(
                    gpui::deferred(
                        gpui::anchored()
                            .offset(gpui::point(px(0.), px(below)))
                            .snap_to_window()
                            .child(
                                div()
                                    .debug_selector(move || format!("{key}-full-label"))
                                    .max_w(px(560.))
                                    .whitespace_normal()
                                    .child(tooltip_body(cx.theme(), text, None)),
                            ),
                    )
                    .with_priority(2),
                )
            })
    }

    /// A builder for [`gpui::StatefulInteractiveElement::tooltip`].
    pub fn text(
        text: impl Into<SharedString>,
        shortcut: Option<&'static str>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        move |_, cx| {
            let text = text.clone();
            cx.new(|_| Tooltip {
                text,
                shortcut: shortcut.map(SharedString::new_static),
            })
            .into()
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Tooltips sit a little away from the pointer.
        div().pl(px(8.)).pt(px(10.)).child(tooltip_body(
            cx.theme(),
            self.text.clone(),
            self.shortcut.clone(),
        ))
    }
}

/// The tooltip's box. The gallery draws it in place to show it without a hover.
pub fn tooltip_body(
    theme: &Theme,
    text: SharedString,
    shortcut: Option<SharedString>,
) -> impl IntoElement {
    SMALL
        .apply(div())
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(5.))
        .bg(theme.chrome)
        .text_color(theme.text)
        .border_1()
        .border_color(theme.line_strong)
        .shadow(overlay_shadow(theme))
        .child(text)
        .when_some(shortcut, |this, keys| {
            this.child(MONO.apply(div()).text_color(theme.muted).child(keys))
        })
}
