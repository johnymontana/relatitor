//! Popovers: a floating panel under a trigger, for a few settings or details,
//! such as the query toolbar's Params.
//!
//! ```ignore
//! Popover::new("params", self.params_open)
//!     .trigger(
//!         Button::new("params-button", "Params").on_click(cx.listener(|this, _, _, cx| {
//!             this.params_open = !this.params_open;
//!             cx.notify();
//!         })),
//!     )
//!     .content(popover_panel(cx.theme()).child(SectionCaption::new("Parameters")))
//!     .on_dismiss(cx.listener(|this, _, _, cx| {
//!         this.params_open = false;
//!         cx.notify();
//!     }))
//! ```
//!
//! The popover is controlled: its owner keeps whether it is open. GPUI draws the
//! panel in a deferred layer above the rest of the window (`deferred` and
//! `anchored`), kept inside the window. A click outside the panel or Escape, while
//! the focus is in the trigger or the panel, dismisses it. The click outside is
//! taken by the dismissal and does not also reach what is under it, so clicking
//! the trigger again closes the popover rather than reopening it.
//!
//! Over the graph page, popovers are GPUI elements on macOS only (ADR-0011).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, KeyBinding, Window, actions, anchored, deferred, div,
    prelude::*, px,
};

use crate::theme::Theme;
use crate::typography::BODY;

use super::interaction::overlay_shadow;

actions!(
    popover,
    [
        /// Close the popover.
        Dismiss
    ]
);

/// The key context of a popover and its trigger.
pub const CONTEXT: &str = "Popover";

/// Escape dismisses, in the popover's context only (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("escape", Dismiss, Some(CONTEXT))]
}

/// The width of a popover panel, from the design brief's `.popover`.
pub const PANEL_WIDTH: f32 = 232.;

/// The panel's box, for building a popover's content. The gallery also draws it
/// in place to show an open popover without a click.
pub fn popover_panel(theme: &Theme) -> Div {
    BODY.apply(div())
        .flex()
        .flex_col()
        .gap(px(7.))
        .w(px(PANEL_WIDTH))
        .p(px(10.))
        .rounded(px(8.))
        .bg(theme.ground)
        .text_color(theme.text)
        .border_1()
        .border_color(theme.line_strong)
        .shadow(overlay_shadow(theme))
}

type DismissHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A trigger and, when open, its floating panel. See the module documentation.
#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    open: bool,
    trigger: Option<AnyElement>,
    content: Option<AnyElement>,
    on_dismiss: Option<DismissHandler>,
}

impl Popover {
    pub fn new(id: impl Into<ElementId>, open: bool) -> Self {
        Self {
            id: id.into(),
            open,
            trigger: None,
            content: None,
            on_dismiss: None,
        }
    }

    /// What opens the popover, usually a button whose click toggles it.
    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    /// The panel's content. Build it on [`popover_panel`].
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Called when a click outside or Escape asks to close the popover.
    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Popover {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let dismiss = self.on_dismiss;
        let open = self.open;
        div()
            .id(self.id)
            .flex()
            .flex_col()
            .items_start()
            .flex_none()
            .key_context(CONTEXT)
            .when_some(dismiss.clone().filter(|_| open), |this, handler| {
                this.on_action(move |_: &Dismiss, window, cx| handler(window, cx))
            })
            .children(self.trigger)
            .when(open, |this| {
                let panel =
                    div()
                        .pt(px(4.))
                        .children(self.content)
                        .when_some(dismiss, |this, handler| {
                            this.on_mouse_down_out(move |_, window, cx| {
                                handler(window, cx);
                                cx.stop_propagation();
                            })
                        });
                this.child(
                    deferred(anchored().snap_to_window_with_margin(px(8.)).child(panel))
                        .with_priority(1),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_is_bound_only_in_the_popover_context() {
        for binding in key_bindings() {
            assert_eq!(binding.predicate().expect("a context").to_string(), CONTEXT);
        }
    }
}
