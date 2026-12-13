//! The Week, Month and Year grains: one bar per period in `h3` of the
//! amounts scale, with its count. Weeks start on the day the system says and
//! are regrouped from the year's days in the core; months are the year's
//! days added up; years come from the per-year counts, with the empty years
//! between the first and the last drawn as empty.
//!
//! Hovering a bar shows its period and count; clicking it sets the shared
//! date filter to the period. Bars in the selected days take the selection
//! ring.

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::explore::time::{
    self as core, DayCounts, Weekday, add_days, count_words, day_words, month_name, months, weeks,
};
use relatitor_core::result::Date;
use relatitor_core::shell::DatabaseId;

use super::heatmap::{CELL, GAP};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::MONO;
use crate::ui::tooltip::Tooltip;

/// The tallest bar, in pixels.
const BAR_HEIGHT: f32 = 140.;

/// One bar: its period, first and last day, its label under the bar and
/// its count.
pub struct Bar {
    pub first: Date,
    pub last: Date,
    pub label: String,
    pub words: String,
    pub count: u64,
    /// Whether the count is written above the bar; narrow bars leave it to
    /// the tooltip.
    pub show_count: bool,
}

fn date(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

/// The bars of the weeks of a year.
pub fn week_list(days: &DayCounts, first: Weekday) -> Vec<Bar> {
    weeks(days, first)
        .into_iter()
        .map(|(start, count)| {
            let last = add_days(start, 6);
            // A week is named by the month it starts, when it holds a 1st.
            let label = (0..7)
                .map(|i| add_days(start, i))
                .find(|d| d.day == 1 && d.year == i64::from(days.year))
                .map(|d| month_name(d.month).to_owned())
                .unwrap_or_default();
            Bar {
                first: start,
                last,
                label,
                words: format!("Week of {} · {}", day_words(start), count_words(count)),
                count,
                show_count: false,
            }
        })
        .collect()
}

/// The bars of the months of a year.
pub fn month_list(days: &DayCounts) -> Vec<Bar> {
    let year = i64::from(days.year);
    months(days)
        .into_iter()
        .enumerate()
        .map(|(m, count)| {
            let month = m as u8 + 1;
            let first = date(year, month, 1);
            let next = if month == 12 {
                date(year + 1, 1, 1)
            } else {
                date(year, month + 1, 1)
            };
            Bar {
                first,
                last: add_days(next, -1),
                label: month_name(month).to_owned(),
                words: format!("{} {year} · {}", month_name(month), count_words(count)),
                count,
                show_count: true,
            }
        })
        .collect()
}

/// The bars of every year from the first to the last with data.
pub fn year_list(years: &[(i32, u64)]) -> Vec<Bar> {
    core::year_bars(years)
        .into_iter()
        .map(|(year, count)| {
            let y = i64::from(year);
            Bar {
                first: date(y, 1, 1),
                last: date(y, 12, 31),
                label: year.to_string(),
                words: format!("{year} · {}", count_words(count)),
                count,
                show_count: true,
            }
        })
        .collect()
}

pub fn week_bars(
    id: DatabaseId,
    days: &DayCounts,
    first: Weekday,
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    bar_chart(id, "week", week_list(days, first), selected, theme, cx)
}

pub fn month_bars(
    id: DatabaseId,
    days: &DayCounts,
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    bar_chart(id, "month", month_list(days), selected, theme, cx)
}

pub fn year_bars(
    id: DatabaseId,
    years: &[(i32, u64)],
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    bar_chart(id, "year", year_list(years), selected, theme, cx)
}

/// Whether a bar's period meets the selected days.
fn meets(bar: &Bar, selected: Option<(Date, Date)>) -> bool {
    selected.is_some_and(|(first, last)| bar.first <= last && first <= bar.last)
}

/// The debug selector of bar `at` of a chart: `time-bar-month-2`.
pub fn bar_selector(kind: &str, at: usize) -> String {
    format!("time-bar-{kind}-{at}")
}

fn bar_chart(
    id: DatabaseId,
    kind: &'static str,
    bars: Vec<Bar>,
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let max = bars.iter().map(|b| b.count).max().unwrap_or(0).max(1);
    // As wide as a year's heatmap, or wider for many years.
    let width = (54. * (CELL + GAP)).max(bars.len() as f32 * 14.);
    MONO.apply(div())
        .debug_selector(move || format!("explore-time-bars-{kind}"))
        .flex()
        .items_end()
        .gap(px(GAP))
        .w(px(width))
        .text_size(px(10.))
        .text_color(theme.muted)
        .children(bars.into_iter().enumerate().map(|(at, bar)| {
            let height = if bar.count == 0 {
                0.
            } else {
                (bar.count as f32 / max as f32 * BAR_HEIGHT).max(2.)
            };
            let selected = meets(&bar, selected);
            let (first, last) = (bar.first, bar.last);
            let selector = bar_selector(kind, at);
            div()
                .id((kind, at))
                .debug_selector(move || selector.clone())
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .cursor_pointer()
                .tooltip(Tooltip::text(bar.words.clone(), None))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Err(why) = shell.time_select_days(id, first, last, cx) {
                        log::warn!("explore: the period was not selected: {why}");
                    }
                }))
                .child(div().h(px(16.)).child(if bar.show_count {
                    bar.count.to_string()
                } else {
                    String::new()
                }))
                .child(
                    div()
                        .w_full()
                        .h(px(BAR_HEIGHT))
                        .flex()
                        .flex_col()
                        .justify_end()
                        .border_b_1()
                        .border_color(theme.line)
                        .child(
                            div()
                                .w_full()
                                .h(px(height))
                                .rounded_t(px(2.))
                                .bg(theme.h3)
                                .when(selected, |this| this.border_2().border_color(theme.select)),
                        ),
                )
                .child(div().h(px(16.)).overflow_hidden().child(bar.label))
        }))
        .into_any_element()
}
