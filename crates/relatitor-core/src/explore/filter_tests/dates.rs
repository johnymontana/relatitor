//! Date bounds, traversal, brush counts and time grains.

use super::*;
use crate::explore::PropertyKind;
use crate::explore::dates::{DatePath, TimeProperty};
use crate::result::{DateTime, LocalDateTime, LocalTime};

#[test]
fn a_date_range_is_half_open() {
    let filter = Filter {
        dates: Some(a_range()),
        ..Filter::label("Event")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Event`)\n\
         WHERE n[$dateProperty] >= $from\n  AND n[$dateProperty] < $to\n\
         RETURN n LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("dateProperty", s("on")),
            ("from", date(2024, 1, 1)),
            ("to", date(2025, 1, 1)),
            ("limit", Value::Integer(100)),
        ])
    );
}

#[test]
fn date_ranges_take_local_and_zoned_date_times() {
    let time = LocalTime {
        hour: 9,
        minute: 0,
        second: 0,
        nanosecond: 0,
    };
    let local = |year| LocalDateTime {
        date: day(year, 1, 1),
        time,
    };
    let zoned = |year| DateTime {
        date: day(year, 1, 1),
        time,
        offset_seconds: 3600,
        zone: None,
    };
    for (bounds, from, to) in [
        (
            DateBounds::Local(local(2024), local(2025)),
            Value::LocalDateTime(local(2024)),
            Value::LocalDateTime(local(2025)),
        ),
        (
            DateBounds::Zoned(zoned(2024), zoned(2025)),
            Value::DateTime(zoned(2024)),
            Value::DateTime(zoned(2025)),
        ),
    ] {
        let filter = Filter {
            dates: Some(DateRange::direct("startsAt", bounds)),
            ..Filter::label("Event")
        };
        let compiled = compile(&filter, &nodes()).unwrap();
        assert_eq!(compiled.params["from"], from);
        assert_eq!(compiled.params["to"], to);
        assert!(!compiled.statement.contains("date.truncate"));
    }
}

#[test]
fn a_zoned_day_filter_is_independent_of_the_count_grain() {
    let filter = Filter {
        dates: Some(DateRange::direct(
            "startsAt",
            DateBounds::ZonedDays(day(2024, 1, 1), day(2025, 1, 1)),
        )),
        ..Filter::label("Event")
    };
    let output = Output::CountsByGrain {
        property: "startsAt".into(),
        grain: Grain::Month,
        limit: 12,
    };
    let compiled = compile(&filter, &output).unwrap();
    assert!(compiled.statement.contains(
        "WHERE date.truncate($dateGrain, n[$dateProperty]) >= $from\n  \
         AND date.truncate($dateGrain, n[$dateProperty]) < $to"
    ));
    assert_eq!(compiled.params["dateProperty"], s("startsAt"));
    assert_eq!(compiled.params["dateGrain"], s("day"));
    assert_eq!(compiled.params["grain"], s("month"));
}

#[test]
fn a_related_date_filters_places_but_groups_each_dated_node_once() {
    let mut range = a_range();
    range.target = DateTarget::Related {
        property: "on".into(),
        step: PathStep {
            rel_type: "HELD`IN".into(),
            forward: false,
            to: "Event".into(),
        },
    };
    let filter = Filter {
        dates: Some(range),
        ..Filter::label("Place")
    };
    let by = "name".to_owned();
    for output in [
        nodes(),
        Output::Count,
        Output::CountsByProperty {
            property: by.clone(),
            limit: 5,
        },
    ] {
        let query = compile(&filter, &output).unwrap().statement;
        assert!(query.contains("EXISTS { MATCH (n)<-[:`HELD``IN`]-("));
        assert!(query.contains("d[$dateProperty] >= $from AND d[$dateProperty] < $to }"));
        assert!(!query.contains("WITH DISTINCT d"));
        if matches!(output, Output::CountsByProperty { .. }) {
            assert!(query.contains("WITH n[$groupProperty] AS value"));
        }
    }
    for output in [
        Output::CountsByGrain {
            property: "on".into(),
            grain: Grain::Day,
            limit: 365,
        },
        Output::DateSummary {
            property: by,
            limit: 5,
        },
    ] {
        let query = compile(&filter, &output).unwrap().statement;
        assert!(!query.contains("EXISTS"));
        assert!(query.contains("WITH DISTINCT d"));
        assert!(query.contains("d[$groupProperty]") || query.contains("d[$grainProperty]"));
    }
}

#[test]
fn a_brush_count_resolves_its_source_even_without_an_active_range() {
    let filter = Filter {
        dates: Some(a_range()),
        ..Filter::label("Place")
    };
    let mut read = DateRead {
        path: DatePath {
            step: None,
            date: TimeProperty {
                label: "Place".into(),
                property: "on".into(),
                kind: PropertyKind::Date,
            },
        },
        point: Some("location".into()),
    };
    let direct =
        compile_date_counts(&filter, DateSource::from(&read), Grain::Month, 12, None).unwrap();
    assert!(direct.statement.contains("n[$grainProperty]"));
    assert!(!direct.statement.contains("WITH DISTINCT"));
    read.path.date.label = "Event".into();
    read.path.step = Some(PathStep {
        rel_type: "AT".into(),
        forward: false,
        to: "Event".into(),
    });
    let related =
        compile_date_counts(&filter, DateSource::from(&read), Grain::Month, 12, None).unwrap();
    assert!(
        related
            .statement
            .contains("WITH DISTINCT d\nWITH date.truncate($grain, d[$grainProperty])")
    );
    let summary = date_summary(
        &filter,
        DateSource::from(&read),
        &a_range().bounds,
        "name",
        5,
    )
    .unwrap();
    assert_eq!(summary.params["dateProperty"], s("on"));
    assert!(summary.statement.contains("WITH DISTINCT d"));
    for query in [direct, related] {
        assert_eq!(query.params["placeProperty"], s("location"));
        assert!(query.statement.contains("n[$placeProperty].srid IN $srids"));
        assert!(!query.params.contains_key("from"));
        assert!(!query.statement.contains("EXISTS"));
    }
}

#[test]
fn counts_by_grain_truncate_dates_into_buckets() {
    let output = Output::CountsByGrain {
        property: "on".into(),
        grain: Grain::Month,
        limit: 500,
    };
    let compiled = compile(&Filter::label("Event"), &output).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Event`)\n\
         WITH date.truncate($grain, n[$grainProperty]) AS bucket\n\
         WHERE bucket IS NOT NULL\n\
         RETURN bucket, count(*) AS count\n\
         ORDER BY bucket LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("grain", s("month")),
            ("grainProperty", s("on")),
            ("limit", Value::Integer(500)),
        ])
    );
}

#[test]
fn each_grain_names_its_unit() {
    let units: Vec<_> = [Grain::Day, Grain::Week, Grain::Month, Grain::Year]
        .into_iter()
        .map(Grain::unit)
        .collect();
    assert_eq!(units, ["day", "week", "month", "year"]);
}

#[test]
fn every_filter_combines_with_counts_by_grain() {
    let output = Output::CountsByGrain {
        property: "on".into(),
        grain: Grain::Week,
        limit: 60,
    };
    let compiled = compile(&everything(), &output).unwrap();
    assert_eq!(
        compiled.statement,
        format!(
            "MATCH (n:`Event`)\n{ALL_CONDITIONS}\n\
             WITH date.truncate($grain, n[$grainProperty]) AS bucket\n\
             WHERE bucket IS NOT NULL\n\
             RETURN bucket, count(*) AS count\n\
             ORDER BY bucket LIMIT $limit"
        )
    );
    let mut expected = everything_params();
    expected.extend([
        ("grain", s("week")),
        ("grainProperty", s("on")),
        ("limit", Value::Integer(60)),
    ]);
    assert_eq!(compiled.params, params(&expected));
}
