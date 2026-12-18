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
    AreaFilter, CompiledFilter, DateBounds, DateRange, Filter, Grain, Output, PropertyEquals,
    TextMatch, compile, fulltext_index_for,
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

fn day(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

fn date(year: i64, month: u8, number: u8) -> Value {
    Value::Date(day(year, month, number))
}

fn utc(year: i64) -> DateTime {
    DateTime {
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
    }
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
    DateRange::direct("on", DateBounds::Dates(day(2024, 1, 1), day(2025, 1, 1)))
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
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(compiled.exclusive_date_end, Some(date(2025, 1, 1)));
    let result = run(&session, &compiled);
    // January to June and November and December: no events from July to
    // October 2024.
    assert_eq!(result.rows.len(), 8);

    // The same on the zoned date-time property, with Datetime parameters.
    let filter = Filter {
        dates: Some(DateRange::direct(
            "startsAt",
            DateBounds::Zoned(utc(2024), utc(2025)),
        )),
        ..Filter::label("Event")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.exclusive_date_end,
        compiled.params.get("to").cloned()
    );
    let result = run(&session, &compiled);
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
    assert_eq!(result.rows.len(), 3);
    let inside = compiled
        .read(&session, RunOptions::background())
        .wait()
        .unwrap();
    assert_eq!(names(&inside), ["Lisbon", "Nairobi"]);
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

#[test]
fn polygon_postcheck_precedes_lens_limits_counts_and_grouping() {
    use relatitor_core::explore::filter::PlaceWeight;
    use relatitor_core::explore::{graph, map};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("polygon");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        let mut conn = db.connect().unwrap();
        // Every candidate on the first page lies in the notch.
        conn.query("UNWIND range(1,1025) AS i CREATE (:Place {name:'outside',location:point({longitude:3.0,latitude:4.0})})").unwrap();
        conn.query("UNWIND range(1,25) AS i CREATE (:Place {name:'inside',on:date('2026-04-08'),location:point({longitude:1.0,latitude:4.0})})").unwrap();
        db.checkpoint().unwrap();
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let options = RunOptions::background();
    let filter = Filter {
        area: Some(AreaFilter::Polygon {
            property: "location".into(),
            ring: vec![
                (0., 0.),
                (6., 0.),
                (6., 6.),
                (4., 6.),
                (4., 2.),
                (2., 2.),
                (2., 6.),
                (0., 6.),
            ],
        }),
        ..Filter::label("Place")
    };
    let read = |output| {
        compile(&filter, &output)
            .unwrap()
            .read(&session, options)
            .wait()
            .unwrap()
    };
    let sample = graph::sample_graph(&session, graph::graph_query(&filter).unwrap(), options)
        .wait()
        .unwrap();
    assert_eq!(sample.total, Some(25));
    assert_eq!(sample.shown(), 25);
    let page = graph::table_page(&session, graph::table_query(&filter, 22).unwrap(), options)
        .wait()
        .unwrap();
    assert_eq!(page.total, Some(25));
    assert_eq!(names(&page.rows), ["inside", "inside", "inside"]);
    let by_day = read(Output::CountsByGrain {
        property: "on".into(),
        grain: Grain::Day,
        limit: 10,
    });
    assert_eq!(by_day.rows[0][1], Value::Integer(25));
    let counts = read(Output::CountsByProperty {
        property: "name".into(),
        limit: 10,
    });
    assert_eq!(
        counts.rows,
        vec![vec![Value::String("inside".into()), Value::Integer(25)]]
    );
    let ids = read(Output::IdPage {
        skip: 23,
        limit: 10,
    });
    assert_eq!(ids.rows.len(), 2);
    let Value::Integer(inside) = ids.rows[0][0] else {
        panic!("missing id")
    };
    let scatter = read(Output::Scatter {
        ids: vec![0, 1, inside],
        colour: Some("name".into()),
    });
    assert_eq!(
        scatter.rows,
        vec![vec![Value::Integer(inside), Value::String("inside".into())]]
    );
    let statements =
        map::MapStatements::new(&filter, "location", &PlaceWeight::Degree, 10).unwrap();
    let points = map::load_points(&session, statements, options)
        .wait()
        .unwrap();
    assert_eq!(points.places.len(), 10);
    let counts = points.polygon.unwrap();
    assert_eq!((counts.candidates, counts.inside), (1050, 25));
}
