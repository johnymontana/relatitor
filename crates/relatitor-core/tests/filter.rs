//! Issue #41: compiled filters return the expected rows on the `typed` and
//! `vectors` fixtures, explain as reads and pass safe mode.
//!
//! Every statement runs under `RunOptions::background()`: a timeout and
//! safe mode on, on a snapshot opened with safe mode on. The tests skip with a
//! message when the fixtures have not been built (`scripts/build-fixtures.sh`),
//! unless `RELATITOR_REQUIRE_FIXTURES=1`.
//!
//! The expected counts are worked out from `fixtures/src/typed.cypher`: 20
//! events, monthly from January 2024 to December 2025 without July to October
//! 2024, and eight places, one in each of Lisbon, Nairobi, Tokyo, Sydney,
//! Sao Paulo, Reykjavik, Toronto and Mumbai.

mod support;

use relatitor_core::catalog::Catalog;
use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::filter::{
    AreaFilter, CompiledFilter, DateRange, Filter, Grain, Output, PropertyEquals, TextMatch,
    compile, fulltext_index_for,
};
use relatitor_core::result::{Date, DateTime, LocalTime, QueryKind, ResultSet, Value};
use relatitor_core::session::{Location, RunOptions, Session};

fn open(name: &str) -> Option<Session> {
    let path = support::fixture(name)?;
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&path)).expect("open the fixture");
    assert!(session.safe_mode(), "the snapshot opens with safe mode on");
    Some(session)
}

/// Explains the statement (it must be a read) and runs it in safe mode.
fn run(session: &Session, compiled: &CompiledFilter) -> ResultSet {
    let explained = session
        .explain(compiled.statement.clone(), compiled.params.clone())
        .wait()
        .unwrap_or_else(|e| panic!("explain failed: {e}\n{}", compiled.statement));
    assert_eq!(
        explained.query_kind,
        QueryKind::Read,
        "{}",
        compiled.statement
    );
    let result = session
        .run(
            compiled.statement.clone(),
            compiled.params.clone(),
            RunOptions::background(),
        )
        .wait()
        .unwrap_or_else(|e| panic!("run failed: {e}\n{}", compiled.statement));
    assert_eq!(result.query_kind, QueryKind::Read);
    result
}

fn date(year: i64, month: u8, day: u8) -> Value {
    Value::Date(Date { year, month, day })
}

fn utc(year: i64) -> Value {
    Value::DateTime(DateTime {
        date: Date {
            year,
            month: 1,
            day: 1,
        },
        time: LocalTime {
            hour: 0,
            minute: 0,
            second: 0,
            nanosecond: 0,
        },
        offset_seconds: 0,
        zone: None,
    })
}

fn nodes() -> Output {
    Output::Nodes { limit: 100 }
}

fn names(result: &ResultSet) -> Vec<String> {
    let mut names: Vec<String> = result
        .rows
        .iter()
        .map(|row| match &row[0] {
            Value::Node(node) => match node.properties.get("name") {
                Some(Value::String(name)) => name.clone(),
                other => panic!("no name: {other:?}"),
            },
            other => panic!("not a node: {other:?}"),
        })
        .collect();
    names.sort();
    names
}

fn on_in_2024() -> DateRange {
    DateRange {
        property: "on".into(),
        truncate_to_day: false,
        from: date(2024, 1, 1),
        to: date(2025, 1, 1),
    }
}

fn europe_and_africa() -> AreaFilter {
    AreaFilter::Box {
        property: "location".into(),
        west: -30.0,
        south: -5.0,
        east: 40.0,
        north: 70.0,
    }
}

#[test]
fn a_date_range_keeps_the_events_of_2024() {
    let Some(session) = open("typed") else { return };
    let filter = Filter {
        dates: Some(on_in_2024()),
        ..Filter::label("Event")
    };
    let result = run(&session, &compile(&filter, &nodes()).unwrap());
    // January to June and November and December: no events from July to
    // October 2024.
    assert_eq!(result.rows.len(), 8);

    // The same on the zoned date-time property, with Datetime parameters.
    let filter = Filter {
        dates: Some(DateRange {
            property: "startsAt".into(),
            truncate_to_day: false,
            from: utc(2024),
            to: utc(2025),
        }),
        ..Filter::label("Event")
    };
    let result = run(&session, &compile(&filter, &nodes()).unwrap());
    assert_eq!(result.rows.len(), 8);
}

#[test]
fn a_box_keeps_the_places_inside_it() {
    let Some(session) = open("typed") else { return };
    let filter = Filter {
        area: Some(europe_and_africa()),
        ..Filter::label("Place")
    };
    let result = run(&session, &compile(&filter, &nodes()).unwrap());
    assert_eq!(names(&result), ["Lisbon", "Nairobi", "Reykjavik"]);
}

#[test]
fn a_radius_keeps_the_one_place_near_its_centre() {
    let Some(session) = open("typed") else { return };
    let filter = Filter {
        area: Some(AreaFilter::Radius {
            property: "location".into(),
            longitude: -9.0,
            latitude: 38.7,
            metres: 50_000.0,
        }),
        ..Filter::label("Place")
    };
    let result = run(&session, &compile(&filter, &nodes()).unwrap());
    assert_eq!(names(&result), ["Lisbon"]);
}

#[test]
fn a_polygon_runs_as_its_bounding_box() {
    let Some(session) = open("typed") else { return };
    // A triangle whose box holds Lisbon, Nairobi and Reykjavik.
    let filter = Filter {
        area: Some(AreaFilter::Polygon {
            property: "location".into(),
            ring: vec![(-30.0, -5.0), (40.0, -5.0), (5.0, 70.0)],
        }),
        ..Filter::label("Place")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert!(compiled.second_step.is_some());
    let result = run(&session, &compiled);
    assert_eq!(names(&result), ["Lisbon", "Nairobi", "Reykjavik"]);
}

#[test]
fn counts_by_month_give_twenty_buckets_of_one() {
    let Some(session) = open("typed") else { return };
    for property in ["on", "startsAt"] {
        let output = Output::CountsByGrain {
            property: property.into(),
            grain: Grain::Month,
            limit: 1000,
        };
        let result = run(
            &session,
            &compile(&Filter::label("Event"), &output).unwrap(),
        );
        assert_eq!(result.rows.len(), 20, "{property}");
        let first = &result.rows[0];
        assert_eq!(first[0], date(2024, 1, 1), "{property}");
        let buckets: Vec<_> = result.rows.iter().map(|row| row[0].clone()).collect();
        assert!(!buckets.contains(&date(2024, 7, 1)), "{property}");
        assert!(!buckets.contains(&date(2024, 10, 1)), "{property}");
        assert_eq!(buckets.last(), Some(&date(2025, 12, 1)), "{property}");
        for row in &result.rows {
            assert_eq!(row[1], Value::Integer(1), "{property} {row:?}");
        }
    }
}

#[test]
fn counts_by_year_and_week_and_a_bucket_limit() {
    let Some(session) = open("typed") else { return };
    let by = |grain, limit| Output::CountsByGrain {
        property: "on".into(),
        grain,
        limit,
    };
    let years = run(
        &session,
        &compile(&Filter::label("Event"), &by(Grain::Year, 1000)).unwrap(),
    );
    assert_eq!(
        years.rows,
        [
            vec![date(2024, 1, 1), Value::Integer(8)],
            vec![date(2025, 1, 1), Value::Integer(12)],
        ]
    );
    // An ISO week starts on Monday: 1 January 2024 is a Monday.
    let weeks = run(
        &session,
        &compile(&Filter::label("Event"), &by(Grain::Week, 1000)).unwrap(),
    );
    assert_eq!(weeks.rows.len(), 20);
    assert_eq!(weeks.rows[0][0], date(2024, 1, 1));
    // Days, cut to the first five buckets.
    let days = run(
        &session,
        &compile(&Filter::label("Event"), &by(Grain::Day, 5)).unwrap(),
    );
    assert_eq!(days.rows.len(), 5);
}

#[test]
fn counts_by_property_and_text_contains() {
    let Some(session) = open("typed") else { return };
    let output = Output::CountsByProperty {
        property: "year".into(),
        limit: 10,
    };
    let result = run(
        &session,
        &compile(&Filter::label("Event"), &output).unwrap(),
    );
    assert_eq!(
        result.rows,
        [
            vec![Value::Integer(2025), Value::Integer(12)],
            vec![Value::Integer(2024), Value::Integer(8)],
        ]
    );

    // Ties come in value order.
    let output = Output::CountsByProperty {
        property: "country".into(),
        limit: 3,
    };
    let result = run(
        &session,
        &compile(&Filter::label("Place"), &output).unwrap(),
    );
    assert_eq!(
        result.rows,
        [
            vec![Value::String("Australia".into()), Value::Integer(1)],
            vec![Value::String("Brazil".into()), Value::Integer(1)],
            vec![Value::String("Canada".into()), Value::Integer(1)],
        ]
    );

    // Text, ignoring case: "Event 1." is only in event 1's summary, and every
    // summary is "deliberately long".
    let text = |text: &str| Filter {
        text: Some(TextMatch {
            text: text.into(),
            property: Some("summary".into()),
            index: None,
        }),
        ..Filter::label("Event")
    };
    let result = run(&session, &compile(&text("EVENT 1."), &nodes()).unwrap());
    assert_eq!(result.rows.len(), 1);
    let Value::Node(node) = &result.rows[0][0] else {
        panic!("not a node");
    };
    assert_eq!(node.properties.get("id"), Some(&Value::Integer(1)));
    let output = Output::CountsByProperty {
        property: "year".into(),
        limit: 10,
    };
    let result = run(
        &session,
        &compile(&text("deliberately long"), &output).unwrap(),
    );
    let total: i64 = result
        .rows
        .iter()
        .map(|row| match row[1] {
            Value::Integer(count) => count,
            _ => panic!("not a count"),
        })
        .sum();
    assert_eq!(total, 20);
}

#[test]
fn every_filter_together() {
    let Some(session) = open("typed") else { return };
    let filter = Filter {
        label: "Event".into(),
        date_path: None,
        area: None,
        dates: Some(on_in_2024()),
        text: Some(TextMatch {
            text: "event 1".into(),
            property: Some("summary".into()),
            index: None,
        }),
        equals: Some(PropertyEquals {
            property: "year".into(),
            value: Value::Integer(2024),
        }),
    };
    // Events of 2024 whose summary has "event 1": 1, 10 and 11.
    let result = run(&session, &compile(&filter, &nodes()).unwrap());
    assert_eq!(result.rows.len(), 3);
    let output = Output::CountsByGrain {
        property: "on".into(),
        grain: Grain::Month,
        limit: 100,
    };
    let result = run(&session, &compile(&filter, &output).unwrap());
    assert_eq!(
        result.rows,
        [
            vec![date(2024, 2, 1), Value::Integer(1)],
            vec![date(2024, 11, 1), Value::Integer(1)],
            vec![date(2024, 12, 1), Value::Integer(1)],
        ]
    );

    // A place filter with an area, text and an equality.
    let filter = Filter {
        label: "Place".into(),
        date_path: None,
        area: Some(europe_and_africa()),
        dates: None,
        text: Some(TextMatch {
            text: "lis".into(),
            property: Some("name".into()),
            index: None,
        }),
        equals: Some(PropertyEquals {
            property: "country".into(),
            value: Value::String("Portugal".into()),
        }),
    };
    let result = run(&session, &compile(&filter, &nodes()).unwrap());
    assert_eq!(names(&result), ["Lisbon"]);
    let output = Output::CountsByProperty {
        property: "country".into(),
        limit: 10,
    };
    let result = run(&session, &compile(&filter, &output).unwrap());
    assert_eq!(
        result.rows,
        [vec![Value::String("Portugal".into()), Value::Integer(1)]]
    );
}

#[test]
fn the_fulltext_index_serves_a_text_match() {
    let Some(session) = open("vectors") else {
        return;
    };
    let catalog = Catalog::load(&session, RunOptions::background())
        .wait()
        .expect("load the catalog");
    let index = fulltext_index_for(&catalog, "Item", Some("text"));
    assert_eq!(index.as_deref(), Some("item_text"));
    assert_eq!(fulltext_index_for(&catalog, "Item", Some("name")), None);
    let filter = Filter {
        text: Some(TextMatch {
            text: "apples".into(),
            property: Some("text".into()),
            index,
        }),
        ..Filter::label("Item")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert!(
        compiled
            .statement
            .starts_with("CALL db.index.fulltext.queryNodes")
    );
    // Items 0, 3, ..., 15 are described by apples.
    let result = run(&session, &compiled);
    assert_eq!(
        names(&result),
        [
            "Item 00", "Item 03", "Item 06", "Item 09", "Item 12", "Item 15"
        ]
    );
    let output = Output::CountsByProperty {
        property: "group".into(),
        limit: 10,
    };
    let result = run(&session, &compile(&filter, &output).unwrap());
    assert_eq!(
        result.rows,
        [vec![Value::String("red".into()), Value::Integer(6)]]
    );
    // With an equality too.
    let filter = Filter {
        equals: Some(PropertyEquals {
            property: "id".into(),
            value: Value::Integer(9),
        }),
        ..filter
    };
    let result = run(&session, &compile(&filter, &nodes()).unwrap());
    assert_eq!(names(&result), ["Item 09"]);
}
