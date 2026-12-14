//! List rows with a count: a label and how many there are, as the Query sidebar
//! lists labels and relationship types (`docs/design/screens.md`, "Shell").
//!
//! ```ignore
//! ListRow::new("person", "Person")
//!     .dot(theme.label(0).fill)
//!     .count(12_408)
//!     .selected(self.label == "Person")
//!     .on_click(cx.listener(|this, _, _, cx| this.pick("Person", cx)))
//! ListRow::new("knows", "KNOWS").icon(Icon::Route).count(31_977)
//! ```
//!
//! A row with a click handler is a control: a tab stop with hover, pressed,
//! focused and disabled states; Enter or Space clicks it. The selected row sits on
//! the raised fill. Counts are in the mono face with thousands separated.

use std::rc::Rc;

use gpui::{App, ClickEvent, ElementId, Rgba, SharedString, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme, mix, with_alpha};
use crate::typography::{BODY, MONO};

use super::button::{HOVER_MIX, PRESSED_MIX};
use super::interaction::{Interaction, Interactive, Look};
use super::tooltip::Tooltip;

/// `count` with its thousands separated by commas, as `12,408`.
pub fn format_count(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The colours of a row.
pub fn row_look(selected: bool, state: Interaction, theme: &Theme) -> Look {
    let clear = with_alpha(theme.text, 0.);
    let rest = if selected {
        Look::new(theme.raised_2, theme.text, clear)
    } else {
        Look::new(clear, theme.text, clear)
    };
    match state {
        Interaction::Rest => rest,
        Interaction::Hover => Look {
            background: if selected {
                mix(theme.raised_2, theme.text, HOVER_MIX)
            } else {
                with_alpha(theme.text, 0.06)
            },
            ..rest
        },
        Interaction::Pressed => Look {
            background: mix(theme.raised_2, theme.text, PRESSED_MIX),
            ..rest
        },
        Interaction::Focused => rest.focused(),
        Interaction::Disabled => rest.disabled(),
    }
}

/// What sits before the label.
#[derive(Clone, Copy)]
enum Lead {
    None,
    Dot(Rgba),
    Icon(Icon),
}

/// A row. See the module documentation for examples.
#[derive(IntoElement)]
pub struct ListRow {
    id: ElementId,
    label: SharedString,
    lead: Lead,
    count: Option<u64>,
    wrap_count: bool,
    selected: bool,
    disabled: bool,
    preview: Option<Interaction>,
    on_click: Option<crate::ui::button::ClickHandler>,
}

impl ListRow {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            lead: Lead::None,
            count: None,
            wrap_count: false,
            selected: false,
            disabled: false,
            preview: None,
            on_click: None,
        }
    }

    /// A colour dot before the label, such as a label's slot colour (ADR-0017).
    pub fn dot(mut self, colour: Rgba) -> Self {
        self.lead = Lead::Dot(colour);
        self
    }

    /// An icon before the label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.lead = Lead::Icon(icon);
        self
    }

    /// The count at the end of the row.
    pub fn count(mut self, count: u64) -> Self {
        self.count = Some(count);
        self
    }

    /// For a resizable sidebar, let the count drop below the name before
    /// the name is cut to a few letters. Hover gives the complete label.
    pub fn wrap_count(mut self) -> Self {
        self.wrap_count = true;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws the row held in one state (the gallery).
    pub fn preview(mut self, state: Interaction) -> Self {
        self.preview = Some(state);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ListRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let selected = self.selected;
        let label = self.label.clone();
        let element = BODY
            .apply(div().id(self.id))
            .flex()
            .items_center()
            .gap(px(8.))
            .map(|row| {
                if self.wrap_count {
                    row.min_h(px(26.))
                        .px(px(6.))
                        .py(px(2.))
                        .tooltip(Tooltip::text(self.label.clone(), None))
                } else {
                    row.h(px(26.)).px(px(12.))
                }
            })
            .rounded(px(4.))
            .border_1()
            .map(|this| match self.lead {
                Lead::None => this,
                Lead::Dot(colour) => {
                    this.child(div().size(px(9.)).flex_none().rounded_full().bg(colour))
                }
                Lead::Icon(each) => this.child(
                    div()
                        .flex_none()
                        .text_color(theme.muted)
                        .child(icon(each).size(px(14.))),
                ),
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_x(px(8.))
                    .when(self.wrap_count, |text| text.flex_wrap())
                    .child(
                        div()
                            .debug_selector(|| format!("list-row-name-{label}"))
                            .flex_1()
                            .min_w(px(if self.wrap_count { 80. } else { 0. }))
                            .truncate()
                            .child(self.label),
                    )
                    .when_some(self.count, |this, count| {
                        this.child(
                            MONO.apply(div())
                                .debug_selector(|| format!("list-row-count-{label}"))
                                .flex_none()
                                .text_color(theme.muted)
                                .child(format_count(count)),
                        )
                    }),
            );
        let looks = |state| row_look(selected, state, &theme);
        if self.on_click.is_none() && self.preview.is_none() && !self.disabled {
            return looks(Interaction::Rest).paint(element, &theme);
        }
        let mode = Interactive::new(self.disabled, self.preview);
        mode.apply(element, looks, &theme)
            .when_some(self.on_click.filter(|_| mode.is_live()), |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::interaction::assert_states_differ;

    #[test]
    fn counts_have_thousands_separated() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1_000), "1,000");
        assert_eq!(format_count(12_408), "12,408");
        assert_eq!(format_count(31_977_000), "31,977,000");
        assert_eq!(format_count(u64::MAX), "18,446,744,073,709,551,615");
    }

    #[test]
    fn rows_show_every_state_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for selected in [false, true] {
                assert_states_differ(&format!("row selected {selected}"), |state| {
                    row_look(selected, state, &theme)
                });
            }
        }
    }

    #[test]
    fn the_selected_row_is_raised() {
        let theme = Theme::dark();
        assert_eq!(
            row_look(true, Interaction::Rest, &theme).background,
            theme.raised_2
        );
    }
}
