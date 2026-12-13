//! The all-months chart (issue #45): one bar per month across the whole
//! range of the property shown, from the first month with data to the last,
//! with the empty months between drawn as empty. The months of the year in
//! view are at full strength (`h3`); the others are `h3` faded with
//! [`with_alpha`]. The chart scrolls sideways when the range is long.
//!
//! Hovering a month shows it and its count; clicking it shows its year and
//! selects its days, which sets the shared date filter.

use gpui::{AnyElement, Context, Rgba, div, prelude::*, px};
use relatitor_core::explore::time::{MonthCount, all_months, count_words, month_name};
use relatitor_core::shell::DatabaseId;

use super::heatmap::GAP;
use crate::shell::Shell;
use crate::theme::{Theme, with_alpha};
use crate::typography::MONO;
use crate::ui::tooltip::Tooltip;

/// The tallest month bar, in pixels.
const HEIGHT: f32 = 72.;

/// The width of one month bar, in pixels.
const WIDTH: f32 = 12.;

/// How strong the months outside the year in view are drawn.
pub const FADED: f32 = 0.4;

/// The fill of a month bar: `h3` for a month of the year in view, else `h3`
/// faded.
pub fn month_fill(theme: &Theme, in_view: bool) -> Rgba {
    if in_view {
        theme.h3
    } else {
        with_alpha(theme.h3, FADED)
    }
}

/// Every month from the first to the last with data, with its fill when
/// `shown` is the year in view.
pub fn month_fills(
    theme: &Theme,
    months: &[MonthCount],
    shown: Option<i32>,
) -> Vec<(MonthCount, Rgba)> {
    all_months(months)
        .into_iter()
        .map(|m| (m, month_fill(theme, Some(m.year) == shown)))
        .collect()
}

/// The debug selector of a month's bar: `time-month-2024-03`.
pub fn month_selector(month: &MonthCount) -> String {
    format!("time-month-{}-{:02}", month.year, month.month)
}

/// The chart of every month from the first to the last with data. `shown`
/// is the year in view.
pub fn months_chart(
    id: DatabaseId,
    months: &[MonthCount],
    shown: Option<i32>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let all = month_fills(theme, months, shown);
    let max = all.iter().map(|(m, _)| m.count).max().unwrap_or(0).max(1);
    let bars = all.into_iter().enumerate().map(|(at, (month, fill))| {
        let height = if month.count == 0 {
            0.
        } else {
            (month.count as f32 / max as f32 * HEIGHT).max(2.)
        };
        // A year is named under its January, and under the first month.
        let label = (at == 0 || month.month == 1).then(|| month.year.to_string());
        let selector = month_selector(&month);
        div()
            .id(("explore-time-month", at))
            .debug_selector(move || selector.clone())
            .flex_none()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .cursor_pointer()
            .tooltip(Tooltip::text(
                format!(
                    "{} {} · {}",
                    month_name(month.month),
                    month.year,
                    count_words(month.count)
                ),
                None,
            ))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.time_show_month(id, month, cx);
            }))
            .child(
                div()
                    .w_full()
                    .h(px(HEIGHT))
                    .flex()
                    .flex_col()
                    .justify_end()
                    .border_b_1()
                    .border_color(theme.line)
                    .child(div().w_full().h(px(height)).rounded_t(px(2.)).bg(fill)),
            )
            .child(div().h(px(16.)).whitespace_nowrap().children(label))
    });
    div()
        .id("explore-time-months-scroll")
        .debug_selector(|| "explore-time-months".into())
        .w_full()
        .overflow_x_scroll()
        .child(
            MONO.apply(div())
                .flex()
                .items_end()
                .gap(px(GAP))
                .text_size(px(10.))
                .text_color(theme.muted)
                .children(bars),
        )
        .into_any_element()
}
