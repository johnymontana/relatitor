//! Date conversions operate only on disposable stores, through editor sessions.
mod support;

use relatitor_core::catalog::{Owner, Profile, PropertyRow};
use relatitor_core::edit::{Stage, convert::Source};
use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::{
    PropertyKind,
    filter::{Filter, Output, compile},
    time::{TimeProperty, day_range},
};
use relatitor_core::result::{Date, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session};

fn query(session: &Session, statement: &str) -> Vec<Vec<Value>> {
    session
        .run(statement, Params::new(), RunOptions::background())
        .wait()
        .unwrap()
        .rows
}

fn source(property: &str, kind: PropertyKind) -> Source {
    Source::time(&TimeProperty {
        label: "Event".into(),
        property: property.into(),
        kind,
    })
    .unwrap()
}

fn day(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

#[test]
fn typed_reported_becomes_filterable_only_after_reviewed_commit() {
    let Some(fixture) = support::fixture_rl("typed") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let store = tmp.path().join("copy.rl");
    std::fs::copy(fixture, &store).unwrap();
    let reader = Session::open_snapshot(&RelateEngine, &Location::path(&store)).unwrap();
    let reported = source("reported", PropertyKind::TextDate { unparsed: 0 });
    let options = RunOptions::default();
    assert!(reported.preview(&reader, options).wait().is_err());
    let editor = reader.enter_edit().unwrap();
    let preview = reported.preview(&editor, options).wait().unwrap();
    assert_eq!(preview.count(), 20);
    assert_eq!(preview.examples.len(), 5);
    assert_eq!(preview.skipped, 0);
    assert!(preview.format().contains("YYYY-MM-DD"));
    let before = "MATCH (n:Event) WHERE n.id=0 RETURN n.reported LIMIT 1";
    let mut stage = Stage::new();
    let group = preview.stage(&mut stage, None, false).unwrap();
    assert_eq!(stage.len(), 20);
    assert!((0..20).all(|i| stage.group(i) == Some(group)));
    assert!(
        stage
            .compile()
            .iter()
            .all(|c| matches!(c.params["value"], Value::Date(_)))
    );
    stage.clear();
    assert_eq!(
        query(&editor, before),
        vec![vec![Value::String("2024-01-08".into())]]
    );
    preview.stage(&mut stage, None, false).unwrap();
    assert!(preview.stage(&mut stage, None, false).is_err());
    stage
        .commit(&editor, false, options, None, None)
        .wait()
        .unwrap();
    let date = day(2024, 1, 8);
    assert_eq!(query(&editor, before), vec![vec![Value::Date(date)]]);
    let mut filter = Filter::label("Event");
    filter.dates = Some(day_range("reported", date, date, &PropertyKind::Date));
    let compiled = compile(&filter, &Output::Count).unwrap();
    let rows = editor
        .run(compiled.statement, compiled.params, options)
        .wait()
        .unwrap()
        .rows;
    assert_eq!(rows, vec![vec![Value::Integer(1)]]);
}

fn make_store(statement: &str) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dates.rl");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect().unwrap().query(statement).unwrap();
    }
    let editor = Session::open_snapshot(&RelateEngine, &Location::path(&path))
        .unwrap()
        .enter_edit()
        .unwrap();
    (dir, editor)
}

#[test]
fn only_parsed_values_change_in_place_and_years_can_keep_the_original() {
    let (_dir, editor) = make_store(
        "CREATE (:Event {id:1,at:'2024-04-05T00:30:00+10:00',y:2020}),(:Event {id:2,at:'bad',y:2101}),(:Event {id:3,at:'bad',y:1000}),(:Event {id:4,at:'2023-02-29',y:2100}),(:Event {id:5,other:42})",
    );
    let options = RunOptions::default();
    let years = source("y", PropertyKind::YearInteger)
        .preview(&editor, options)
        .wait()
        .unwrap();
    assert_eq!(years.count(), 3);
    assert_eq!(years.skipped, 1);
    assert!(years.format().contains("January 1"));
    let mut stage = Stage::new();
    for invalid in ["", "other", "y"] {
        assert!(years.stage(&mut stage, Some(invalid), false).is_err());
    }
    years.stage(&mut stage, Some("first day"), false).unwrap();
    let times = source("at", PropertyKind::TextDate { unparsed: 0 })
        .preview(&editor, options)
        .wait()
        .unwrap();
    assert_eq!(times.count(), 1);
    assert_eq!(times.skipped, 3);
    assert_eq!(times.unparsed.len(), 2);
    assert!(times.unparsed.contains(&("\"bad\"".to_string(), 2)));
    assert!(times.format().contains("date-time"));
    times.stage(&mut stage, None, false).unwrap();
    stage
        .commit(&editor, false, options, None, None)
        .wait()
        .unwrap();
    let rows = query(
        &editor,
        "MATCH (n:Event) RETURN n.at, n.y, n.`first day` ORDER BY n.id LIMIT 5",
    );
    assert_eq!(
        rows[0],
        [
            Value::Date(day(2024, 4, 5)),
            Value::Integer(2020),
            Value::Date(day(2020, 1, 1))
        ]
    );
    assert_eq!(
        rows[1],
        [
            Value::String("bad".into()),
            Value::Integer(2101),
            Value::Null
        ]
    );
    assert_eq!(rows[2][2], Value::Date(day(1000, 1, 1)));
    assert_eq!(rows[3][0], Value::String("2023-02-29".into()));
    assert_eq!(rows[4], [Value::Null, Value::Null, Value::Null]);
}

#[test]
fn schema_conversion_also_handles_relationships() {
    let (_dir, editor) = make_store("CREATE ()-[:STARTED {when:'2024-01-27'}]->()");
    let row = PropertyRow {
        owner: Owner::RelationshipType("STARTED".into()),
        property: "when".into(),
        types: vec!["STRING".into()],
        mandatory: Some(true),
        marks: vec![],
    };
    let profile = Profile {
        date_as_text: true,
        ..Default::default()
    };
    let mut stage = Stage::new();
    let source = Source::schema(&row, &profile).unwrap();
    source
        .preview(&editor, RunOptions::default())
        .wait()
        .unwrap()
        .stage(&mut stage, None, false)
        .unwrap();
    stage
        .commit(&editor, false, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    assert_eq!(
        query(&editor, "MATCH ()-[e:STARTED]->() RETURN e.when LIMIT 1"),
        [[Value::Date(day(2024, 1, 27))]]
    );
}

#[test]
fn pages_past_the_display_limit_and_requires_a_count_confirmation() {
    let (_dir, editor) = make_store("UNWIND range(1,514) AS i CREATE (:Event {year:2025})");
    let preview = source("year", PropertyKind::YearInteger)
        .preview(
            &editor,
            RunOptions {
                row_limit: Some(2),
                ..RunOptions::default()
            },
        )
        .wait()
        .unwrap();
    assert_eq!(preview.count(), 514);
    let mut stage = Stage::new();
    assert!(preview.stage(&mut stage, None, false).is_err());
    assert!(stage.is_empty());
    let group = preview.stage(&mut stage, None, true).unwrap();
    assert_eq!(stage.len(), 514);
    assert!(stage.remove_group(group));
    assert!(stage.is_empty());
}
