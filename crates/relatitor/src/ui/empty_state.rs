//! Empty states: what a panel shows when it has nothing yet, with what to do
//! about it.
//!
//! ```ignore
//! EmptyState::new(Icon::Play, "No results yet")
//!     .message("Write a query and press ⌘↵ to run it.")
//!     .action(Button::new("run", "Run query").kind(ButtonKind::Primary))
//! ```
//!
//! The empty state is not a control. An action put in it keeps its own states.

use gpui::{AnyElement, App, SharedString, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::theme::ActiveTheme;
use crate::typography::{BODY, SMALL};

/// An empty state. See the module documentation for an example.
#[derive(IntoElement)]
pub struct EmptyState {
    icon: Icon,
    title: SharedString,
    message: Option<SharedString>,
    action: Option<AnyElement>,
}

impl EmptyState {
    pub fn new(icon: Icon, title: impl Into<SharedString>) -> Self {
        Self {
            icon,
            title: title.into(),
            message: None,
            action: None,
        }
    }

    /// A sentence under the title saying what to do.
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// A control under the message, usually a button.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .p(px(24.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(44.))
                    .rounded_full()
                    .bg(theme.raised)
                    .border_1()
                    .border_color(theme.line)
                    .text_color(theme.muted)
                    .child(icon(self.icon).size(px(22.))),
            )
            .child(
                BODY.apply(div())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(self.title),
            )
            .when_some(self.message, |this, message| {
                this.child(
                    SMALL
                        .apply(div())
                        .max_w(px(280.))
                        .text_center()
                        .text_color(theme.muted)
                        .child(message),
                )
            })
            .when_some(self.action, |this, action| {
                this.child(div().pt(px(4.)).child(action))
            })
    }
}
