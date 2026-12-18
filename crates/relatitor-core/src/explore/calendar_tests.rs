use super::*;
use crate::explore::filter::{Output, compile};
use crate::explore::profile::PropertyType;
use crate::explore::time::day_range;
use crate::result::{LocalDateTime, LocalTime, Value};

fn d(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

fn counts(year: i32, days: &[(Date, u64)]) -> DayCounts {
    DayCounts {
        year,
        by_day: days.iter().copied().collect(),
    }
}

const ZONED: PropertyKind = PropertyKind::DateTime { zoned: true };
const LOCAL: PropertyKind = PropertyKind::DateTime { zoned: false };

/// The 1st of a month that falls on each weekday, Monday first.
const FIRSTS: [(i32, u8, Weekday); 7] = [
    (2024, 1, Weekday::Monday),
    (2024, 10, Weekday::Tuesday),
    (2024, 5, Weekday::Wednesday),
    (2024, 2, Weekday::Thursday),
    (2024, 3, Weekday::Friday),
    (2024, 6, Weekday::Saturday),
    (2024, 9, Weekday::Sunday),
];

#[test]
fn modes_have_titles_words_and_order() {
    assert_eq!(
        PickMode::ALL.map(PickMode::title),
        ["Day", "Week", "Month", "Range"]
    );
    for mode in PickMode::ALL {
        assert_eq!(PickMode::from_word(mode.word()), Some(mode));
        assert_eq!(PickMode::ALL[mode.index()], mode);
    }
    assert_eq!(PickMode::from_word(" RANGE "), Some(PickMode::Range));
    assert_eq!(PickMode::from_word("year"), None);
    assert_eq!(PickMode::default(), PickMode::Day);
}

#[test]
fn a_grid_is_always_six_weeks_of_seven_days_in_date_order() {
    for first in [Weekday::Monday, Weekday::Sunday] {
        for (year, month, _) in FIRSTS {
            let grid = month_grid(year, month, first, None, 0);
            assert_eq!(grid.cells.len(), 42, "{year}-{month}");
            for (i, cell) in grid.cells.iter().enumerate() {
                assert_eq!(usize::from(cell.row), i / 7);
                assert_eq!(usize::from(cell.column), i % 7);
            }
            for pair in grid.cells.windows(2) {
                assert_eq!(add_days(pair[0].date, 1), pair[1].date);
            }
            let in_month = grid.cells.iter().filter(|c| c.in_month).count();
            assert_eq!(in_month, usize::from(days_in_month(i64::from(year), month)));
        }
    }
}

#[test]
fn the_first_of_the_month_sits_under_its_weekday() {
    for (year, month, weekday) in FIRSTS {
        for first in [Weekday::Monday, Weekday::Sunday] {
            let grid = month_grid(year, month, first, None, 0);
            let one = grid
                .cells
                .iter()
                .position(|c| c.date == d(i64::from(year), month, 1))
                .expect("the 1st is in the grid");
            let expected = (weekday.from_monday() + 7 - first.from_monday()) % 7;
            assert_eq!(one, usize::from(expected), "{year}-{month} from {first:?}");
            // The days before the 1st are the month before's.
            assert!(grid.cells[..one].iter().all(|c| !c.in_month));
            // The first column is always the week start.
            let column0 = to_naive(grid.cells[0].date).unwrap().weekday();
            assert_eq!(
                column0.num_days_from_monday() as u8,
                first.from_monday(),
                "{year}-{month}"
            );
        }
    }
}

#[test]
fn a_grid_spans_the_year_end_and_leap_february() {
    let december = month_grid(2024, 12, Weekday::Monday, None, 0);
    assert_eq!(december.cells[0].date, d(2024, 11, 25));
    assert_eq!(december.cells[41].date, d(2025, 1, 5));
    let february = month_grid(2024, 2, Weekday::Monday, None, 0);
    assert!(
        february
            .cells
            .iter()
            .any(|c| c.date == d(2024, 2, 29) && c.in_month)
    );
    let february = month_grid(2023, 2, Weekday::Monday, None, 0);
    assert!(!february.cells.iter().any(|c| c.date == d(2023, 2, 29)));
    assert!(
        month_grid(2024, 13, Weekday::Monday, None, 0)
            .cells
            .is_empty()
    );
}

#[test]
fn days_take_their_band_from_the_years_busiest_day() {
    let year = counts(
        2024,
        &[
            (d(2024, 3, 1), 1),
            (d(2024, 3, 2), 4),
            (d(2024, 3, 3), 8),
            (d(2024, 7, 9), 8),
            (d(2024, 2, 28), 2),
        ],
    );
    let max = busiest_count(&year);
    assert_eq!(max, 8);
    let grid = month_grid(2024, 3, Weekday::Monday, Some(&year), max);
    let cell = |day: Date| *grid.cells.iter().find(|c| c.date == day).unwrap();
    assert_eq!(
        (cell(d(2024, 3, 1)).count, cell(d(2024, 3, 1)).band),
        (1, Some(0))
    );
    assert_eq!(cell(d(2024, 3, 2)).band, Some(1));
    assert_eq!(cell(d(2024, 3, 3)).band, Some(3));
    assert_eq!(
        (cell(d(2024, 3, 4)).count, cell(d(2024, 3, 4)).band),
        (0, None)
    );
    // A leading day of the month before is shaded from the same counts.
    let leading = cell(d(2024, 2, 28));
    assert!(!leading.in_month);
    assert_eq!(leading.band, band(2, 8));
    // Bands are the heatmap's.
    for c in &grid.cells {
        assert_eq!(c.band, band(c.count, max));
    }
    // Counts of another year shade nothing.
    let other = month_grid(2025, 3, Weekday::Monday, Some(&year), max);
    assert!(other.cells.iter().all(|c| c.band.is_none()));
    assert_eq!(busiest_count(&DayCounts::default()), 0);
}

#[test]
fn each_mode_chooses_a_half_open_range() {
    let first = Weekday::Monday;
    let mut state = PickerState::new(d(2024, 3, 13), first);
    assert_eq!(state.range(), None);
    assert_eq!(state.select(), Some((d(2024, 3, 13), d(2024, 3, 14))));

    state.set_mode(PickMode::Week);
    assert_eq!(state.select(), Some((d(2024, 3, 11), d(2024, 3, 18))));
    let mut sunday = PickerState::new(d(2024, 3, 13), Weekday::Sunday);
    sunday.set_mode(PickMode::Week);
    assert_eq!(sunday.select(), Some((d(2024, 3, 10), d(2024, 3, 17))));

    state.set_mode(PickMode::Month);
    assert_eq!(state.select(), Some((d(2024, 3, 1), d(2024, 4, 1))));
    let mut december = PickerState::new(d(2024, 12, 31), first);
    december.set_mode(PickMode::Month);
    assert_eq!(december.select(), Some((d(2024, 12, 1), d(2025, 1, 1))));

    // Range: the first select anchors, the second closes, in either order.
    state.set_mode(PickMode::Range);
    assert_eq!(state.select(), None);
    assert_eq!(state.anchor, Some(d(2024, 3, 13)));
    state.move_by(-5);
    assert_eq!(state.select(), Some((d(2024, 3, 8), d(2024, 3, 14))));
    assert_eq!(state.anchor, None);
    assert_eq!(state.range(), Some((d(2024, 3, 8), d(2024, 3, 14))));
    // A range of one day.
    assert_eq!(state.select(), None);
    assert_eq!(state.select(), Some((d(2024, 3, 8), d(2024, 3, 9))));
}

#[test]
fn a_week_across_the_year_end_starts_in_december() {
    let mut state = PickerState::new(d(2025, 1, 1), Weekday::Monday);
    state.set_mode(PickMode::Week);
    assert_eq!(state.select(), Some((d(2024, 12, 30), d(2025, 1, 6))));
    assert_eq!(week_start(d(2024, 3, 10), Weekday::Sunday), d(2024, 3, 10));
}

#[test]
fn the_arrows_move_across_month_and_year_ends() {
    let mut state = PickerState::new(d(2024, 12, 31), Weekday::Monday);
    state.move_by(1);
    assert_eq!((state.cursor, state.shown), (d(2025, 1, 1), (2025, 1)));
    state.move_by(-1);
    assert_eq!((state.cursor, state.shown), (d(2024, 12, 31), (2024, 12)));
    state.move_by(7);
    assert_eq!((state.cursor, state.shown), (d(2025, 1, 7), (2025, 1)));
    state.move_by(-7 * 5);
    assert_eq!((state.cursor, state.shown), (d(2024, 12, 3), (2024, 12)));
    // Leap day.
    let mut leap = PickerState::new(d(2024, 2, 28), Weekday::Monday);
    leap.move_by(1);
    assert_eq!(leap.cursor, d(2024, 2, 29));
    leap.move_by(1);
    assert_eq!((leap.cursor, leap.shown), (d(2024, 3, 1), (2024, 3)));
}

#[test]
fn the_stepper_keeps_the_day_or_takes_the_months_last() {
    let mut state = PickerState::new(d(2024, 1, 31), Weekday::Monday);
    state.step_month(1);
    assert_eq!((state.cursor, state.shown), (d(2024, 2, 29), (2024, 2)));
    state.step_month(-2);
    assert_eq!((state.cursor, state.shown), (d(2023, 12, 29), (2023, 12)));
    state.step_month(13);
    assert_eq!((state.cursor, state.shown), (d(2025, 1, 29), (2025, 1)));
    state.step_month(1);
    assert_eq!(state.cursor, d(2025, 2, 28));
}

#[test]
fn shift_extends_a_range_both_ways_from_the_anchor() {
    let mut state = PickerState::new(d(2024, 3, 13), Weekday::Monday);
    state.extend_by(1);
    assert_eq!(state.mode, PickMode::Range);
    assert_eq!(state.anchor, Some(d(2024, 3, 13)));
    assert_eq!(state.range(), Some((d(2024, 3, 13), d(2024, 3, 15))));
    state.extend_by(7);
    assert_eq!(state.range(), Some((d(2024, 3, 13), d(2024, 3, 22))));
    // Back past the anchor: the range flips and still holds the anchor.
    state.extend_by(-14);
    assert_eq!(state.cursor, d(2024, 3, 7));
    assert_eq!(state.range(), Some((d(2024, 3, 7), d(2024, 3, 14))));
    // Enter sets the range from the anchor to the cursor.
    assert_eq!(state.select(), Some((d(2024, 3, 7), d(2024, 3, 14))));
    assert_eq!(state.anchor, None);
    // Across a month end, the month shown follows.
    state.extend_by(-7);
    assert_eq!(state.shown, (2024, 2));
    assert_eq!(state.range(), Some((d(2024, 2, 29), d(2024, 3, 8))));
}

#[test]
fn a_click_moves_and_selects() {
    let mut state = PickerState::new(d(2024, 3, 13), Weekday::Monday);
    assert_eq!(
        state.click(d(2024, 4, 2)),
        Some((d(2024, 4, 2), d(2024, 4, 3)))
    );
    assert_eq!(state.shown, (2024, 4));
    state.set_mode(PickMode::Range);
    assert_eq!(state.click(d(2024, 4, 9)), None);
    assert_eq!(
        state.click(d(2024, 4, 5)),
        Some((d(2024, 4, 5), d(2024, 4, 10)))
    );
}

#[test]
fn a_shared_range_is_shown_with_the_mode_that_makes_it() {
    let first = Weekday::Monday;
    assert_eq!(
        mode_of((d(2024, 3, 1), d(2024, 3, 2)), first),
        PickMode::Day
    );
    assert_eq!(
        mode_of((d(2024, 3, 11), d(2024, 3, 18)), first),
        PickMode::Week
    );
    assert_eq!(
        mode_of((d(2024, 3, 10), d(2024, 3, 17)), first),
        PickMode::Range
    );
    assert_eq!(
        mode_of((d(2024, 2, 1), d(2024, 3, 1)), first),
        PickMode::Month
    );
    assert_eq!(
        mode_of((d(2024, 2, 1), d(2024, 3, 5)), first),
        PickMode::Range
    );

    let range = date_range("on", &PropertyKind::Date, (d(2024, 2, 1), d(2024, 3, 1)));
    let mut state = PickerState::new(d(2020, 1, 1), first);
    assert!(state.from_range(&range, "on"));
    assert_eq!(state.mode, PickMode::Month);
    assert_eq!(state.range(), Some((d(2024, 2, 1), d(2024, 3, 1))));
    assert_eq!((state.cursor, state.shown), (d(2024, 2, 1), (2024, 2)));
    // A range on another property is not shown.
    let mut other = PickerState::new(d(2020, 1, 1), first);
    assert!(!other.from_range(&range, "startsAt"));
    assert_eq!(other.range(), None);
}

#[test]
fn heatmap_reveal_uses_the_active_day_and_the_local_week_start() {
    let (dec, jan) = (d(2023, 12, 31), d(2024, 1, 6));
    for (first, mode) in [
        (Weekday::Sunday, PickMode::Week),
        (Weekday::Monday, PickMode::Range),
    ] {
        let mut state = PickerState::new(d(2023, 10, 8), first);
        for (start, active) in [(dec, jan), (jan, dec)] {
            state.extend_by(1);
            state.reveal(span(start, active), active);
            assert_eq!(state.anchor, None);
            assert_eq!(state.range(), Some((dec, d(2024, 1, 7))));
            assert_eq!(state.mode, mode);
            assert_eq!(state.cursor, active);
            assert_eq!(state.shown, (active.year as i32, active.month));
        }
    }
}

#[test]
fn the_range_set_follows_the_properties_kind() {
    let chosen = (d(2024, 3, 1), d(2024, 3, 8));
    let date = date_range("on", &PropertyKind::Date, chosen);
    assert_eq!(date.property(), "on");
    assert_eq!(
        (date.from(), date.to()),
        (Value::Date(d(2024, 3, 1)), Value::Date(d(2024, 3, 8)))
    );
    let midnight = LocalTime {
        hour: 0,
        minute: 0,
        second: 0,
        nanosecond: 0,
    };
    let local = date_range("at", &LOCAL, chosen);
    assert_eq!(
        local.to(),
        Value::LocalDateTime(LocalDateTime {
            date: d(2024, 3, 8),
            time: midnight
        })
    );
    let zoned = date_range("startsAt", &ZONED, chosen);
    assert_eq!(zoned.from(), Value::Date(chosen.0));
    assert_eq!(zoned.to(), Value::Date(chosen.1));
    assert!(matches!(
        zoned.bounds,
        crate::explore::dates::DateBounds::ZonedDays(..)
    ));
    // The same as the Time lens's own rule for those days.
    assert_eq!(
        zoned,
        day_range("startsAt", d(2024, 3, 1), d(2024, 3, 7), &ZONED)
    );
    // And it reads back as the same days.
    for range in [&date, &local, &zoned] {
        assert_eq!(chosen_of(range, range.property()), Some(chosen));
    }
}

#[test]
fn ranges_in_words() {
    assert_eq!(
        range_words((d(2024, 3, 1), d(2024, 3, 2))),
        "Fri 1 Mar 2024"
    );
    assert_eq!(range_words((d(2024, 3, 1), d(2024, 4, 1))), "March 2024");
    assert_eq!(
        range_words((d(2024, 3, 4), d(2024, 3, 11))),
        "4 – 10 Mar 2024"
    );
    assert_eq!(
        range_words((d(2024, 2, 26), d(2024, 3, 4))),
        "26 Feb – 3 Mar 2024"
    );
    assert_eq!(
        range_words((d(2024, 12, 30), d(2025, 1, 6))),
        "30 Dec 2024 – 5 Jan 2025"
    );
    assert_eq!(month_title(2024, 2), "February 2024");
    assert_eq!(
        crate::explore::time::weekday_order(Weekday::Sunday).map(weekday_initials),
        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
    );
}

#[test]
fn the_count_under_the_grid_sums_the_shaded_days() {
    let year = counts(
        2024,
        &[
            (d(2024, 3, 1), 2),
            (d(2024, 3, 7), 3),
            (d(2024, 3, 8), 5),
            (d(2024, 4, 1), 7),
        ],
    );
    assert_eq!(range_count(&year, (d(2024, 3, 1), d(2024, 3, 8))), 5);
    assert_eq!(range_count(&year, (d(2024, 3, 1), d(2024, 4, 1))), 10);
    assert_eq!(range_count(&year, (d(2024, 3, 2), d(2024, 3, 3))), 0);
}

#[test]
fn the_summary_statement_counts_by_a_property_with_every_value_a_parameter() {
    let mut filter = Filter::label("Event");
    filter.dates = Some(date_range(
        "on",
        &PropertyKind::Date,
        (d(2020, 1, 1), d(2020, 1, 2)),
    ));
    let range = date_range("on", &PropertyKind::Date, (d(2024, 3, 1), d(2024, 3, 8)));
    let compiled = summary_statement(&filter, &range, "title", SUMMARY_TOP).unwrap();
    let expected = {
        let mut f = Filter::label("Event");
        f.dates = Some(range.clone());
        compile(
            &f,
            &Output::CountsByProperty {
                property: "title".into(),
                limit: SUMMARY_TOP,
            },
        )
        .unwrap()
    };
    assert_eq!(compiled, expected);
    assert!(compiled.statement.contains("LIMIT $limit"));
    for text in ["2024", "title", "2020"] {
        assert!(
            !compiled.statement.contains(text),
            "{text} is in the statement: {}",
            compiled.statement
        );
    }
    let values: Vec<&Value> = compiled.params.values().collect();
    assert!(values.contains(&&Value::Date(d(2024, 3, 1))));
    assert!(values.contains(&&Value::Date(d(2024, 3, 8))));
    assert!(values.contains(&&Value::String("title".into())));
    assert!(!values.contains(&&Value::Date(d(2020, 1, 1))));
    assert!(summary_statement(&filter, &range, "", SUMMARY_TOP).is_err());
}

#[test]
fn the_summary_groups_by_a_caption_first_and_skips_dates_vectors_and_long_text() {
    let names: Vec<String> = ["code", "embedding", "on", "summary", "title", "url", "name"]
        .map(String::from)
        .to_vec();
    let property = |name: &str, kind: PropertyKind| PropertyType {
        owner: Owner::Label("Event".into()),
        property: name.into(),
        kind,
        sampled: 1,
        present: 1,
        share: 1.,
        category_coverage: 0.,
        date_range: None,
    };
    let profile = TypeProfile {
        properties: vec![
            property("summary", PropertyKind::LongText),
            property(
                "embedding",
                PropertyKind::Vector {
                    storage: crate::vectors::VectorStorage::List,
                    dimension: Some(8),
                },
            ),
            property("on", PropertyKind::Date),
        ],
        ..TypeProfile::default()
    };
    assert_eq!(
        summary_properties(&names, Some(&profile), "Event", "on"),
        ["name", "title", "code", "url"]
    );
    // Without a profile only the date property is left out.
    assert_eq!(
        summary_properties(&names, None, "Event", "on"),
        ["name", "title", "code", "embedding", "summary", "url"]
    );
}

#[test]
fn summary_rows_keep_each_value_and_its_count() {
    let rows = vec![
        vec![Value::String("a".into()), Value::Integer(3)],
        vec![Value::Null, Value::Integer(1)],
        vec![Value::String("bad".into())],
        vec![Value::String("neg".into()), Value::Integer(-1)],
    ];
    assert_eq!(
        summary_rows(&rows),
        [(Value::String("a".into()), 3), (Value::Null, 1)]
    );
}

#[test]
fn today_is_a_real_day() {
    let day = today();
    assert!(to_naive(day).is_some());
    assert!(day.year >= 2024);
}
