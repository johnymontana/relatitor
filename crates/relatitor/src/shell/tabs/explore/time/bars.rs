//! The Week, Month and Year grains: one bar per period in `h3` of the
//! amounts scale, with its count. Weeks start on the day the system says and
//! are regrouped from the year's days in the core; months are the year's
//! days added up; years come from the per-year counts, with the empty years
//! between the first and the last drawn as empty.
//!
//! Hovering a bar shows its period and count; clicking it sets the shared
//! date filter to the period. Bars in the selected days take the selection
//! ring and, in the light theme, its yellow halo.
//!
//! The counts by weekday (issue #45) use the same chart: seven bars over the
//! year in view, in the order of the system's week start. A weekday is not a
//! period, so its bars are not clickable.

use gpui::{AnyElement, BoxShadow, Context, Div, Rgba, div, prelude::*, px};
use relatitor_core::explore::time::{
    self as core, DayCounts, Weekday, add_days, count_words, day_words, month_name, months,
    weekday_counts, weeks,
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

/// The tallest bar of the weekday chart, in pixels.
const WEEKDAY_HEIGHT: f32 = 72.;

/// The width of one weekday bar and its gap, in pixels.
const WEEKDAY_WIDTH: f32 = 44.;

/// The fill of a nonempty bar in the grain and weekday charts: `h3` of
/// the amounts scale.
pub fn bar_fill(theme: &Theme) -> Rgba {
    theme.h3
}

/// One bar: its period, first and last day, its label under the bar and
/// its count.
pub struct Bar {
    /// The days a click selects; `None` for a bar that is not a period.
    pub period: Option<(Date, Date)>,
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
                period: Some((start, last)),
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
                period: Some((first, add_days(next, -1))),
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
                period: Some((date(y, 1, 1), date(y, 12, 31))),
                label: year.to_string(),
                words: format!("{year} · {}", count_words(count)),
                count,
                show_count: true,
            }
        })
        .collect()
}

/// The bars of the weekdays over the year in view, in the order of a week
/// that starts on `first`.
pub fn weekday_list(days: &DayCounts, first: Weekday) -> Vec<Bar> {
    weekday_counts(days, first)
        .into_iter()
        .map(|(day, count)| Bar {
            period: None,
            label: day.short().to_owned(),
            words: format!("{}s in {} · {}", day.short(), days.year, count_words(count)),
            count,
            show_count: true,
        })
        .collect()
}

/// How wide a grain chart is: as wide as a year's heatmap, or wider for
/// many bars.
fn grain_width(bars: usize) -> f32 {
    (54. * (CELL + GAP)).max(bars as f32 * 14.)
}

pub fn week_bars(
    id: DatabaseId,
    days: &DayCounts,
    first: Weekday,
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let bars = week_list(days, first);
    let size = (grain_width(bars.len()), BAR_HEIGHT);
    bar_chart(id, "week", bars, size, selected, theme, cx)
}

pub fn month_bars(
    id: DatabaseId,
    days: &DayCounts,
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let bars = month_list(days);
    let size = (grain_width(bars.len()), BAR_HEIGHT);
    bar_chart(id, "month", bars, size, selected, theme, cx)
}

pub fn year_bars(
    id: DatabaseId,
    years: &[(i32, u64)],
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let bars = year_list(years);
    let size = (grain_width(bars.len()), BAR_HEIGHT);
    bar_chart(id, "year", bars, size, selected, theme, cx)
}

/// The counts by weekday over the year in view: seven bars, not clickable.
pub fn weekday_bars(
    id: DatabaseId,
    days: &DayCounts,
    first: Weekday,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let size = (7. * WEEKDAY_WIDTH, WEEKDAY_HEIGHT);
    bar_chart(
        id,
        "weekday",
        weekday_list(days, first),
        size,
        None,
        theme,
        cx,
    )
}

/// Whether a bar's period meets the selected days.
fn meets(bar: &Bar, selected: Option<(Date, Date)>) -> bool {
    match (bar.period, selected) {
        (Some((first, last)), Some((from, to))) => first <= to && from <= last,
        _ => false,
    }
}

/// The debug selector of bar `at` of a chart: `time-bar-month-2`.
pub fn bar_selector(kind: &str, at: usize) -> String {
    format!("time-bar-{kind}-{at}")
}

/// Leave room for the two sides of the ring and a strip of the fill, even
/// at zero. The empty step distinguishes a selected zero from a small count.
fn bar_mark(height: f32, selected: bool, theme: &Theme) -> Div {
    div()
        .w_full()
        .h(px(height))
        .rounded_t(px(2.))
        .bg(if height == 0. {
            theme.h0
        } else {
            bar_fill(theme)
        })
        .when(selected, |this| {
            this.min_h(px(8.))
                .border_2()
                .border_color(theme.select)
                .shadow(vec![
                    BoxShadow::new(px(0.), px(0.), theme.select_halo.into()).spread_radius(px(2.)),
                ])
        })
}

/// A bar chart `size` wide and with bars up to its height tall. A bar with a
/// period selects it when clicked.
fn bar_chart(
    id: DatabaseId,
    kind: &'static str,
    bars: Vec<Bar>,
    size: (f32, f32),
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let (width, tallest) = size;
    let max = bars.iter().map(|b| b.count).max().unwrap_or(0).max(1);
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
                (bar.count as f32 / max as f32 * tallest).max(2.)
            };
            let selected = meets(&bar, selected);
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
                .tooltip(Tooltip::text(bar.words.clone(), None))
                .when_some(bar.period, |this, (first, last)| {
                    this.cursor_pointer()
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            if let Err(why) = shell.time_select_days(id, first, last, cx) {
                                log::warn!("explore: the period was not selected: {why}");
                            }
                        }))
                })
                .child(div().h(px(16.)).child(if bar.show_count {
                    bar.count.to_string()
                } else {
                    String::new()
                }))
                .child(
                    div()
                        .w_full()
                        .h(px(tallest))
                        .flex()
                        .flex_col()
                        .justify_end()
                        .border_b_1()
                        .border_color(theme.line)
                        .child(bar_mark(height, selected, theme)),
                )
                .child(div().h(px(16.)).overflow_hidden().child(bar.label))
        }))
        .into_any_element()
}

#[test]
fn selection_marks_empty_and_filled_bars_in_both_themes() {
    for theme in [Theme::dark(), Theme::light()] {
        for (height, fill) in [(0., theme.h0), (2., theme.h3), (BAR_HEIGHT, theme.h3)] {
            let mut mark = bar_mark(height, true, &theme);
            let style = mark.style();
            assert_eq!(style.min_size.height, Some(px(8.).into()));
            assert_eq!(style.background, Some(fill.into()));
            assert_eq!(style.border_color, Some(theme.select.into()));
            let halo = &style.box_shadow.as_ref().unwrap()[0];
            assert_eq!(halo.color, theme.select_halo.into());
            assert_eq!(halo.spread_radius, px(2.));
        }
        let mut empty = bar_mark(0., false, &theme);
        assert_eq!(empty.style().size.height, Some(px(0.).into()));
        assert!(empty.style().min_size.height.is_none());
        assert!(empty.style().box_shadow.is_none());
    }
}
