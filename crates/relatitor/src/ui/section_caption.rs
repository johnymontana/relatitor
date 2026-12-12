//! Section captions: the small capitals that head a group in a panel, such as
//! PROPERTIES or RELATIONSHIPS, with an optional count or control at the end.
//!
//! ```ignore
//! SectionCaption::new("Labels")
//! SectionCaption::new("Relationships").count(31_977)
//! SectionCaption::new("Saved queries").end(Button::icon_only("add", Icon::Plus, "Save query"))
//! ```
//!
//! A caption is a heading, not a control: it has no interactive states. Anything
//! put at its end keeps its own.

use gpui::{AnyElement, App, SharedString, Window, div, prelude::*, px};

use crate::theme::ActiveTheme;
use crate::typography::{CAPTION, MONO};

use super::list_row::format_count;

/// A section caption. See the module documentation for examples.
#[derive(IntoElement)]
pub struct SectionCaption {
    text: SharedString,
    end: Option<AnyElement>,
    rule: bool,
}

impl SectionCaption {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            end: None,
            rule: false,
        }
    }

    /// A count at the end, in the mono face.
    pub fn count(self, count: u64) -> Self {
        self.end(MONO.apply(div()).child(format_count(count)))
    }

    /// Any element at the end, such as an icon button.
    pub fn end(mut self, element: impl IntoElement) -> Self {
        self.end = Some(element.into_any_element());
        self
    }

    /// A line under the caption, as at the top of a card.
    pub fn rule(mut self) -> Self {
        self.rule = true;
        self
    }
}

impl RenderOnce for SectionCaption {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .min_h(px(30.))
            .px(px(12.))
            .pt(px(10.))
            .pb(px(6.))
            .text_color(theme.muted)
            .when(self.rule, |this| {
                this.py(px(8.)).border_b_1().border_color(theme.line)
            })
            .child(CAPTION.text(self.text))
            .children(self.end)
    }
}
