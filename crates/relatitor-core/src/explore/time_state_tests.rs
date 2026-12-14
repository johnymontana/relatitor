//! Time state transitions, cached counts and failures for one basis.

use super::*;
use crate::explore::frame::ExploreFrame;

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
fn empty_counts_complete_a_request_but_a_failure_stops_the_sequence() {
    let mut state = TimeLensState::new();
    state.set_property(prop("Event", "on", PropertyKind::Date));
    let years = state.next_ask().unwrap();
    state.store(&years, &[]);
    assert_eq!(state.next_ask(), None);
    assert_eq!(state.failure(), None);

    state.store(&years, &[row(d(2024, 1, 1), 1)]);
    let days = state.next_ask().unwrap();
    state.fail(days.clone(), "unavailable");
    assert_eq!(state.next_ask(), None);
    assert_eq!(state.failure(), Some("unavailable"));
    state.store(&days, &[]);
    assert_eq!(state.failure(), None);
    assert!(matches!(state.next_ask(), Some(Ask::Months { .. })));
}

#[test]
fn failed_months_stay_with_the_property_until_the_basis_changes() {
    let on = prop("Event", "on", PropertyKind::Date);
    let mut state = TimeLensState::new();
    state.rebase(basis(1, Filter::label("Event")));
    state.set_property(on.clone());
    let years = state.next_ask().unwrap();
    state.store(&years, &[row(d(2024, 1, 1), 8)]);
    let days = state.next_ask().unwrap();
    state.store(&days, &[row(d(2024, 3, 4), 8)]);
    let months = Ask::Months {
        property: on.clone(),
    };
    assert_eq!(state.next_ask(), Some(months.clone()));
    state.fail(months.clone(), "timed out");

    assert_eq!(state.failure(), None);
    assert_eq!(state.days().unwrap().total(), 8);
    assert_eq!(state.months_failure(), Some("timed out"));
    assert_eq!(state.months(), None);
    assert_eq!(state.next_ask(), None);
    assert_eq!(state.months_ask(), None);

    // Even a second monthly failure cannot displace the first.
    state.set_property(prop("Event", "startsAt", ZONED));
    assert_eq!(state.months_failure(), None);
    state.fail(state.months_ask().unwrap(), "another failure");
    state.set_property(on);
    assert!(!state.rebase(basis(1, Filter::label("Event"))));
    assert_eq!(state.months_failure(), Some("timed out"));
    assert_eq!(state.next_ask(), None);

    assert!(state.rebase(basis(2, Filter::label("Event"))));
    assert_eq!(state.months_failure(), None);
    assert_eq!(state.months_ask(), Some(months.clone()));
    state.store(&years, &[row(d(2024, 1, 1), 8)]);
    state.grain = TimeGrain::Year;
    assert_eq!(state.next_ask(), Some(months));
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
fn brush_paths_remember_the_step_without_the_bounds() {
    use crate::explore::dates::DatePath;
    use crate::explore::path::PathStep;
    let date = prop("Event", "on", ZONED);
    let path = |forward| DatePath {
        step: Some(PathStep {
            rel_type: "AT".into(),
            forward,
            to: "Event".into(),
        }),
        date: date.clone(),
    };
    let mut frame = ExploreFrame::new();
    frame.set_label("Place");
    frame.set_date_path(path(true));
    let basis =
        |frame: &ExploreFrame| frame.time_basis(SystemTime::UNIX_EPOCH, &date, Some("point"));
    let mut cache = TimeLensState::new();
    assert!(cache.rebase(basis(&frame)));
    assert!(frame.select_dates(&date, (d(2024, 1, 1), d(2024, 4, 1))));
    let other = day_range("other", d(2024, 4, 1), d(2024, 4, 2), &ZONED);
    let summary = basis(&frame).summary_statement(&other, "name", 5).unwrap();
    assert_eq!(summary.params["dateProperty"], text("on"));
    assert_eq!(summary.params["from"], other.from());
    assert!(!cache.rebase(basis(&frame)));
    frame.remove_dates();
    assert!(!cache.rebase(basis(&frame)));
    frame.set_date_path(path(false));
    assert!(cache.rebase(basis(&frame)));
}

#[test]
fn a_chart_failure_is_specific_to_its_property_year_and_grain() {
    let on = prop("Event", "on", PropertyKind::Date);
    let mut state = TimeLensState::new();
    state.set_property(on.clone());
    let years = state.next_ask().unwrap();
    state.store(&years, &[row(d(2024, 1, 1), 8), row(d(2025, 1, 1), 5)]);
    state.fail(state.next_ask().unwrap(), "days 2025");
    assert_eq!(state.failure(), Some("days 2025"));
    state.year = Some(2024);
    assert_eq!(state.failure(), None);
    state.fail(state.next_ask().unwrap(), "days 2024");
    state.grain = TimeGrain::Year;
    assert_eq!(state.failure(), None);
    assert_eq!(state.next_ask(), state.months_ask());
    state.grain = TimeGrain::Day;
    assert_eq!(state.failure(), Some("days 2024"));
    state.set_property(prop("Event", "at", ZONED));
    assert_eq!(state.failure(), None);
    state.set_property(on);
    assert_eq!(state.failure(), Some("days 2025"));
    assert!(state.next_ask().is_none());
}

#[test]
fn stale_months_and_failures_are_hidden_before_the_next_read() {
    use crate::explore::dates::DatePath;
    use crate::explore::filter::PropertyEquals;
    let on = prop("Place", "on", PropertyKind::Date);
    let mut frame = ExploreFrame::new();
    frame.set_label("Place");
    frame.set_date_path(DatePath {
        step: None,
        date: on.clone(),
    });
    let snapshot = SystemTime::UNIX_EPOCH;
    let current = frame.time_basis(snapshot, &on, Some("point"));
    let mut state = TimeLensState::new();
    state.set_property(on.clone());
    state.rebase(current.clone());
    let ask = state.months_ask().unwrap();
    state.fail(ask.clone(), "timeout");
    assert_eq!(state.months_for(&current), Some(Err("timeout")));
    let changed_point = frame.time_basis(snapshot, &on, Some("other"));
    let changed_snapshot = frame.time_basis(
        snapshot + std::time::Duration::from_secs(1),
        &on,
        Some("point"),
    );
    frame
        .add_equals(PropertyEquals {
            property: "id".into(),
            value: Value::Integer(1),
        })
        .unwrap();
    let changed_filter = frame.time_basis(snapshot, &on, Some("point"));
    let others = [changed_point, changed_snapshot, changed_filter];
    assert!(others.iter().all(|b| state.months_for(b).is_none()));
    state.store(&ask, &[row(d(2024, 1, 1), 8)]);
    assert_eq!(state.months_for(&current).unwrap().unwrap()[0].count, 8);
    state.fail(ask, "timeout after success");
    assert_eq!(state.months(), None);
    assert_eq!(
        state.months_for(&current),
        Some(Err("timeout after success"))
    );
    assert!(others.iter().all(|b| state.months_for(b).is_none()));
}

#[test]
fn reconcile_prefers_the_path_then_an_eligible_selection_then_a_label_default() {
    let place = Owner::Label("Place".into());
    let profile = TypeProfile {
        properties: vec![
            typed_entry(place.clone(), "year", PropertyKind::YearInteger),
            typed_entry(place.clone(), "opened", PropertyKind::Date),
            typed_entry(place, "at", LOCAL),
            typed_entry(Owner::Label("Event".into()), "on", ZONED),
        ],
        ..Default::default()
    };
    let mut state = TimeLensState::new();
    let label = Some("Place");
    assert!(state.reconcile(None, label, &profile));
    let opened = prop("Place", "opened", PropertyKind::Date);
    assert_eq!(state.property(), Some(&opened));
    state.set_property(prop("Place", "at", LOCAL));
    state.year = Some(2024);
    assert!(!state.reconcile(None, label, &profile));
    assert_eq!(state.year, Some(2024));
    assert!(state.reconcile(Some(opened.clone()), label, &profile));
    assert_eq!(state.property(), Some(&opened));
    assert_eq!(state.year, None);
    let on = prop("Event", "on", ZONED);
    assert!(state.reconcile(Some(on.clone()), label, &profile));
    assert_eq!(state.property(), Some(&on));
    let inferred = prop("Place", "year", PropertyKind::YearInteger);
    state.set_property(inferred);
    assert!(!state.reconcile(None, label, &profile));
    assert_eq!(state.grain, TimeGrain::Year);
    state.year = Some(2024);
    assert!(state.reconcile(None, label, &TypeProfile::default()));
    assert_eq!(state.property(), None);
    assert_eq!(state.year, None);
}

#[test]
fn inferred_days_cover_gap_years_without_another_request() {
    let mut state = TimeLensState::new();
    state.set_property(prop("Record", "noted", TEXT_DATE));
    let ask = state.next_ask().unwrap();
    state.store(
        &ask,
        &[
            value_row(text("2021-05-04"), 2),
            value_row(text("2021-10-01"), 3),
            value_row(text("2023-02-01"), 4),
        ],
    );
    for (year, total) in [(2021, 5), (2022, 0), (2023, 4)] {
        state.year = Some(year);
        assert_eq!(state.days().unwrap().total(), total);
        assert_eq!(state.next_ask(), None);
    }
}

#[test]
fn replacing_an_inferred_read_replaces_every_derived_chart() {
    let mut state = TimeLensState::new();
    state.set_property(prop("Record", "noted", TEXT_DATE));
    let ask = state.next_ask().unwrap();
    state.store(&ask, &[value_row(text("2021-05-04"), 2)]);
    assert_eq!(state.days().unwrap().year, 2021);
    assert_eq!(state.months().unwrap()[0].count, 2);
    state.fail(ask.clone(), "timed out");
    assert_eq!(state.failure(), Some("timed out"));
    assert_eq!(state.next_ask(), None);
    assert_eq!(state.inferred(), None);
    assert_eq!(state.years(), None);
    assert_eq!(state.days(), None);
    assert_eq!(state.months(), None);
    state.store(&ask, &[value_row(text("2024-05-04"), 3)]);
    assert_eq!(state.failure(), None);
    assert_eq!(state.days().unwrap().year, 2024);
    assert_eq!(state.months().unwrap()[0].count, 3);
    state.store(&ask, &[value_row(text("2025-06-07"), 4)]);
    state.year = Some(2024);
    assert_eq!(state.days(), None);
    assert_eq!(state.years().unwrap().as_slice(), [(2025, 4)]);
}

#[test]
fn replacing_one_day_read_keeps_other_years_and_properties() {
    let mut state = TimeLensState::new();
    let on = prop("Event", "on", PropertyKind::Date);
    let at = prop("Event", "at", ZONED);
    for (property, year, count) in [(&on, 2024, 1), (&on, 2025, 2), (&at, 2024, 3)] {
        state.store(
            &Ask::Days {
                property: property.clone(),
                year,
            },
            &[row(d(i64::from(year), 1, 1), count)],
        );
    }
    state.fail(
        Ask::Days {
            property: on.clone(),
            year: 2024,
        },
        "timeout",
    );
    state.set_property(at);
    state.year = Some(2024);
    assert_eq!(state.days().unwrap().total(), 3);
    state.set_property(on);
    state.year = Some(2024);
    assert_eq!(state.days(), None);
    state.year = Some(2025);
    assert_eq!(state.days().unwrap().total(), 2);
}
