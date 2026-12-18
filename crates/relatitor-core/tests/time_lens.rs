//! Issue #43: the Time lens's counts on the `typed` fixture. Its 20 events
//! fall one a month from January 2024 to December 2025, with none from July
//! to October 2024 (`fixtures/src/typed.cypher`), on `Event.on` (a `DATE`)
//! and on `Event.startsAt` (a `ZONED DATETIME` in eight time zones, the same
//! day on its own clock).
//!
//! Every statement is explained (it must be a read) and run with safe mode
//! on and a timeout. The tests skip with a message when the fixtures have not
//! been built (`scripts/build-fixtures.sh`), unless
//! `RELATITOR_REQUIRE_FIXTURES=1`.

mod support;

use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::PropertyKind;
use relatitor_core::explore::filter::{CompiledFilter, Filter, Output, compile};
use relatitor_core::explore::time::{
    Weekday, busiest, day_counts, day_range, heatmap, months, weeks, year_counts, year_statement,
    years_statement,
};
use relatitor_core::result::{Date, QueryKind, ResultSet, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session};

fn open(name: &str) -> Option<Session> {
    let path = support::fixture(name)?;
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&path)).expect("open the fixture");
    assert!(session.safe_mode());
    Some(session)
}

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
    session
        .run(
            compiled.statement.clone(),
            compiled.params.clone(),
            RunOptions::background(),
        )
        .wait()
        .unwrap_or_else(|e| panic!("run failed: {e}\n{}", compiled.statement))
}

const ZONED: PropertyKind = PropertyKind::DateTime { zoned: true };

/// The two properties, each with its kind and the statement that counts
/// one day directly.
fn properties() -> [(&'static str, PropertyKind, &'static str); 2] {
    [
        (
            "on",
            PropertyKind::Date,
            "MATCH (n:Event) WHERE n.on = $day RETURN count(*) AS count LIMIT 1",
        ),
        (
            "startsAt",
            ZONED,
            "MATCH (n:Event) WHERE date.truncate('day', n.startsAt) = $day \
             RETURN count(*) AS count LIMIT 1",
        ),
    ]
}

fn date(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

/// Acceptance 1: two years, with the gap visible in the days and months.
#[test]
fn typed_shows_two_years_with_the_gap() {
    let Some(session) = open("typed") else { return };
    let filter = Filter::label("Event");
    for (property, kind, _) in properties() {
        let years = year_counts(&run(&session, &years_statement(&filter, property).unwrap()).rows);
        assert_eq!(years, [(2024, 8), (2025, 12)], "{property}");

        let days_2024 = day_counts(
            2024,
            &run(
                &session,
                &year_statement(&filter, property, &kind, 2024).unwrap(),
            )
            .rows,
        );
        assert_eq!(days_2024.total(), 8, "{property}");
        let by_month = months(&days_2024);
        assert_eq!(by_month, [1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1], "{property}");
        // The heatmap has no shaded day from July to October 2024.
        let cells = heatmap(&days_2024, Weekday::Monday);
        assert_eq!(cells.len(), 366);
        assert!(
            cells
                .iter()
                .filter(|c| (7..=10).contains(&c.date.month))
                .all(|c| c.count == 0 && c.band.is_none()),
            "{property}"
        );
        assert_eq!(cells.iter().filter(|c| c.band == Some(3)).count(), 8);
        // Weeks, regrouped from the days, hold the same total.
        for first in [Weekday::Monday, Weekday::Sunday, Weekday::Saturday] {
            let total: u64 = weeks(&days_2024, first).iter().map(|(_, c)| c).sum();
            assert_eq!(total, 8, "{property} {first:?}");
        }
        assert_eq!(busiest(&days_2024), Some((date(2024, 1, 1), 1)));

        let days_2025 = day_counts(
            2025,
            &run(
                &session,
                &year_statement(&filter, property, &kind, 2025).unwrap(),
            )
            .rows,
        );
        assert_eq!(days_2025.total(), 12, "{property}");
        assert_eq!(months(&days_2025), [1; 12], "{property}");
        // An empty year in between has nothing.
        let days_2023 = day_counts(
            2023,
            &run(
                &session,
                &year_statement(&filter, property, &kind, 2023).unwrap(),
            )
            .rows,
        );
        assert_eq!(days_2023.total(), 0);
    }
}

/// Acceptance 2: each day's count in the heatmap equals a direct count, for
/// every day with data and a sample of days without.
#[test]
fn heatmap_counts_equal_a_direct_count() {
    let Some(session) = open("typed") else { return };
    let filter = Filter::label("Event");
    for (property, kind, direct) in properties() {
        for year in [2024, 2025] {
            let days = day_counts(
                year,
                &run(
                    &session,
                    &year_statement(&filter, property, &kind, year).unwrap(),
                )
                .rows,
            );
            let cells = heatmap(&days, Weekday::Sunday);
            let sampled = cells
                .iter()
                .enumerate()
                .filter(|(i, c)| c.count > 0 || i % 29 == 0)
                .map(|(_, c)| c);
            let mut checked = 0;
            for cell in sampled {
                let mut params = Params::new();
                params.insert("day".into(), Value::Date(cell.date));
                let result = session
                    .run(direct, params, RunOptions::background())
                    .wait()
                    .unwrap_or_else(|e| panic!("{direct}: {e}"));
                assert_eq!(
                    result.rows,
                    [vec![Value::Integer(cell.count as i64)]],
                    "{property} {}",
                    cell.date
                );
                checked += 1;
            }
            assert!(checked > 12, "{property} {year}: {checked} days checked");
        }
    }
}

/// Issue #411. In both stores Event.on gives the expected date independently
/// of the heatmap and the selection. Compare IDs as well as counts because
/// two events can swap days in UTC without changing either count.
fn check_zoned_selections(session: &Session) {
    let mut filter = Filter::label("Event");
    let page = Output::Page {
        skip: 0,
        limit: 100,
    };
    let events = run(session, &compile(&filter, &page).unwrap());
    for year in [2024, 2025] {
        let by_day = year_statement(&filter, "startsAt", &ZONED, year).unwrap();
        let days = day_counts(year, &run(session, &by_day).rows);
        for cell in heatmap(&days, Weekday::Monday) {
            let day = cell.date;
            let expected: Vec<_> = events
                .rows
                .iter()
                .filter_map(|row| {
                    let Value::Node(node) = &row[0] else {
                        panic!("expected an event")
                    };
                    (node.properties["on"] == Value::Date(day)).then_some(node.id)
                })
                .collect();
            filter.dates = Some(day_range("startsAt", day, day, &ZONED));
            let selected = run(session, &compile(&filter, &page).unwrap());
            let ids: Vec<_> = selected
                .rows
                .iter()
                .map(|row| match &row[0] {
                    Value::Node(node) => node.id,
                    other => panic!("expected an event, got {other:?}"),
                })
                .collect();
            assert_eq!(ids.len() as u64, cell.count, "{day}");
            assert_eq!(ids, expected, "{day}");
        }
    }
}

#[test]
fn every_typed_starts_at_day_selects_the_events_counted() {
    let Some(session) = open("typed") else { return };
    check_zoned_selections(&session);
}

#[test]
fn inclusive_dates_keep_each_events_own_day_at_new_year_and_dst() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new-year");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect().unwrap().query(
            "CREATE (:Event {on: date('2024-03-10'), startsAt: datetime('2024-03-10T00:00[America/New_York]')}), \
                    (:Event {on: date('2024-03-10'), startsAt: datetime('2024-03-10T23:59[America/New_York]')}), \
                    (:Event {on: date('2024-03-11'), startsAt: datetime('2024-03-11T00:00[America/New_York]')}), \
                    (:Event {on: date('2024-11-03'), startsAt: datetime('2024-11-03T01:30:00-04:00')}), \
                    (:Event {on: date('2024-11-03'), startsAt: datetime('2024-11-03T01:30:00-05:00')}), \
                    (:Event {on: date('2024-11-03'), startsAt: datetime('2024-11-03T23:59[America/New_York]')}), \
                    (:Event {on: date('2024-12-31'), startsAt: datetime('2024-12-31T23:55:00-10:00')}), \
                    (:Event {on: date('2025-01-01'), startsAt: datetime('2025-01-01T00:05:00+14:00')})",
        ).unwrap();
        db.checkpoint().unwrap();
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    check_zoned_selections(&session);
}

/// Issue #336: on the `lens` fixture, `Record.noted` holds 18 ISO dates as
/// text and 6 values that do not parse. The inferred statement reads all of
/// them, each parsed day equals the record's real date (`Record.on`), and
/// the six are listed.
#[test]
fn lens_reads_text_dates_and_lists_the_unparsed() {
    use relatitor_core::explore::time::{
        INFERRED_LIMIT, InferredCounts, inferred_counts, inferred_statement,
    };
    let Some(session) = open("lens") else { return };
    let filter = Filter::label("Record");
    let rows = run(&session, &inferred_statement(&filter, "noted").unwrap()).rows;
    let counts: InferredCounts = inferred_counts(&rows, &PropertyKind::TextDate { unparsed: 6 });
    assert!(!counts.cut);
    assert!(rows.len() < INFERRED_LIMIT);
    assert_eq!(counts.total(), 18);
    assert_eq!(counts.unparsed.count, 6);
    assert_eq!(counts.unparsed.values, 6);
    assert_eq!(counts.unparsed.samples.len(), 5);
    for sample in &counts.unparsed.samples {
        assert!(
            [
                "spring 2024",
                "31/02/2024",
                "2024-13-01",
                "2023-02-29",
                "n.d.",
                ""
            ]
            .contains(&sample.as_str()),
            "{sample:?}"
        );
    }
    // The real dates of the records whose text parses.
    let on = session
        .run(
            "MATCH (r:Record) WHERE r.id % 4 <> 3 RETURN r.on AS on, count(*) AS count \
             ORDER BY on LIMIT 100",
            Params::new(),
            RunOptions::background(),
        )
        .wait()
        .expect("the real dates are read");
    let expected: Vec<(Date, u64)> = on
        .rows
        .iter()
        .map(|row| match (&row[0], &row[1]) {
            (Value::Date(d), Value::Integer(c)) => (*d, *c as u64),
            other => panic!("{other:?}"),
        })
        .collect();
    let read: Vec<(Date, u64)> = counts.days.iter().map(|(d, c)| (*d, *c)).collect();
    assert_eq!(read, expected);
}

/// Issue #336: `Record.year` reads as years, one per record, with nothing
/// unparsed.
#[test]
fn lens_reads_integer_years() {
    use relatitor_core::explore::time::{inferred_counts, inferred_statement};
    let Some(session) = open("lens") else { return };
    let rows = run(
        &session,
        &inferred_statement(&Filter::label("Record"), "year").unwrap(),
    )
    .rows;
    let counts = inferred_counts(&rows, &PropertyKind::YearInteger);
    assert_eq!(counts.total(), 24);
    assert_eq!(counts.unparsed.count, 0);
    assert_eq!(counts.years.first().map(|(y, _)| *y), Some(2020));
    assert!(counts.days.is_empty());
}

/// Issue #336: the sparkline's statement for a city reads its roads, either
/// way, with their opening date and length, oldest first, under safe mode
/// and as a read; the profile and the catalog find the ROAD series.
#[test]
fn lens_sparkline_reads_a_citys_roads() {
    use relatitor_core::catalog::Catalog;
    use relatitor_core::explore::profile_types;
    use relatitor_core::explore::time::{
        SparkSeries, spark_points, spark_series, spark_statement, spark_words,
    };
    let Some(session) = open("lens") else { return };
    let catalog = Catalog::load(&session, RunOptions::background())
        .wait()
        .expect("the catalog loads");
    let profile = profile_types(&session, &catalog, RunOptions::background())
        .wait()
        .expect("the profile is read");
    let series = spark_series(&profile, &catalog);
    let road = SparkSeries {
        relationship_type: "ROAD".into(),
        date_property: "opened".into(),
        value_property: "km".into(),
    };
    assert_eq!(series.first(), Some(&road));

    // Porto (id 0): the roads to Coimbra and to Badajoz.
    let porto = session
        .run(
            "MATCH (c:City {name: $name}) RETURN id(c) AS id LIMIT 1",
            [("name".to_owned(), Value::String("Porto".into()))]
                .into_iter()
                .collect(),
            RunOptions::background(),
        )
        .wait()
        .expect("Porto is found");
    let Value::Integer(id) = porto.rows[0][0] else {
        panic!("an integer id");
    };
    let (statement, params) = spark_statement(id, &road);
    let compiled = CompiledFilter {
        statement,
        params,
        exclusive_date_end: None,
        second_step: None,
    };
    let points = spark_points(&run(&session, &compiled).rows);
    assert_eq!(points.len(), 2, "{points:?}");
    let mut km: Vec<f64> = points.iter().map(|(_, v)| *v).collect();
    km.sort_by(f64::total_cmp);
    assert_eq!(km, [121.5, 402.3]);
    assert!(points[0].0 <= points[1].0);
    assert!(spark_words(&points, &road).starts_with("2 ROAD relationships · "));

    // Gridtown (id 11) has one road, from Madrid.
    let grid = session
        .run(
            "MATCH (c:City {name: $name}) RETURN id(c) AS id LIMIT 1",
            [("name".to_owned(), Value::String("Gridtown".into()))]
                .into_iter()
                .collect(),
            RunOptions::background(),
        )
        .wait()
        .expect("Gridtown is found");
    let Value::Integer(id) = grid.rows[0][0] else {
        panic!("an integer id");
    };
    let (statement, params) = spark_statement(id, &road);
    let points = spark_points(
        &run(
            &session,
            &CompiledFilter {
                statement,
                params,
                exclusive_date_end: None,
                second_step: None,
            },
        )
        .rows,
    );
    assert_eq!(points.iter().map(|(_, v)| *v).collect::<Vec<_>>(), [5.0]);
}

/// #415: a date on a place or on a neighbour. Parallel edges and an event
/// held in two places must multiply neither the places nor the events.
#[test]
fn brush_counts_distinct_nodes_and_keeps_the_place_conditions() {
    use relatitor_core::explore::filter::{AreaFilter, PlaceWeight, TextMatch};
    use relatitor_core::explore::frame::ExploreFrame;
    use relatitor_core::explore::lines::PathStep;
    use relatitor_core::explore::map::{DatePath, places_statement};
    use relatitor_core::explore::time::{Ask, TimeProperty, month_counts};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("brush");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect().unwrap().query(
            "CREATE (a:Place {name:'Alpha', opened:date('2024-12-31'), location:point({longitude:10.0,latitude:20.0})}),
                    (b:Place {name:'Beta', opened:date('2025-01-01'), location:point({longitude:15.0,latitude:20.0})}),
                    (c:Place {name:'No point', opened:date('2024-12-31')}),
                    (e:Event {name:'one', at:datetime('2024-12-31T23:55:00-10:00')}),
                    (f:Event {name:'two', at:datetime('2025-01-01T00:05:00+14:00')}),
                    (g:Event {name:'three', at:datetime('2024-12-31T10:00:00Z')}),
                    (e)-[:HELD_IN]->(a), (e)-[:HELD_IN]->(a), (e)-[:HELD_IN]->(b),
                    (f)-[:HELD_IN]->(a), (g)-[:HELD_IN]->(c)",
        ).unwrap();
        db.checkpoint().unwrap();
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    let dec = date(2024, 12, 31);
    let mut frame = ExploreFrame::new();
    frame.set_label("Place");
    let places = |frame: &ExploreFrame| {
        let f = frame.filter().unwrap();
        run(
            &session,
            &places_statement(f, "location", &PlaceWeight::Degree, 10).unwrap(),
        )
        .rows
    };
    let source = |frame: &ExploreFrame| {
        let date = frame.date_path().unwrap().date;
        let basis = frame.time_basis(session.snapshot_time(), &date, Some("location"));
        (date, basis)
    };
    let count = |frame: &ExploreFrame| {
        let (property, basis) = source(frame);
        month_counts(
            &run(
                &session,
                &Ask::Months { property }.statement(&basis).unwrap(),
            )
            .rows,
        )
    };
    let path = |label: &str, name: &str, kind, step| DatePath {
        step,
        date: TimeProperty {
            label: label.into(),
            property: name.into(),
            kind,
        },
    };
    frame.set_date_path(path("Place", "opened", PropertyKind::Date, None));
    assert!(frame.select_dates(&frame.date_path().unwrap().date, (dec, date(2025, 1, 1))));
    let direct = places(&frame);
    assert_eq!(direct.len(), 1);
    assert_eq!(
        count(&frame).iter().map(|m| m.count).collect::<Vec<_>>(),
        [1, 1]
    );

    frame.set_date_path(path(
        "Event",
        "at",
        ZONED,
        Some(PathStep {
            rel_type: "HELD_IN".into(),
            forward: false,
            to: "Event".into(),
        }),
    ));
    assert!(frame.select_dates(&frame.date_path().unwrap().date, (dec, date(2025, 1, 1))));
    assert_eq!(places(&frame).len(), 2);
    assert_eq!(
        count(&frame).iter().map(|m| m.count).collect::<Vec<_>>(),
        [1, 1]
    );
    let summary = source(&frame)
        .1
        .summary_statement(frame.filter().unwrap().dates.as_ref().unwrap(), "name", 5)
        .unwrap();
    assert_eq!(
        run(&session, &summary).rows,
        [vec![Value::String("one".into()), Value::Integer(1)]]
    );
    frame
        .set_area(AreaFilter::Box {
            property: "location".into(),
            west: 9.,
            east: 11.,
            south: 19.,
            north: 21.,
        })
        .unwrap();
    frame
        .add_text(TextMatch {
            property: Some("name".into()),
            text: "Al".into(),
            index: None,
        })
        .unwrap();
    assert_eq!(places(&frame), direct);
    let (property, basis) = source(&frame);
    let days = day_counts(
        2024,
        &run(
            &session,
            &Ask::Days {
                property,
                year: 2024,
            }
            .statement(&basis)
            .unwrap(),
        )
        .rows,
    );
    assert_eq!(days.on(dec), 1);
    assert_eq!(days.total(), 1);
    frame
        .add_text(TextMatch {
            property: Some("name".into()),
            text: "Beta".into(),
            index: None,
        })
        .unwrap();
    assert!(places(&frame).is_empty());
    assert!(count(&frame).is_empty());
}
