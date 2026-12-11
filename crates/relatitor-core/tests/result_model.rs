//! Issue #6: the typed result model, read from the embedded engine.
//!
//! Every `Value` variant is written to a store this test builds in a
//! temporary directory, read back through a read-only open, converted, and
//! sent through JSON and back. That part needs no fixture, so it runs in CI.
//! The same checks then run against the `typed` and `vectors` fixtures when
//! they have been built (`scripts/build-fixtures.sh`), and are skipped with a
//! message when they have not.

mod support;

use std::collections::BTreeMap;
use std::path::Path as FsPath;
use std::sync::Arc;

use relate::Database;
use relatitor_core::engine::convert;
use relatitor_core::result::{
    Category, ColumnType, Date, DateTime, Duration, LocalDateTime, LocalTime, Map, Point,
    QueryKind, ResultSet, Severity, Time, Uuid, Value, Vector, VectorCoordinateType,
};

fn uri(path: &FsPath) -> &str {
    path.to_str().expect("temporary path is UTF-8")
}

/// Runs a statement and converts its result, keeping every row.
fn run(conn: &mut relate::Connection, cypher: &str) -> ResultSet {
    let result = conn
        .query(cypher)
        .unwrap_or_else(|e| panic!("{cypher}: {e}"));
    convert::result_set(&result, None)
}

/// The value sent through JSON and read back.
fn through_json(value: &Value) -> Value {
    let json = serde_json::to_string(value).expect("serialize a value");
    serde_json::from_str(&json).unwrap_or_else(|e| panic!("read back {json}: {e}"))
}

/// Every value of a result reads back from JSON equal to itself, and the
/// whole result does too.
fn assert_json_round_trip(result: &ResultSet) {
    for value in result.rows.iter().flatten() {
        assert_eq!(
            &through_json(value),
            value,
            "{} through JSON",
            value.type_name()
        );
    }
    let json = serde_json::to_string(result).expect("serialize a result");
    let back: ResultSet = serde_json::from_str(&json).expect("read back a result");
    assert_eq!(&back, result);
}

/// The one row of a result, by column name.
fn single_row(result: &ResultSet) -> BTreeMap<&str, &Value> {
    let [row] = result.rows.as_slice() else {
        panic!("expected one row, got {}", result.rows.len());
    };
    result
        .columns
        .iter()
        .map(|c| c.name.as_str())
        .zip(row)
        .collect()
}

fn local_time(hour: u8, minute: u8, second: u8, nanosecond: u32) -> LocalTime {
    LocalTime {
        hour,
        minute,
        second,
        nanosecond,
    }
}

fn date(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

const UUID_TEXT: &str = "123e4567-e89b-12d3-a456-426614174000";

/// A store holding one node with a property of every storable type, joined
/// to a second node, checkpointed and closed.
fn build_typed_store(uri: &str) {
    let db = Database::open(uri).expect("create the store");
    let mut conn = db.connect().expect("connect");
    conn.query(&format!(
        "CREATE (a:Sample {{
            flag: true,
            big: 9007199254740993,
            ratio: 0.1,
            name: 'Zoë ✓',
            tags: ['x', 'y'],
            location: point({{latitude: 38.7223, longitude: -9.1393}}),
            spot: point({{x: 1.5, y: -2.0, z: 3.25}}),
            day: date('2024-03-09'),
            alarm: time('09:05:07.12+05:30'),
            wake: localtime('06:30:00'),
            meeting: localdatetime('2024-03-09T14:15:16.000000789'),
            start: datetime({{year: 2024, month: 1, day: 1, hour: 9, timezone: 'Asia/Tokyo'}}),
            length: duration('P1Y2M3DT4H5M6.5S'),
            embedding: vector([0.5, -0.25, 1.0, 0.2], 4, FLOAT32),
            ref: uuid('{UUID_TEXT}')
         }})-[:LINKS {{weight: 2}}]->(:Other {{name: 'b'}})"
    ))
    .expect("create the sample");
    db.checkpoint().expect("checkpoint");
}

/// Every `Value` variant, read from a store, converted and sent through JSON.
#[test]
fn every_value_variant_round_trips() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("typed");
    build_typed_store(uri(&store));

    let db = Database::open_read_only(uri(&store)).expect("open read-only");
    let mut conn = db.connect().expect("connect");

    // Stored properties, one column each.
    let props = run(
        &mut conn,
        "MATCH (a:Sample) RETURN a.flag AS flag, a.big AS big, a.ratio AS ratio, \
         a.name AS name, a.tags AS tags, a.location AS location, a.spot AS spot, \
         a.day AS day, a.alarm AS alarm, a.wake AS wake, a.meeting AS meeting, \
         a.start AS start, a.length AS length, a.embedding AS embedding, a.ref AS ref",
    );
    let row = single_row(&props);
    let expect = |column: &str, expected: Value, column_type: ColumnType| {
        assert_eq!(row[column], &expected, "column {column}");
        let i = props.column_index(column).expect("column exists");
        assert_eq!(
            props.columns[i].column_type, column_type,
            "type of {column}"
        );
    };
    expect("flag", Value::Boolean(true), ColumnType::Boolean);
    expect(
        "big",
        Value::Integer(9_007_199_254_740_993),
        ColumnType::Integer,
    );
    expect("ratio", Value::Float(0.1), ColumnType::Float);
    expect("name", Value::String("Zoë ✓".into()), ColumnType::String);
    expect(
        "tags",
        Value::List(vec![Value::String("x".into()), Value::String("y".into())]),
        ColumnType::List,
    );
    expect(
        "location",
        Value::Point(Point {
            srid: Point::SRID_WGS84,
            x: -9.1393,
            y: 38.7223,
            z: None,
        }),
        ColumnType::Point,
    );
    expect(
        "spot",
        Value::Point(Point {
            srid: Point::SRID_CARTESIAN_3D,
            x: 1.5,
            y: -2.0,
            z: Some(3.25),
        }),
        ColumnType::Point,
    );
    expect("day", Value::Date(date(2024, 3, 9)), ColumnType::Date);
    expect(
        "alarm",
        Value::Time(Time {
            time: local_time(9, 5, 7, 120_000_000),
            offset_seconds: 5 * 3600 + 30 * 60,
        }),
        ColumnType::Time,
    );
    expect(
        "wake",
        Value::LocalTime(local_time(6, 30, 0, 0)),
        ColumnType::Time,
    );
    expect(
        "meeting",
        Value::LocalDateTime(LocalDateTime {
            date: date(2024, 3, 9),
            time: local_time(14, 15, 16, 789),
        }),
        ColumnType::DateTime,
    );
    expect(
        "start",
        Value::DateTime(DateTime {
            date: date(2024, 1, 1),
            time: local_time(9, 0, 0, 0),
            offset_seconds: 9 * 3600,
            zone: Some("Asia/Tokyo".into()),
        }),
        ColumnType::DateTime,
    );
    expect(
        "length",
        Value::Duration(Duration {
            months: 14,
            days: 3,
            seconds: 4 * 3600 + 5 * 60 + 6,
            nanoseconds: 500_000_000,
        }),
        ColumnType::Duration,
    );
    expect(
        "embedding",
        Value::Vector(Vector::float32(&[0.5, -0.25, 1.0, 0.2])),
        ColumnType::Vector,
    );
    expect(
        "ref",
        Value::Uuid(UUID_TEXT.parse().expect("a UUID")),
        ColumnType::Uuid,
    );
    assert_json_round_trip(&props);

    // The temporal text matches what Cypher's toString prints.
    let text = run(
        &mut conn,
        "MATCH (a:Sample) RETURN toString(a.day) AS day, toString(a.alarm) AS alarm, \
         toString(a.wake) AS wake, toString(a.meeting) AS meeting, \
         toString(a.start) AS start, toString(a.length) AS length, toString(a.ref) AS ref",
    );
    let text_row = single_row(&text);
    for column in ["day", "alarm", "wake", "meeting", "start", "length", "ref"] {
        let shown = match row[column] {
            Value::Date(v) => v.to_string(),
            Value::Time(v) => v.to_string(),
            Value::LocalTime(v) => v.to_string(),
            Value::LocalDateTime(v) => v.to_string(),
            Value::DateTime(v) => v.to_string(),
            Value::Duration(v) => v.to_string(),
            Value::Uuid(v) => v.to_string(),
            other => panic!("{column} is {other:?}"),
        };
        assert_eq!(
            text_row[column],
            &Value::String(shown),
            "toString of {column}"
        );
    }

    // Values that are never stored: null, a map, bytes (a parameter only).
    let mut params = BTreeMap::new();
    params.insert(
        "blob".to_owned(),
        relate::Value::Bytes(Arc::from(&[0u8, 1, 0xab, 0xff][..])),
    );
    let returned = conn
        .query_with_params(
            "RETURN null AS nothing, {a: 1, b: [true, null]} AS map, $blob AS blob, \
             1.0 / 0.0 AS infinite",
            params,
        )
        .expect("RETURN literals");
    let returned = convert::result_set(&returned, None);
    let row = single_row(&returned);
    assert_eq!(row["nothing"], &Value::Null);
    assert_eq!(
        row["map"],
        &Value::Map(Map::from([
            ("a".to_owned(), Value::Integer(1)),
            (
                "b".to_owned(),
                Value::List(vec![Value::Boolean(true), Value::Null])
            ),
        ]))
    );
    assert_eq!(row["blob"], &Value::Bytes(vec![0, 1, 0xab, 0xff]));
    assert_eq!(row["infinite"], &Value::Float(f64::INFINITY));
    assert_eq!(returned.columns[0].column_type, ColumnType::Any);
    assert_eq!(returned.columns[2].column_type, ColumnType::Binary);
    assert_json_round_trip(&returned);

    // Graph values: a node, a relationship and a path.
    let graph = run(
        &mut conn,
        "MATCH p = (a:Sample)-[r:LINKS]->(b:Other) RETURN a, r, b, p",
    );
    let row = single_row(&graph);
    let (Value::Node(a), Value::Relationship(r), Value::Node(b), Value::Path(p)) =
        (row["a"], row["r"], row["b"], row["p"])
    else {
        panic!("expected node, relationship, node, path: {row:?}");
    };
    assert_eq!(a.labels, ["Sample"]);
    assert_eq!(a.properties.len(), 15);
    assert_eq!(
        a.properties["embedding"],
        Value::Vector(Vector::float32(&[0.5, -0.25, 1.0, 0.2]))
    );
    assert_eq!((r.start, r.end), (a.id, b.id));
    assert_eq!(r.rel_type, "LINKS");
    assert_eq!(r.properties["weight"], Value::Integer(2));
    assert_eq!(p.nodes, [a.clone(), b.clone()]);
    assert_eq!(p.relationships, std::slice::from_ref(r));
    assert_eq!(
        graph
            .columns
            .iter()
            .map(|c| c.column_type.clone())
            .collect::<Vec<_>>(),
        [
            ColumnType::Node,
            ColumnType::Relationship,
            ColumnType::Node,
            ColumnType::Path
        ]
    );
    assert_json_round_trip(&graph);

    // The graph view gets each element once.
    let extracted = graph.graph();
    assert_eq!(extracted.nodes, [a.clone(), b.clone()]);
    assert_eq!(extracted.relationships, std::slice::from_ref(r));
    assert_eq!(extracted.dangling_relationships().count(), 0);
}

/// An empty result keeps its columns, and the types the engine reported.
#[test]
fn an_empty_result_keeps_its_columns_and_types() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("typed");
    build_typed_store(uri(&store));
    let db = Database::open_read_only(uri(&store)).expect("open read-only");
    let mut conn = db.connect().expect("connect");

    for cypher in [
        "MATCH (a:Sample) WHERE a.big < 0 RETURN a.name AS name, a.day AS day, a AS node",
        "MATCH (a:Sample) RETURN a.name AS name, a.day AS day, a AS node LIMIT 0",
    ] {
        let raw = conn.query(cypher).expect("query");
        let result = convert::result_set(&raw, Some(100));
        assert!(result.rows.is_empty(), "{cypher}");
        let names: Vec<&str> = result.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["name", "day", "node"], "{cypher}");
        // Relate names a column's type from the first row, so with no rows
        // every column is ANY. The model keeps what the engine reported.
        let types: Vec<ColumnType> = result
            .columns
            .iter()
            .map(|c| c.column_type.clone())
            .collect();
        let reported: Vec<ColumnType> = raw
            .header
            .column_types
            .iter()
            .map(|t| ColumnType::from_name(t))
            .collect();
        assert_eq!(types, reported, "{cypher}");
        assert_eq!(types, [ColumnType::Any, ColumnType::Any, ColumnType::Any]);
        assert!(!result.truncated);
        assert_eq!((result.kept_rows, result.total_rows), (0, 0));
        assert_eq!(result.query_kind, QueryKind::Read);
        assert_json_round_trip(&result);
        let json = result.to_json();
        assert_eq!(json["columns"][1]["name"], "day");
        assert_eq!(json["columns"][1]["type"], "ANY");
        assert_eq!(json["rows"], serde_json::json!([]));
    }
}

/// `EXPLAIN` on a query with an unknown label yields a notification with a remedy.
#[test]
fn explain_with_an_unknown_label_gives_a_notification_with_a_remedy() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("typed");
    build_typed_store(uri(&store));
    let db = Database::open_read_only(uri(&store)).expect("open read-only");
    let mut conn = db.connect().expect("connect");

    let result = run(&mut conn, "EXPLAIN MATCH (s:Sampel) RETURN s.name AS name");
    assert!(result.rows.is_empty(), "EXPLAIN runs nothing");
    let plan = result.plan.as_ref().expect("EXPLAIN gives a plan");
    assert!(!plan.is_profiled());
    assert!(plan.statement.contains("Sampel"));

    let unknown = result
        .notifications
        .iter()
        .find(|n| n.category == Category::Unrecognized)
        .unwrap_or_else(|| panic!("no unknown-label notification: {:?}", result.notifications));
    assert!(unknown.code.ends_with("UnknownLabelWarning"), "{unknown:?}");
    assert_eq!(unknown.severity, Severity::Warning);
    assert!(unknown.description.contains("Sampel"), "{unknown:?}");
    let remedy = unknown.remedy.as_deref().expect("a remedy");
    assert!(!remedy.is_empty());
    if let Some(id) = unknown.operator_id {
        assert!(
            plan.operator(id).is_some(),
            "the notification's operator is in the plan"
        );
    }
    assert_json_round_trip(&result);
    assert_eq!(result.to_json()["notifications"][0]["remedy"], remedy);

    // A plain run builds no plan and no notifications.
    let plain = run(&mut conn, "MATCH (s:Sampel) RETURN s.name AS name");
    assert!(plain.plan.is_none());
    assert!(plain.notifications.is_empty());
}

/// `PROFILE` runs the statement, so its plan has measured rows.
#[test]
fn profile_gives_estimated_and_actual_rows() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("typed");
    build_typed_store(uri(&store));
    let db = Database::open_read_only(uri(&store)).expect("open read-only");
    let mut conn = db.connect().expect("connect");

    let result = run(&mut conn, "PROFILE MATCH (a:Sample) RETURN a.name AS name");
    assert_eq!(result.rows, [[Value::String("Zoë ✓".into())]]);
    let plan = result.plan.as_ref().expect("PROFILE gives a plan");
    assert!(plan.is_profiled());
    assert!(plan.root.actual_rows.is_some());
    assert!(plan.operators().any(|op| op.estimated_rows.is_some()));
    let ids: Vec<usize> = plan.operators().map(|op| op.id).collect();
    assert_eq!(ids, (0..ids.len()).collect::<Vec<_>>(), "ids are pre-order");
    assert_json_round_trip(&result);
}

/// A row limit keeps the first rows and says how many there were.
#[test]
fn a_row_limit_truncates_and_counts() {
    let db = Database::open(":memory:").expect("open :memory:");
    let mut conn = db.connect().expect("connect");
    let raw = conn
        .query("UNWIND range(1, 5) AS n RETURN n")
        .expect("UNWIND");
    let limited = convert::result_set(&raw, Some(2));
    assert!(limited.truncated);
    assert_eq!((limited.kept_rows, limited.total_rows), (2, 5));
    assert_eq!(limited.rows, [[Value::Integer(1)], [Value::Integer(2)]]);
    assert!(limited.timings.total_ms >= 0.0);

    let all = convert::result_set(&raw, Some(5));
    assert!(!all.truncated);
    assert_eq!((all.kept_rows, all.total_rows), (5, 5));

    let write = conn.query("CREATE (:Kept)").expect("CREATE");
    assert_eq!(
        convert::result_set(&write, None).query_kind,
        QueryKind::Write
    );
}

/// The `typed` fixture: dates, zoned datetimes, points, the graph between
/// events and places.
#[test]
fn typed_fixture_round_trips() {
    for store in [support::fixture("typed"), support::fixture_rl("typed")]
        .into_iter()
        .flatten()
    {
        let db = Database::open_read_only(uri(&store)).expect("open the typed fixture");
        let mut conn = db.connect().expect("connect");
        let result = run(
            &mut conn,
            "MATCH path = (e:Event)-[h:HELD_IN]->(p:Place) \
             RETURN e, h, p, path, e.on AS on, e.startsAt AS startsAt, \
             e.reported AS reported, e.year AS year, p.location AS location \
             ORDER BY e.id",
        );
        assert_eq!(result.rows.len(), 20, "{}", store.display());
        let types: Vec<&str> = result
            .columns
            .iter()
            .map(|c| c.column_type.as_str())
            .collect();
        assert_eq!(
            types,
            [
                "NODE",
                "RELATIONSHIP",
                "NODE",
                "PATH",
                "DATE",
                "DATETIME",
                "STRING",
                "INTEGER",
                "POINT"
            ]
        );
        for row in &result.rows {
            let [_, _, _, _, on, starts, _, _, location] = row.as_slice() else {
                panic!("nine columns");
            };
            let Value::Date(on) = on else {
                panic!("on is a date: {on:?}")
            };
            assert!((2024..=2025).contains(&on.year));
            let Value::DateTime(starts) = starts else {
                panic!("startsAt is a zoned datetime: {starts:?}")
            };
            assert_eq!(starts.date, *on, "startsAt is on the same day");
            assert!(starts.zone.as_deref().is_some_and(|z| z.contains('/')));
            let Value::Point(location) = location else {
                panic!("location is a point: {location:?}")
            };
            assert!(location.is_geographic());
        }
        let first = single_row_of(&result, 0);
        assert_eq!(first["on"], &Value::Date(date(2024, 1, 1)));
        assert_eq!(
            first["startsAt"],
            &Value::DateTime(DateTime {
                date: date(2024, 1, 1),
                time: local_time(9, 0, 0, 0),
                offset_seconds: 0,
                zone: Some("Europe/Lisbon".into()),
            })
        );
        assert_json_round_trip(&result);

        let graph = result.graph();
        assert_eq!(graph.nodes.len(), 28, "20 events and 8 places, once each");
        assert_eq!(graph.relationships.len(), 20);
        assert_eq!(graph.dangling_relationships().count(), 0);
    }
}

/// The `vectors` fixture: `VECTOR<FLOAT32>(8)` and the same values as a list.
#[test]
fn vectors_fixture_round_trips() {
    for store in [support::fixture("vectors"), support::fixture_rl("vectors")]
        .into_iter()
        .flatten()
    {
        let db = Database::open_read_only(uri(&store)).expect("open the vectors fixture");
        let mut conn = db.connect().expect("connect");
        let result = run(
            &mut conn,
            "MATCH (i:Item) RETURN i, i.embedding AS embedding, \
             i.embeddingList AS list, i.kind AS kind ORDER BY i.id",
        );
        assert_eq!(result.rows.len(), 20, "{}", store.display());
        let types: Vec<&str> = result
            .columns
            .iter()
            .map(|c| c.column_type.as_str())
            .collect();
        assert_eq!(types, ["NODE", "VECTOR", "LIST", "STRING"]);
        for row in &result.rows {
            let [_, embedding, list, kind] = row.as_slice() else {
                panic!("four columns");
            };
            let Value::Vector(vector) = embedding else {
                panic!("embedding is a vector: {embedding:?}")
            };
            assert_eq!(vector.coordinate_type, VectorCoordinateType::Float32);
            assert_eq!(vector.type_name(), "VECTOR<FLOAT32>(8)");
            let from_vector = embedding.vector_coordinates().expect("vector coordinates");
            let from_list = list.vector_coordinates().expect("list coordinates");
            let as_f32 = |xs: Vec<f64>| xs.into_iter().map(|x| x as f32).collect::<Vec<f32>>();
            assert_eq!(as_f32(from_vector.clone()), as_f32(from_list));
            let non_zero = from_vector.iter().filter(|x| **x != 0.0).count();
            match kind {
                Value::String(k) if k == "sparse" => assert_eq!(non_zero, 1),
                Value::String(k) if k == "zero" => assert_eq!(non_zero, 0),
                _ => {}
            }
        }
        assert_json_round_trip(&result);
    }
}

fn single_row_of(result: &ResultSet, index: usize) -> BTreeMap<&str, &Value> {
    result
        .columns
        .iter()
        .map(|c| c.name.as_str())
        .zip(&result.rows[index])
        .collect()
}

#[test]
fn uuid_text_matches_the_engine() {
    let db = Database::open(":memory:").expect("open :memory:");
    let mut conn = db.connect().expect("connect");
    let result = run(&mut conn, &format!("RETURN uuid('{UUID_TEXT}') AS id"));
    let expected: Uuid = UUID_TEXT.parse().expect("a UUID");
    assert_eq!(result.rows, [[Value::Uuid(expected)]]);
    assert_eq!(expected.to_string(), UUID_TEXT);
}
