use super::*;
use crate::explore::profile::PropertyType;
use crate::result::{Date, Value};

fn d(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

fn row(day: Date, count: i64) -> Vec<Value> {
    vec![Value::Date(day), Value::Integer(count)]
}

fn counts(year: i32, days: &[(Date, u64)]) -> DayCounts {
    DayCounts {
        year,
        by_day: days.iter().copied().collect(),
    }
}

fn prop(label: &str, property: &str, kind: PropertyKind) -> TimeProperty {
    TimeProperty {
        label: label.into(),
        property: property.into(),
        kind,
    }
}

const ZONED: PropertyKind = PropertyKind::DateTime { zoned: true };
const LOCAL: PropertyKind = PropertyKind::DateTime { zoned: false };

/// 1 January of each year, and the weekday it falls on.
const STARTS: [(i32, Weekday); 7] = [
    (2024, Weekday::Monday),
    (2019, Weekday::Tuesday),
    (2025, Weekday::Wednesday),
    (2026, Weekday::Thursday),
    (2021, Weekday::Friday),
    (2022, Weekday::Saturday),
    (2023, Weekday::Sunday),
];

#[test]
fn grains_have_words_and_titles() {
    for grain in TimeGrain::ALL {
        assert_eq!(TimeGrain::from_word(grain.word()), Some(grain));
        assert_eq!(TimeGrain::ALL[grain.index()], grain);
    }
    assert_eq!(TimeGrain::from_word(" MONTH "), Some(TimeGrain::Month));
    assert_eq!(TimeGrain::from_word("fortnight"), None);
    assert_eq!(TimeGrain::default(), TimeGrain::Day);
}

#[test]
fn apple_weekday_numbers_start_on_sunday() {
    assert_eq!(Weekday::from_sunday_one(1), Some(Weekday::Sunday));
    assert_eq!(Weekday::from_sunday_one(2), Some(Weekday::Monday));
    assert_eq!(Weekday::from_sunday_one(7), Some(Weekday::Saturday));
    assert_eq!(Weekday::from_sunday_one(0), None);
    assert_eq!(Weekday::from_sunday_one(8), None);
}

/// Acceptance 3 in the core: the row order follows the week start.
#[test]
fn the_row_order_follows_the_first_weekday() {
    let short = |first| weekday_order(first).map(Weekday::short);
    assert_eq!(
        short(Weekday::Monday),
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    );
    assert_eq!(
        short(Weekday::Sunday),
        ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
    );
    assert_eq!(
        short(Weekday::Saturday),
        ["Sat", "Sun", "Mon", "Tue", "Wed", "Thu", "Fri"]
    );
    // 1 January 2024 is a Monday: row 0 with a Monday start, row 1 with a
    // Sunday start, row 2 with a Saturday start.
    let days = counts(2024, &[(d(2024, 1, 1), 1)]);
    for (first, row) in [
        (Weekday::Monday, 0),
        (Weekday::Sunday, 1),
        (Weekday::Saturday, 2),
    ] {
        let cells = heatmap(&days, first);
        assert_eq!(cells[0].date, d(2024, 1, 1));
        assert_eq!(cells[0].row, row, "{first:?}");
        assert_eq!(cells[0].column, 0);
    }
}

#[test]
fn weeks_regroup_for_monday_sunday_and_saturday_starts() {
    // Sat 6, Sun 7 and Mon 8 January 2024.
    let days = counts(
        2024,
        &[(d(2024, 1, 6), 1), (d(2024, 1, 7), 2), (d(2024, 1, 8), 4)],
    );
    let monday = weeks(&days, Weekday::Monday);
    assert_eq!(monday[0], (d(2024, 1, 1), 3));
    assert_eq!(monday[1], (d(2024, 1, 8), 4));
    assert_eq!(monday.len(), 53);
    let sunday = weeks(&days, Weekday::Sunday);
    assert_eq!(sunday[0], (d(2023, 12, 31), 1));
    assert_eq!(sunday[1], (d(2024, 1, 7), 6));
    let saturday = weeks(&days, Weekday::Saturday);
    assert_eq!(saturday[0], (d(2023, 12, 30), 0));
    assert_eq!(saturday[1], (d(2024, 1, 6), 7));
    // Every week is listed and every day of the year counted once.
    for first in Weekday::ALL {
        let w = weeks(&days, first);
        assert_eq!(w.iter().map(|(_, c)| c).sum::<u64>(), 7, "{first:?}");
        assert!((53..=54).contains(&w.len()), "{first:?}");
        for pair in w.windows(2) {
            assert_eq!(add_days(pair[0].0, 7), pair[1].0);
        }
    }
}

#[test]
fn weeks_leave_out_days_of_other_years() {
    // A day in the year before is not in this year's counts at all.
    let days = counts(2024, &[(d(2024, 12, 31), 5)]);
    let w = weeks(&days, Weekday::Monday);
    assert_eq!(w.last(), Some(&(d(2024, 12, 30), 5)));
}

#[test]
fn months_add_up_each_month() {
    let days = counts(
        2024,
        &[
            (d(2024, 1, 3), 2),
            (d(2024, 1, 30), 1),
            (d(2024, 12, 31), 4),
        ],
    );
    let m = months(&days);
    assert_eq!(m[0], 3);
    assert_eq!(m[11], 4);
    assert_eq!(m.iter().sum::<u64>(), 7);
}

#[test]
fn the_heatmap_has_a_cell_per_day_in_weekday_rows() {
    for (year, jan1) in STARTS {
        for first in Weekday::ALL {
            let cells = heatmap(
                &DayCounts {
                    year,
                    by_day: BTreeMap::new(),
                },
                first,
            );
            let leap = NaiveDate::from_ymd_opt(year, 12, 31).unwrap().ordinal() == 366;
            assert_eq!(cells.len(), if leap { 366 } else { 365 });
            let order = weekday_order(first);
            assert_eq!(order[usize::from(cells[0].row)], jan1, "{year} {first:?}");
            assert_eq!(cells[0].column, 0);
            let columns = heatmap_columns(year, first);
            assert_eq!(cells.last().unwrap().column + 1, columns);
            assert!((53..=54).contains(&columns), "{year} {first:?}");
            for (i, pair) in cells.windows(2).enumerate() {
                let (a, b) = (pair[0], pair[1]);
                let at = |c: HeatCell| u32::from(c.column) * 7 + u32::from(c.row);
                assert_eq!(at(b), at(a) + 1, "{year} {first:?} day {i}");
                assert_eq!(b.date, add_days(a.date, 1));
            }
            // Each row holds one weekday.
            for cell in &cells {
                let weekday = Weekday::of(to_naive(cell.date).unwrap());
                assert_eq!(order[usize::from(cell.row)], weekday);
                assert_eq!(cell.band, None);
            }
            // Each month starts in the column of its first day.
            let starts = month_columns(year, first);
            for (m, column) in starts.iter().enumerate() {
                let first_day = cells
                    .iter()
                    .find(|c| c.date == d(i64::from(year), m as u8 + 1, 1))
                    .unwrap();
                assert_eq!(first_day.column, *column);
            }
        }
    }
}

#[test]
fn a_leap_year_starting_on_sunday_needs_54_columns_with_a_monday_start() {
    // 2012 is a leap year and starts on a Sunday.
    assert_eq!(heatmap_columns(2012, Weekday::Monday), 54);
    assert_eq!(heatmap_columns(2012, Weekday::Sunday), 53);
    let cells = heatmap(
        &counts(2012, &[(d(2012, 2, 29), 2), (d(2012, 12, 31), 8)]),
        Weekday::Monday,
    );
    assert_eq!(cells.len(), 366);
    let leap = cells.iter().find(|c| c.date == d(2012, 2, 29)).unwrap();
    assert_eq!(leap.count, 2);
    assert_eq!(leap.band, Some(0));
    let last = cells.last().unwrap();
    assert_eq!((last.row, last.column, last.band), (0, 53, Some(3)));
}

#[test]
fn bands_split_the_busiest_count_in_four() {
    assert_eq!(bands(8), [2, 4, 6, 8]);
    assert_eq!(bands(45), [11, 22, 33, 45]);
    assert_eq!(bands(1), [0, 0, 0, 1]);
    assert_eq!(bands(0), [0, 0, 0, 0]);
    assert_eq!(band(0, 8), None);
    assert_eq!(band(3, 0), None);
    assert_eq!(band(1, 8), Some(0));
    assert_eq!(band(2, 8), Some(0));
    assert_eq!(band(3, 8), Some(1));
    assert_eq!(band(6, 8), Some(2));
    assert_eq!(band(7, 8), Some(3));
    assert_eq!(band(8, 8), Some(3));
    // The busiest day is always in the strongest band.
    for max in 1..200 {
        assert_eq!(band(max, max), Some(3));
        if max >= 4 {
            assert_eq!(band(1, max), Some(0));
        }
        // A count is in the band whose highest count is the first at or above it.
        let tops = bands(max);
        for count in 1..=max {
            let b = band(count, max).unwrap() as usize;
            assert!(count <= tops[b], "{count} of {max}");
            if b > 0 {
                assert!(count > tops[b - 1], "{count} of {max}");
            }
        }
    }
}

#[test]
fn the_busiest_day_is_the_earliest_of_the_most() {
    assert_eq!(busiest(&counts(2024, &[])), None);
    let days = counts(
        2024,
        &[(d(2024, 3, 1), 4), (d(2024, 2, 1), 4), (d(2024, 1, 1), 1)],
    );
    assert_eq!(busiest(&days), Some((d(2024, 2, 1), 4)));
    assert_eq!(busiest_words(&days), "Busiest day: Thu 1 Feb 2024, 4 nodes");
    assert_eq!(busiest_words(&counts(2023, &[])), "No nodes in 2023");
    assert_eq!(days.total(), 9);
}

#[test]
fn words_for_days_and_counts() {
    assert_eq!(day_words(d(2024, 3, 1)), "Fri 1 Mar 2024");
    assert_eq!(count_words(1), "1 node");
    assert_eq!(count_words(1204), "1,204 nodes");
    let cell = HeatCell {
        date: d(2024, 3, 1),
        row: 4,
        column: 8,
        count: 0,
        band: None,
    };
    assert_eq!(cell_words(&cell), "Fri 1 Mar 2024 · 0 nodes");
}

#[test]
fn day_counts_drop_the_days_a_widened_range_brings_in() {
    let rows = vec![
        row(d(2023, 12, 31), 3),
        row(d(2024, 1, 1), 1),
        row(d(2024, 12, 31), 2),
        row(d(2025, 1, 1), 7),
        vec![Value::Null, Value::Integer(1)],
    ];
    let days = day_counts(2024, &rows);
    assert_eq!(days.year, 2024);
    assert_eq!(
        days.by_day.into_iter().collect::<Vec<_>>(),
        [(d(2024, 1, 1), 1), (d(2024, 12, 31), 2)]
    );
}

#[test]
fn year_counts_and_bars_fill_the_empty_years() {
    let rows = vec![row(d(2025, 1, 1), 12), row(d(2021, 1, 1), 8)];
    let years = year_counts(&rows);
    assert_eq!(years, [(2021, 8), (2025, 12)]);
    assert_eq!(
        year_bars(&years),
        [(2021, 8), (2022, 0), (2023, 0), (2024, 0), (2025, 12)]
    );
    assert!(year_bars(&[]).is_empty());
    // A span wider than the limit is not filled.
    let wide = [(1, 1), (2025, 1)];
    assert_eq!(year_bars(&wide), wide);
}

fn param<'a>(compiled: &'a CompiledFilter, name: &str) -> &'a Value {
    compiled
        .params
        .get(name)
        .unwrap_or_else(|| panic!("no ${name}"))
}

fn utc(date: Date) -> Value {
    Value::DateTime(DateTime {
        date,
        time: MIDNIGHT,
        offset_seconds: 0,
        zone: None,
    })
}

fn local(date: Date) -> Value {
    Value::LocalDateTime(LocalDateTime {
        date,
        time: MIDNIGHT,
    })
}

#[test]
fn the_year_statement_takes_the_year_in_the_propertys_own_kind() {
    let mut filter = Filter::label("Event");
    // The shared date range is replaced by the year.
    filter.dates = Some(day_range(
        "on",
        d(2024, 3, 1),
        d(2024, 3, 1),
        &PropertyKind::Date,
    ));
    let cases = [
        (
            "on",
            PropertyKind::Date,
            Value::Date(d(2024, 1, 1)),
            Value::Date(d(2025, 1, 1)),
        ),
        ("seen", LOCAL, local(d(2024, 1, 1)), local(d(2025, 1, 1))),
        ("startsAt", ZONED, utc(d(2023, 12, 31)), utc(d(2025, 1, 2))),
    ];
    for (property, kind, from, to) in cases {
        let compiled = year_statement(&filter, property, &kind, 2024).unwrap();
        assert_eq!(param(&compiled, "from"), &from, "{property}");
        assert_eq!(param(&compiled, "to"), &to, "{property}");
        assert_eq!(
            param(&compiled, "dateProperty"),
            &Value::String(property.into())
        );
        assert_eq!(
            param(&compiled, "grainProperty"),
            &Value::String(property.into())
        );
        assert_eq!(param(&compiled, "grain"), &Value::String("day".into()));
        assert_eq!(param(&compiled, "limit"), &Value::Integer(DAY_LIMIT as i64));
        assert!(
            compiled
                .statement
                .contains("date.truncate($grain, n[$grainProperty])")
        );
        assert!(compiled.statement.ends_with("LIMIT $limit"));
        no_values_in(&compiled.statement);
    }
}

#[test]
fn the_years_statement_leaves_the_date_range_out() {
    let mut filter = Filter::label("Event");
    filter.dates = Some(day_range(
        "on",
        d(2024, 3, 1),
        d(2024, 3, 9),
        &PropertyKind::Date,
    ));
    let compiled = years_statement(&filter, "on").unwrap();
    assert!(!compiled.params.contains_key("from"));
    assert!(!compiled.statement.contains("$from"));
    assert_eq!(param(&compiled, "grain"), &Value::String("year".into()));
    assert_eq!(
        param(&compiled, "limit"),
        &Value::Integer(YEAR_LIMIT as i64)
    );
    no_values_in(&compiled.statement);
}

/// The statements carry no value: no date, year, property name or limit is
/// written into the text.
fn no_values_in(statement: &str) {
    for value in [
        "2023", "2024", "2025", "'on'", "startsAt", "seen", "370", "500", "'day'", "'year'",
    ] {
        assert!(!statement.contains(value), "{value} in {statement}");
    }
}

#[test]
fn a_click_or_a_drag_sets_a_half_open_range() {
    let one = day_range("on", d(2024, 3, 1), d(2024, 3, 1), &PropertyKind::Date);
    assert_eq!(one.from, Value::Date(d(2024, 3, 1)));
    assert_eq!(one.to, Value::Date(d(2024, 3, 2)));
    // Dragged backwards, across a month and a leap day.
    let drag = day_range("on", d(2024, 3, 1), d(2024, 2, 28), &PropertyKind::Date);
    assert_eq!(drag.from, Value::Date(d(2024, 2, 28)));
    assert_eq!(drag.to, Value::Date(d(2024, 3, 2)));
    let year_end = day_range("startsAt", d(2024, 12, 31), d(2024, 12, 31), &ZONED);
    assert_eq!(year_end.from, utc(d(2024, 12, 31)));
    assert_eq!(year_end.to, utc(d(2025, 1, 1)));
    let local_day = day_range("seen", d(2024, 3, 1), d(2024, 3, 1), &LOCAL);
    assert_eq!(local_day.to, local(d(2024, 3, 2)));
    // Each compiles as a shared range.
    for range in [one, drag, year_end, local_day] {
        let mut filter = Filter::label("Event");
        filter.dates = Some(range);
        assert!(compile(&filter, &Output::Nodes { limit: 10 }).is_ok());
    }
}

#[test]
fn the_selected_days_come_back_from_the_range() {
    for kind in [PropertyKind::Date, LOCAL, ZONED] {
        let range = day_range("on", d(2024, 3, 1), d(2024, 3, 5), &kind);
        assert_eq!(
            selected_days(&range, "on"),
            Some((d(2024, 3, 1), d(2024, 3, 5))),
            "{kind:?}"
        );
        assert_eq!(selected_days(&range, "other"), None);
    }
    // A range that ends during a day covers that day.
    let range = DateRange {
        property: "seen".into(),
        from: local(d(2024, 3, 1)),
        to: Value::LocalDateTime(LocalDateTime {
            date: d(2024, 3, 2),
            time: LocalTime {
                hour: 12,
                ..MIDNIGHT
            },
        }),
    };
    assert_eq!(
        selected_days(&range, "seen"),
        Some((d(2024, 3, 1), d(2024, 3, 2)))
    );
}

#[test]
fn the_picker_lists_the_labels_date_properties_first() {
    let entry = |owner: Owner, property: &str, kind: PropertyKind| PropertyType {
        owner,
        property: property.into(),
        kind,
        sampled: 1,
        present: 1,
        share: 1.0,
        date_range: None,
    };
    let profile = TypeProfile {
        properties: vec![
            entry(
                Owner::Label("Article".into()),
                "published",
                PropertyKind::Date,
            ),
            entry(Owner::Label("Article".into()), "title", PropertyKind::Plain),
            entry(Owner::Label("Event".into()), "on", PropertyKind::Date),
            entry(Owner::Label("Event".into()), "startsAt", ZONED),
            entry(
                Owner::RelationshipType("RANKED".into()),
                "at",
                PropertyKind::Date,
            ),
        ],
        document: None,
    };
    let names = |label| {
        time_properties(&profile, label)
            .iter()
            .map(TimeProperty::name)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(None),
        ["Article.published", "Event.on", "Event.startsAt"]
    );
    assert_eq!(
        names(Some("Event")),
        ["Event.on", "Event.startsAt", "Article.published"]
    );
    assert_eq!(
        time_properties(&profile, Some("Event"))[1].kind_words(),
        "ZONED DATETIME"
    );
}

#[test]
fn the_lens_filter_drops_the_date_range_and_keeps_the_rest() {
    let p = prop("Event", "on", PropertyKind::Date);
    let mut frame = Filter::label("Event");
    frame.dates = Some(day_range(
        "on",
        d(2024, 3, 1),
        d(2024, 3, 1),
        &PropertyKind::Date,
    ));
    frame.text = Some(crate::explore::filter::TextMatch {
        text: "x".into(),
        property: Some("title".into()),
        index: None,
    });
    let filter = lens_filter(Some(&frame), &p);
    assert_eq!(filter.dates, None);
    assert!(filter.text.is_some());
    // Another label's filter does not apply.
    assert_eq!(
        lens_filter(Some(&Filter::label("Place")), &p),
        Filter::label("Event")
    );
    assert_eq!(lens_filter(None, &p), Filter::label("Event"));
}

fn basis(seconds: u64, filter: Filter) -> Basis {
    Basis {
        snapshot: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds),
        filter,
    }
}

#[test]
fn the_state_asks_for_years_then_days_and_caches_them() {
    let on = prop("Event", "on", PropertyKind::Date);
    let mut state = TimeLensState::new();
    assert_eq!(state.next_ask(), None);
    assert!(state.rebase(basis(1, Filter::label("Event"))));
    state.set_property(on.clone());
    let years = Ask::Years {
        property: on.clone(),
    };
    assert_eq!(state.next_ask(), Some(years.clone()));
    state.store(&years, &[row(d(2024, 1, 1), 8), row(d(2025, 1, 1), 12)]);
    // The latest year with data shows first.
    assert_eq!(state.year_shown(), Some(2025));
    let days = Ask::Days {
        property: on.clone(),
        year: 2025,
    };
    assert_eq!(state.next_ask(), Some(days.clone()));
    state.store(&days, &[row(d(2025, 3, 4), 1)]);
    // Then the months of the whole range.
    let months = Ask::Months {
        property: on.clone(),
    };
    assert_eq!(state.next_ask(), Some(months.clone()));
    state.store(&months, &[row(d(2024, 5, 1), 8), row(d(2025, 3, 1), 12)]);
    assert_eq!(state.next_ask(), None);
    assert_eq!(state.days().unwrap().total(), 1);
    assert_eq!(state.months().unwrap().len(), 2);

    // The stepper moves a year at a time within the years with data.
    assert_eq!(state.next_year(), None);
    assert_eq!(state.previous_year(), Some(2024));
    state.year = Some(2024);
    assert_eq!(state.previous_year(), None);
    assert_eq!(
        state.next_ask(),
        Some(Ask::Days {
            property: on.clone(),
            year: 2024
        })
    );
    // The Year grain needs no days.
    state.grain = TimeGrain::Year;
    assert_eq!(state.next_ask(), None);
    state.grain = TimeGrain::Day;

    // The same basis keeps the counts; another snapshot or filter drops them.
    assert!(!state.rebase(basis(1, Filter::label("Event"))));
    state.year = Some(2025);
    assert!(state.days().is_some());
    assert!(state.rebase(basis(2, Filter::label("Event"))));
    assert!(state.years().is_none());
    assert!(state.days().is_none());
    assert!(state.months().is_none());
    assert_eq!(state.next_ask(), Some(years.clone()));
}

#[test]
fn a_failed_count_is_not_asked_again_until_the_basis_changes() {
    let on = prop("Event", "on", PropertyKind::Date);
    let mut state = TimeLensState::new();
    state.rebase(basis(1, Filter::label("Event")));
    state.set_property(on.clone());
    let ask = state.next_ask().unwrap();
    state.fail(ask, "timed out");
    assert_eq!(state.next_ask(), None);
    assert_eq!(state.failure(), Some("timed out"));
    state.rebase(basis(1, Filter::label("Place")));
    assert_eq!(state.failure(), None);
    assert!(state.next_ask().is_some());
}

#[test]
fn another_property_starts_from_its_latest_year() {
    let mut state = TimeLensState::new();
    state.set_property(prop("Event", "on", PropertyKind::Date));
    state.year = Some(2024);
    state.set_property(prop("Event", "on", PropertyKind::Date));
    assert_eq!(state.year, Some(2024));
    state.set_property(prop("Event", "startsAt", ZONED));
    assert_eq!(state.year, None);
}

#[test]
fn ask_statements_match_the_functions() {
    let filter = Filter::label("Event");
    let on = prop("Event", "on", PropertyKind::Date);
    assert_eq!(
        Ask::Years {
            property: on.clone()
        }
        .statement(&filter),
        years_statement(&filter, "on")
    );
    assert_eq!(
        Ask::Days {
            property: on,
            year: 2024
        }
        .statement(&filter),
        year_statement(&filter, "on", &PropertyKind::Date, 2024)
    );
}

#[test]
fn month_names_and_moving_days() {
    assert_eq!(month_name(1), "Jan");
    assert_eq!(month_name(12), "Dec");
    assert_eq!(month_name(0), "");
    assert_eq!(add_days(d(2024, 2, 28), 1), d(2024, 2, 29));
    assert_eq!(add_days(d(2024, 3, 1), -1), d(2024, 2, 29));
    assert_eq!(add_days(d(2023, 12, 31), 1), d(2024, 1, 1));
}

fn m(year: i32, month: u8, count: u64) -> MonthCount {
    MonthCount { year, month, count }
}

/// Monthly counts from January of `year`, one per value.
fn run(year: i32, counts: &[u64]) -> Vec<MonthCount> {
    counts
        .iter()
        .enumerate()
        .map(|(i, c)| m(year + (i / 12) as i32, (i % 12) as u8 + 1, *c))
        .collect()
}

#[test]
fn the_months_statement_counts_by_month_without_the_date_range() {
    let mut filter = Filter::label("Event");
    filter.dates = Some(day_range(
        "on",
        d(2024, 3, 1),
        d(2024, 3, 9),
        &PropertyKind::Date,
    ));
    let compiled = months_statement(&filter, "on").unwrap();
    assert!(!compiled.params.contains_key("from"));
    assert!(!compiled.statement.contains("$from"));
    assert_eq!(param(&compiled, "grain"), &Value::String("month".into()));
    assert_eq!(
        param(&compiled, "grainProperty"),
        &Value::String("on".into())
    );
    assert_eq!(
        param(&compiled, "limit"),
        &Value::Integer(MONTH_LIMIT as i64)
    );
    assert_eq!(MONTH_LIMIT, 6000);
    assert!(
        compiled
            .statement
            .contains("date.truncate($grain, n[$grainProperty])")
    );
    assert!(compiled.statement.ends_with("LIMIT $limit"));
    no_values_in(&compiled.statement);
    assert!(!compiled.statement.contains("6000"));
    assert!(!compiled.statement.contains("'month'"));
    assert_eq!(
        Ask::Months {
            property: prop("Event", "on", PropertyKind::Date)
        }
        .statement(&filter),
        months_statement(&filter, "on")
    );
}

#[test]
fn month_counts_read_rows_and_all_months_fill_the_empty_ones() {
    let rows = vec![
        row(d(2025, 2, 1), 3),
        row(d(2024, 11, 1), 2),
        vec![Value::Integer(1), Value::Integer(2)],
        row(d(2024, 11, 1), 1),
    ];
    let counts = month_counts(&rows);
    assert_eq!(counts, [m(2024, 11, 3), m(2025, 2, 3)]);
    assert_eq!(
        all_months(&counts),
        [m(2024, 11, 3), m(2024, 12, 0), m(2025, 1, 0), m(2025, 2, 3)]
    );
    assert!(all_months(&[]).is_empty());
    assert_eq!(all_months(&[m(2024, 5, 1)]), [m(2024, 5, 1)]);
    // Over the cap, only the months with data.
    let far = [m(1000, 1, 1), m(1600, 1, 1)];
    assert_eq!(all_months(&far), far);
    // Within the cap, every month.
    let near = [m(1000, 1, 1), m(1499, 12, 1)];
    assert_eq!(all_months(&near).len(), MONTH_LIMIT);
    // The days of a month.
    assert_eq!(m(2024, 2, 0).first_day(), d(2024, 2, 1));
    assert_eq!(m(2024, 2, 0).last_day(), d(2024, 2, 29));
    assert_eq!(m(2024, 12, 0).last_day(), d(2024, 12, 31));
    assert_eq!(m(2024, 12, 0).words(), "Dec 2024");
}

/// Acceptance 1 in the core: the `typed` shape, one event a month from
/// January 2024 to December 2025 with none from July to October 2024, has
/// exactly one gap.
#[test]
fn the_typed_shape_has_one_gap_from_july_to_october_2024() {
    let months: Vec<MonthCount> = run(2024, &[1; 24])
        .into_iter()
        .filter(|m| !(m.year == 2024 && (7..=10).contains(&m.month)))
        .collect();
    assert_eq!(months.len(), 20);
    let found = gaps(&months);
    assert_eq!(
        found,
        [Gap {
            first: (2024, 7),
            last: (2024, 10),
            most: 0,
            total: 0,
            before: 1,
            after: 1,
        }]
    );
    assert_eq!(found[0].months(), 4);
    assert_eq!(
        gap_words(&found[0]),
        "No nodes from Jul to Oct 2024, against 1 a month before and after"
    );
}

#[test]
fn a_thin_run_at_either_end_is_not_a_gap() {
    assert!(gaps(&run(2024, &[1, 10, 10, 10, 10])).is_empty());
    assert!(gaps(&run(2024, &[10, 10, 10, 10, 1])).is_empty());
    assert!(gaps(&run(2024, &[10, 10, 10, 10, 1, 0, 2])).is_empty());
    // Months before the first with data are not in the range at all.
    assert!(gaps(&[m(2024, 1, 10), m(2024, 2, 10), m(2024, 3, 10)]).is_empty());
}

#[test]
fn a_dip_that_is_not_thin_enough_is_not_a_gap() {
    // A quarter of the typical month or more is not thin.
    assert!(gaps(&run(2024, &[40, 40, 40, 10, 40, 40, 40])).is_empty());
    assert!(gaps(&run(2024, &[40, 40, 40, 20, 40, 40, 40])).is_empty());
    // Thin against the whole range but not against its neighbours: the
    // months around it hold less than four times its count.
    let mut counts = vec![100; 6];
    counts.extend([30, 30, 30, 10, 30, 30, 30]);
    counts.extend([100; 6]);
    assert!(gaps(&run(2024, &counts)).is_empty());
}

#[test]
fn a_single_thin_month_with_some_nodes_is_a_gap() {
    let found = gaps(&run(2023, &[40, 40, 40, 3, 40, 38, 36]));
    assert_eq!(
        found,
        [Gap {
            first: (2023, 4),
            last: (2023, 4),
            most: 3,
            total: 3,
            before: 40,
            after: 38,
        }]
    );
    assert_eq!(
        gap_words(&found[0]),
        "Only 3 nodes in Apr 2023, against 40 a month before and 38 after"
    );
    let one = Gap {
        total: 1,
        most: 1,
        ..found[0]
    };
    assert!(gap_words(&one).starts_with("Only 1 node in Apr 2023"));
}

#[test]
fn flat_data_has_no_gap() {
    assert!(gaps(&run(2024, &[5; 24])).is_empty());
    assert!(gaps(&[]).is_empty());
    assert!(gaps(&run(2024, &[0, 0, 0])).is_empty());
}

#[test]
fn gaps_are_longest_first_then_earliest_and_span_years() {
    let mut counts = vec![20; 3];
    counts.push(0); // Apr 2024, one month
    counts.extend([20; 3]);
    counts.extend([0, 0]); // Aug and Sep 2024
    counts.extend([20; 3]);
    counts.push(0); // Jan 2025, one month
    counts.extend([20; 3]);
    counts.extend([0, 0]); // May and Jun 2025
    counts.extend([20; 3]);
    let found = gaps(&run(2024, &counts));
    let spans: Vec<_> = found.iter().map(|g| (g.first, g.last)).collect();
    assert_eq!(
        spans,
        [
            ((2024, 8), (2024, 9)),
            ((2025, 5), (2025, 6)),
            ((2024, 4), (2024, 4)),
            ((2025, 1), (2025, 1)),
        ]
    );
    // A gap across the new year names both years.
    let found = gaps(&run(
        2024,
        &[9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 0, 0, 0, 9, 9, 9],
    ));
    assert_eq!(
        gap_words(&found[0]),
        "No nodes from Nov 2024 to Jan 2025, against 9 a month before and after"
    );
}

#[test]
fn weekday_counts_follow_the_week_start() {
    // 1 January 2024 is a Monday; 7 January a Sunday.
    let days = counts(
        2024,
        &[
            (d(2024, 1, 1), 2),
            (d(2024, 1, 8), 3),
            (d(2024, 1, 7), 5),
            (d(2024, 1, 3), 1),
        ],
    );
    let monday = weekday_counts(&days, Weekday::Monday);
    assert_eq!(
        monday,
        [
            (Weekday::Monday, 5),
            (Weekday::Tuesday, 0),
            (Weekday::Wednesday, 1),
            (Weekday::Thursday, 0),
            (Weekday::Friday, 0),
            (Weekday::Saturday, 0),
            (Weekday::Sunday, 5),
        ]
    );
    let sunday = weekday_counts(&days, Weekday::Sunday);
    assert_eq!(sunday[0], (Weekday::Sunday, 5));
    assert_eq!(sunday[1], (Weekday::Monday, 5));
    assert_eq!(sunday[6], (Weekday::Saturday, 0));
    for order in [monday, sunday] {
        assert_eq!(order.iter().map(|(_, c)| c).sum::<u64>(), days.total());
    }
}
