//! The gaps callout (issue #45): when a period is thin compared with its
//! neighbours, by the core's rule ([`gaps`]), a callout above the chart says
//! so with the counts and offers to show it. Show moves the lens to the
//! gap's first year and the Month grain; it does not change the shared
//! filter (provisional). With more than one gap the callout names the
//! longest and says how many more there are.

use gpui::{AnyElement, Context, Rgba, div, prelude::*, px};
use relatitor_core::explore::time::{Gap, gap_words, month_name};
use relatitor_core::shell::DatabaseId;

use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::{BODY, SMALL};
use crate::ui::button::Button;

/// The callout's colours: its icon, its ground and its border. The icon is
/// the warning colour and carries the warning icon, so the status is never
/// shown by colour alone.
pub fn callout_colours(theme: &Theme) -> (Rgba, Rgba, Rgba) {
    (theme.warn, theme.raised, theme.line)
}

/// What the Show button says: `Show Jul 2024`.
pub fn show_words(gap: &Gap) -> String {
    format!("Show {} {}", month_name(gap.first.1), gap.first.0)
}

/// The callout for `gaps`, longest first; nothing when there are none.
pub fn gap_callout(
    id: DatabaseId,
    gaps: &[Gap],
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let gap = gaps.first()?;
    let more = gaps.len() - 1;
    let (ink, ground, border) = callout_colours(theme);
    let more = (more > 0).then(|| {
        SMALL
            .apply(div())
            .text_color(theme.muted)
            .child(if more == 1 {
                "and 1 more thin period".to_owned()
            } else {
                format!("and {more} more thin periods")
            })
    });
    Some(
        div()
            .debug_selector(|| "explore-time-gap".into())
            .flex()
            .items_center()
            .gap(px(10.))
            .mb(px(12.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(ground)
            .child(div().text_color(ink).child(icon(Icon::Warning)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        BODY.apply(div())
                            .text_color(theme.text)
                            .child(gap_words(gap)),
                    )
                    .children(more),
            )
            .child(
                div()
                    .debug_selector(|| "explore-time-gap-show".into())
                    .child(
                        Button::new("explore-time-gap-show", show_words(gap)).on_click(
                            cx.listener(move |shell, _, _, cx| {
                                shell.time_show_gap(id, cx);
                            }),
                        ),
                    ),
            )
            .into_any_element(),
    )
}
