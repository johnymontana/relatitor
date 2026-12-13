//! The gallery's date picker section (issue #44): the picker in each of its
//! modes, Day, Week, Month and Range, shaded by made-up day counts for
//! 2024, each with days chosen, and a line with what the last pick chose.
//! Each picker answers the keyboard once it has the focus: the arrows move,
//! Shift and an arrow extend, Enter selects, Page Up and Page Down step the
//! month.

use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::explore::calendar::{PickMode, range_words};
use relatitor_core::explore::time::{DayCounts, Weekday, add_days};
use relatitor_core::result::Date;

use crate::theme::ActiveTheme;
use crate::typography::{CAPTION, MONO};
use crate::ui::date_picker::{DatePicker, DatePickerEvent};

use super::Gallery;

fn d(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

/// Made-up counts for 2024: weekdays busier than weekends, a busy spell in
/// mid-March, and no data at all from 18 to 24 March.
pub fn sample_counts() -> DayCounts {
    let mut by_day = std::collections::BTreeMap::new();
    let mut day = d(2024, 1, 1);
    let mut i: u64 = 0;
    while day.year == 2024 {
        let quiet = day.month == 3 && (18..=24).contains(&day.day);
        let weekend = (i + 1) % 7 >= 5;
        let busy = day.month == 3 && (11..=15).contains(&day.day);
        let count = match (quiet, weekend, busy) {
            (true, _, _) => 0,
            (_, _, true) => 9 + i % 4,
            (_, true, _) => i % 3,
            _ => 1 + (i * 7) % 5,
        };
        if count > 0 {
            by_day.insert(day, count);
        }
        day = add_days(day, 1);
        i += 1;
    }
    DayCounts { year: 2024, by_day }
}

/// The pickers shown, one per mode.
pub struct DatePickerDemo {
    pickers: Vec<(PickMode, Entity<DatePicker>)>,
    last: Option<(PickMode, (Date, Date))>,
    _subscriptions: Vec<Subscription>,
}

impl DatePickerDemo {
    pub fn new(cx: &mut Context<Gallery>) -> Self {
        let counts = Arc::new(sample_counts());
        let chosen = [
            (PickMode::Day, (d(2024, 3, 13), d(2024, 3, 14))),
            (PickMode::Week, (d(2024, 3, 11), d(2024, 3, 18))),
            (PickMode::Month, (d(2024, 3, 1), d(2024, 4, 1))),
            (PickMode::Range, (d(2024, 3, 6), d(2024, 3, 21))),
        ];
        let mut pickers = Vec::new();
        let mut subscriptions = Vec::new();
        for (mode, range) in chosen {
            let counts = counts.clone();
            let picker = cx.new(|cx| {
                let mut picker = DatePicker::new(picker_name(mode), range.0, Weekday::Monday, cx);
                picker.set_counts(Some(counts), cx);
                picker.show(Some(range), cx);
                picker.set_mode(mode, cx);
                picker
            });
            subscriptions.push(cx.subscribe(
                &picker,
                move |gallery, _, event: &DatePickerEvent, cx| {
                    if let DatePickerEvent::Chosen(range) = event {
                        gallery.date_picker.last = Some((mode, *range));
                        gallery
                            .demo
                            .activated(format!("date picker {}", range_words(*range)));
                        cx.notify();
                    }
                },
            ));
            pickers.push((mode, picker));
        }
        Self {
            pickers,
            last: None,
            _subscriptions: subscriptions,
        }
    }

    /// The picker of `mode`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn picker(&self, mode: PickMode) -> Option<&Entity<DatePicker>> {
        self.pickers
            .iter()
            .find(|(m, _)| *m == mode)
            .map(|(_, p)| p)
    }
}

/// The name, and selector prefix, of the picker of `mode`.
pub fn picker_name(mode: PickMode) -> &'static str {
    match mode {
        PickMode::Day => "gallery-date-day",
        PickMode::Week => "gallery-date-week",
        PickMode::Month => "gallery-date-month",
        PickMode::Range => "gallery-date-range",
    }
}

/// Every mode side by side, and what the last pick chose.
pub fn date_picker(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let demo = &gallery.date_picker;
    let last = match demo.last {
        Some((mode, range)) => format!(
            "{} chose {}, from {} to {} (to exclusive)",
            mode.title(),
            range_words(range),
            range.0,
            range.1
        ),
        None => "Nothing chosen yet. Click a day, or focus a picker and use the arrows, \
                 Shift and the arrows, Enter, Page Up and Page Down."
            .to_owned(),
    };
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(28.))
                .children(demo.pickers.iter().map(|(mode, picker)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p(px(12.))
                        .rounded(px(6.))
                        .bg(theme.raised)
                        .border_1()
                        .border_color(theme.line)
                        .child(
                            CAPTION
                                .apply(div())
                                .text_color(theme.muted)
                                .child(format!("{} mode", mode.title())),
                        )
                        .child(picker.clone())
                })),
        )
        .child(
            MONO.apply(div())
                .debug_selector(|| "gallery-date-last".into())
                .text_color(theme.muted)
                .child(last),
        )
        .into_any_element()
}
