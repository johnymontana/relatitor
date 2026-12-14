use std::cmp::Ordering;

use super::*;
use crate::graph::GraphModel;
use crate::result::{
    ColumnType, Date, DateTime, Duration, LocalDateTime, LocalTime, Map, Node, Path, Point,
    QueryKind, Relationship, ResultSet, Time, Timings, Uuid, Value, Vector, VectorCoordinateType,
    VectorCoordinates,
};

fn time(hour: u8, minute: u8, second: u8, nanosecond: u32) -> LocalTime {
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

fn person(id: i64, name: &str) -> Node {
    let mut properties = Map::new();
    properties.insert("name".into(), Value::String(name.into()));
    Node {
        id,
        labels: vec!["Person".into()],
        properties,
    }
}

/// One value of every type, as the app's `value_view::samples()` has them,
/// with the text `relate query --csv` writes for each (checked against the CLI
/// v1.6.0 by hand, and by `tests/table_export.rs` when the CLI is installed).
fn samples() -> Vec<(Value, &'static str)> {
    let mut ada_props = Map::new();
    ada_props.insert("born".into(), Value::Date(date(1815, 12, 10)));
    ada_props.insert("name".into(), Value::String("Ada Lovelace".into()));
    ada_props.insert("papers".into(), Value::Integer(3));
    let ada = Node {
        id: 1,
        labels: vec!["Person".into()],
        properties: ada_props,
    };
    let lisbon_point = Point {
        srid: Point::SRID_WGS84,
        x: -9.1393,
        y: 38.7223,
        z: None,
    };
    let mut lisbon_props = Map::new();
    lisbon_props.insert("location".into(), Value::Point(lisbon_point));
    lisbon_props.insert("name".into(), Value::String("Lisbon".into()));
    let lisbon = Node {
        id: 2,
        labels: vec!["City".into(), "Capital".into()],
        properties: lisbon_props,
    };
    let mut since = Map::new();
    since.insert("since".into(), Value::Integer(1833));
    let visited = Relationship {
        id: 10,
        start: 1,
        end: 2,
        rel_type: "VISITED".into(),
        properties: since,
    };
    let mut map = Map::new();
    map.insert("city".into(), Value::String("Tokyo".into()));
    map.insert("population".into(), Value::Integer(13_960_000));
    map.insert(
        "tags".into(),
        Value::List(vec![Value::String("capital".into())]),
    );
    let d = date(2026, 12, 11);
    vec![
        (Value::Null, ""),
        (Value::Boolean(true), "true"),
        (Value::Integer(9_007_199_254_740_993), "9007199254740993"),
        (Value::Integer(-5), "-5"),
        (Value::Float(0.1 + 0.2), "0.30000000000000004"),
        (Value::Float(1.0), "1.0"),
        (Value::Float(-0.0), "-0.0"),
        (Value::Float(1e-7), "0.0000001"),
        (Value::Float(f64::NAN), "NaN"),
        (Value::Float(f64::INFINITY), "Inf"),
        (Value::Float(f64::NEG_INFINITY), "-Inf"),
        (Value::String("Ada Lovelace".into()), "Ada Lovelace"),
        (Value::String("a\"b,c".into()), "a\"b,c"),
        (Value::String("line1\nline2".into()), "line1\nline2"),
        (Value::Bytes(vec![0, 1, 0xab, 0xff]), "[0, 1, 171, 255]"),
        (
            Value::List(vec![
                Value::Integer(1),
                Value::Float(2.5),
                Value::String("x".into()),
                Value::Null,
            ]),
            "[1, 2.5, \"x\", null]",
        ),
        (
            Value::Map(map),
            "{city: \"Tokyo\", population: 13960000, tags: [\"capital\"]}",
        ),
        (
            Value::Node(ada.clone()),
            "(:Person {born: 1815-12-10, name: \"Ada Lovelace\", papers: 3})",
        ),
        (
            Value::Node(Node {
                id: 3,
                labels: vec!["A".into(), "B".into()],
                properties: Map::new(),
            }),
            "(:A:B)",
        ),
        (
            Value::Relationship(visited.clone()),
            "[:VISITED {since: 1833}]",
        ),
        (
            Value::Path(Path {
                nodes: vec![ada, lisbon],
                relationships: vec![visited],
            }),
            "(:Person {born: 1815-12-10, name: \"Ada Lovelace\", papers: 3})-[:VISITED {since: 1833}]-(:City:Capital {location: point({srid: 4326, x: -9.1393, y: 38.7223}), name: \"Lisbon\"})",
        ),
        (
            Value::Point(lisbon_point),
            "point({srid: 4326, x: -9.1393, y: 38.7223})",
        ),
        (
            Value::Point(Point {
                srid: Point::SRID_WGS84_3D,
                x: 1.5,
                y: 2.5,
                z: Some(40.),
            }),
            "point({srid: 4979, x: 1.5, y: 2.5, z: 40})",
        ),
        (
            Value::Point(Point {
                srid: Point::SRID_CARTESIAN,
                x: 3.,
                y: 4.5,
                z: None,
            }),
            "point({srid: 7203, x: 3, y: 4.5})",
        ),
        (Value::Date(d), "2026-12-11"),
        (
            Value::Time(Time {
                time: time(14, 3, 5, 0),
                offset_seconds: 3600,
            }),
            "14:03:05+01:00",
        ),
        (
            Value::Time(Time {
                time: time(14, 3, 0, 0),
                offset_seconds: 0,
            }),
            "14:03Z",
        ),
        (Value::LocalTime(time(9, 30, 0, 0)), "09:30"),
        (Value::LocalTime(time(9, 30, 0, 500_000_000)), "09:30:00.5"),
        (
            Value::LocalDateTime(LocalDateTime {
                date: d,
                time: time(14, 3, 0, 0),
            }),
            "2026-12-11T14:03:00",
        ),
        (
            Value::DateTime(DateTime {
                date: d,
                time: time(14, 3, 0, 0),
                offset_seconds: 0,
                zone: Some("Europe/Lisbon".into()),
            }),
            "2026-12-11T14:03:00Z[Europe/Lisbon]",
        ),
        (
            Value::DateTime(DateTime {
                date: date(2026, 7, 11),
                time: time(14, 3, 0, 123_000_000),
                offset_seconds: 7200,
                zone: Some("+02:00".into()),
            }),
            "2026-07-11T14:03:00.123+02:00",
        ),
        (
            Value::Duration(Duration::from_nanos(
                14,
                3,
                (4 * 3600 + 5 * 60 + 6) * 1_000_000_000 + 500_000_000,
            )),
            "P1Y2M3DT4H5M6.5S",
        ),
        (
            Value::Vector(Vector::float32(&[0.12, -0.5, 0.33])),
            "vector([0.11999999731779099, -0.5, 0.33000001311302185], 3, FLOAT32 NOT NULL)",
        ),
        (
            Value::Vector(Vector {
                coordinate_type: VectorCoordinateType::Float64,
                coordinates: VectorCoordinates::Float(vec![1.0, 2.0]),
            }),
            "vector([1.0, 2.0], 2, FLOAT NOT NULL)",
        ),
        (
            Value::Vector(Vector {
                coordinate_type: VectorCoordinateType::Integer8,
                coordinates: VectorCoordinates::Integer(vec![1, 2]),
            }),
            "vector([1, 2], 2, INTEGER8 NOT NULL)",
        ),
        (
            Value::Uuid(Uuid(0x123e4567_e89b_12d3_a456_426614174000)),
            "123e4567-e89b-12d3-a456-426614174000",
        ),
    ]
}

/// A result with one column per sample and one row.
fn wide(values: &[Value]) -> ResultSet {
    ResultSet {
        columns: values
            .iter()
            .enumerate()
            .map(|(i, v)| Column {
                name: format!("c{i}"),
                column_type: ColumnType::from_name(v.type_name()),
            })
            .collect(),
        rows: vec![values.to_vec()],
        truncated: false,
        kept_rows: 1,
        total_rows: 1,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

/// A result with one column, `v`, and one row per value.
fn tall(values: Vec<Value>) -> ResultSet {
    let n = values.len() as u64;
    ResultSet {
        columns: vec![Column {
            name: "v".into(),
            column_type: ColumnType::Any,
        }],
        rows: values.into_iter().map(|v| vec![v]).collect(),
        truncated: false,
        kept_rows: n,
        total_rows: n,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

#[test]
fn every_value_has_the_cli_cell_text() {
    let samples = samples();
    let mut variants = std::collections::BTreeSet::new();
    for (value, expected) in &samples {
        assert_eq!(cell_text(value), *expected, "{}", value.type_name());
        variants.insert(value.type_name());
    }
    // Every Value variant is covered.
    assert_eq!(variants.len(), 20, "{variants:?}");
}

#[test]
fn integers_and_floats_sort_together_exactly_and_null_is_last() {
    use Value::{Float, Integer, Null};
    assert_eq!(compare_values(&Integer(1), &Float(1.5)), Ordering::Less);
    assert_eq!(compare_values(&Float(2.0), &Integer(2)), Ordering::Equal);
    assert_eq!(compare_values(&Float(-0.5), &Integer(0)), Ordering::Less);
    assert_eq!(compare_values(&Integer(-1), &Float(-0.5)), Ordering::Less);
    // 2^53 + 1 is more than 2^53 as a float, though it rounds to it.
    let big = 9_007_199_254_740_993_i64;
    assert_eq!(
        compare_values(&Integer(big), &Float(9_007_199_254_740_992.0)),
        Ordering::Greater
    );
    assert_eq!(
        compare_values(&Integer(i64::MAX), &Float(1e19)),
        Ordering::Less
    );
    assert_eq!(
        compare_values(&Integer(i64::MIN), &Float(-1e19)),
        Ordering::Greater
    );
    // NaN after every number, and equal to itself.
    assert_eq!(
        compare_values(&Float(f64::NAN), &Float(f64::INFINITY)),
        Ordering::Greater
    );
    assert_eq!(
        compare_values(&Integer(i64::MAX), &Float(f64::NAN)),
        Ordering::Less
    );
    assert_eq!(
        compare_values(&Float(f64::NAN), &Float(f64::NAN)),
        Ordering::Equal
    );
    // Null after everything.
    assert_eq!(compare_values(&Null, &Float(f64::NAN)), Ordering::Greater);
    assert_eq!(
        compare_values(&Null, &Value::String("z".into())),
        Ordering::Greater
    );
    assert_eq!(compare_values(&Null, &Null), Ordering::Equal);
    // Groups: numbers, then text, then booleans.
    assert_eq!(
        compare_values(&Integer(99), &Value::String("0".into())),
        Ordering::Less
    );
    assert_eq!(
        compare_values(&Value::String("z".into()), &Value::Boolean(false)),
        Ordering::Less
    );
}

#[test]
fn the_order_is_total_over_every_sample() {
    let values: Vec<Value> = samples().into_iter().map(|(v, _)| v).collect();
    for a in &values {
        assert_eq!(
            compare_values(a, a),
            Ordering::Equal,
            "{a:?} against itself"
        );
        for b in &values {
            let ab = compare_values(a, b);
            assert_eq!(ab, compare_values(b, a).reverse(), "{a:?} against {b:?}");
            for c in &values {
                if ab != Ordering::Greater && compare_values(b, c) != Ordering::Greater {
                    assert_ne!(
                        compare_values(a, c),
                        Ordering::Greater,
                        "{a:?} <= {b:?} <= {c:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn zoned_times_and_datetimes_sort_by_the_instant() {
    let at = |hour, offset_seconds| {
        Value::Time(Time {
            time: time(hour, 0, 0, 0),
            offset_seconds,
        })
    };
    // 10:00+02:00 is 08:00Z, before 09:00Z.
    assert_eq!(compare_values(&at(10, 7200), &at(9, 0)), Ordering::Less);
    let dt = |day, hour, offset_seconds| {
        Value::DateTime(DateTime {
            date: date(2026, 1, day),
            time: time(hour, 0, 0, 0),
            offset_seconds,
            zone: None,
        })
    };
    // 2026-01-02T01:00+09:00 is 2026-01-01T16:00Z.
    assert_eq!(
        compare_values(&dt(2, 1, 9 * 3600), &dt(1, 17, 0)),
        Ordering::Less
    );
    assert_eq!(
        compare_values(&dt(1, 9, 3600), &dt(1, 8, 0)),
        Ordering::Equal
    );
    assert_eq!(days_from_civil(&date(1970, 1, 1)), 0);
    assert_eq!(days_from_civil(&date(2000, 3, 1)), 11_017);
    assert_eq!(days_from_civil(&date(1969, 12, 31)), -1);
}

#[test]
fn sorting_is_stable_both_ways_with_null_last() {
    let rows: Vec<Vec<Value>> = [
        (Value::Integer(2), "a"),
        (Value::Null, "b"),
        (Value::Float(1.5), "c"),
        (Value::Integer(2), "d"),
        (Value::Integer(1), "e"),
        (Value::Null, "f"),
    ]
    .into_iter()
    .map(|(v, tag)| vec![v, Value::String(tag.into())])
    .collect();
    assert_eq!(
        sorted_order(&rows, 0, SortDirection::Ascending),
        [4, 2, 0, 3, 1, 5]
    );
    assert_eq!(
        sorted_order(&rows, 0, SortDirection::Descending),
        [0, 3, 2, 4, 1, 5]
    );
    // A column past the end sorts every row as null: the order is kept.
    assert_eq!(
        sorted_order(&rows, 9, SortDirection::Descending),
        [0, 1, 2, 3, 4, 5]
    );
    assert_eq!(
        sorted_order(&[], 0, SortDirection::Ascending),
        Vec::<usize>::new()
    );
    assert_eq!(
        SortDirection::Ascending.reversed(),
        SortDirection::Descending
    );
}

#[test]
fn tsv_writes_every_value_and_escapes_tabs_and_newlines() {
    let values: Vec<Value> = samples().into_iter().map(|(v, _)| v).collect();
    let result = tall(values.clone());
    let order: Vec<usize> = (0..values.len()).collect();
    let tsv = to_tsv(&result.rows, &order, None);
    let lines: Vec<&str> = tsv.split_terminator('\n').collect();
    assert_eq!(lines.len(), values.len());
    for ((_, expected), line) in samples().iter().zip(&lines) {
        assert_eq!(*line, expected.replace('\n', "\\n"));
    }
    assert!(tsv.ends_with('\n'));

    let rows = vec![
        vec![Value::String("a\tb".into()), Value::String("c\nd".into())],
        vec![Value::Integer(1), Value::Null],
    ];
    assert_eq!(to_tsv(&rows, &[1, 0], None), "1\t\na\\tb\tc\\nd\n");
    assert_eq!(to_tsv(&rows, &[0], Some(&[1])), "c\\nd\n");
    assert_eq!(to_tsv(&rows, &[5], None), "");
    let result = ResultSet {
        columns: vec![
            Column {
                name: "a".into(),
                column_type: ColumnType::String,
            },
            Column {
                name: "b".into(),
                column_type: ColumnType::String,
            },
        ],
        ..tall(Vec::new())
    };
    assert_eq!(tsv_header(&result, None), "a\tb\n");
    assert_eq!(tsv_header(&result, Some(&[1])), "b\n");
}

#[test]
fn csv_quotes_commas_quotes_and_newlines_and_guards_formulas() {
    assert_eq!(csv_field("plain"), "plain");
    assert_eq!(csv_field("a,b"), "\"a,b\"");
    assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
    assert_eq!(csv_field("two\nlines"), "\"two\nlines\"");
    assert_eq!(csv_field("tab\there"), "tab\\there");
    assert_eq!(csv_field("-5"), "'-5");
    assert_eq!(csv_field("=SUM(1)"), "'=SUM(1)");
    assert_eq!(csv_field("+x"), "'+x");
    assert_eq!(csv_field("@x"), "'@x");
    assert_eq!(csv_field("\rx"), "\"'\rx\"");
    assert_eq!(csv_field(" =x"), " =x");
    assert_eq!(csv_field(""), "");

    let values: Vec<Value> = samples().into_iter().map(|(v, _)| v).collect();
    let result = wide(&values);
    let csv = to_csv(&result, &[0]);
    let mut lines = csv.splitn(2, '\n');
    let header = lines.next().unwrap();
    assert_eq!(header.split(',').count(), values.len());
    let row = lines.next().unwrap();
    assert!(row.ends_with('\n') && !row.contains('\r'));
    // Each field, read back with RFC 4180 rules and the guard taken off, is the
    // cell text.
    let fields = read_csv_row(row.trim_end_matches('\n'));
    assert_eq!(fields.len(), values.len());
    for ((value, expected), field) in samples().iter().zip(&fields) {
        let unguarded = field.strip_prefix('\'').unwrap_or(field);
        assert_eq!(unguarded, *expected, "{}", value.type_name());
    }
    // Rows follow the order given, after a header of names.
    let result = tall(vec![Value::Integer(1), Value::String("a,b".into())]);
    assert_eq!(to_csv(&result, &[1, 0]), "v\n\"a,b\"\n1\n");
    assert_eq!(to_csv(&tall(Vec::new()), &[]), "v\n");
}

/// Splits one CSV line into fields, RFC 4180 style.
fn read_csv_row(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (false, '"') => quoted = true,
            (false, ',') => fields.push(std::mem::take(&mut field)),
            (_, c) => field.push(c),
        }
    }
    fields.push(field);
    fields
}

#[test]
fn json_keys_rows_by_column_and_keeps_types() {
    let values: Vec<Value> = samples().into_iter().map(|(v, _)| v).collect();
    let result = wide(&values);
    let json = to_json(&result, &[0]);
    let rows = json.as_array().expect("an array");
    assert_eq!(rows.len(), 1);
    let row = rows[0].as_object().expect("an object");
    assert_eq!(row.len(), values.len());
    for (i, value) in values.iter().enumerate() {
        let cell = &row[&format!("c{i}")];
        assert_eq!(cell["type"], value.type_name());
        let back: Value = serde_json::from_value(cell.clone()).expect("reads back");
        match (value, &back) {
            (Value::Float(a), Value::Float(b)) if a.is_nan() => assert!(b.is_nan()),
            _ => assert_eq!(&back, value),
        }
    }
    let result = tall(vec![Value::Integer(1), Value::Integer(2)]);
    assert_eq!(
        to_json(&result, &[1, 0]),
        serde_json::json!([
            {"v": {"type": "INTEGER", "value": 2}},
            {"v": {"type": "INTEGER", "value": 1}},
        ])
    );
}

#[test]
fn the_copy_note_says_only_the_kept_rows_are_included() {
    let mut result = tall((0..1000).map(Value::Integer).collect());
    assert_eq!(copy_note(&result), None);
    result.truncated = true;
    result.total_rows = 52_310;
    let note = copy_note(&result).expect("a note");
    assert_eq!(
        note,
        "Copy and export include the 1,000 rows kept, not all 52,310."
    );
    assert!(!note.to_lowercase().contains("protect"));
}

#[test]
fn default_widths_stay_in_bounds_and_follow_the_cells() {
    let narrow = tall(vec![Value::Integer(1)]);
    assert_eq!(default_widths(&narrow, None), [MIN_COLUMN_WIDTH]);
    let long = tall(vec![Value::String("x".repeat(10_000))]);
    assert_eq!(default_widths(&long, None), [MAX_COLUMN_WIDTH]);
    let middling = tall(vec![Value::String("Ada Lovelace, Countess".into())]);
    let width = default_widths(&middling, None)[0];
    assert!(
        width > MIN_COLUMN_WIDTH && width < MAX_COLUMN_WIDTH,
        "{width}"
    );
    // A long cell past the sample is not read.
    let mut values: Vec<Value> = (0..WIDTH_SAMPLE_ROWS).map(|_| Value::Integer(1)).collect();
    values.push(Value::String("x".repeat(200)));
    assert_eq!(default_widths(&tall(values), None), [MIN_COLUMN_WIDTH]);
    // A long name widens the column; so does its type.
    let column = Column {
        name: "a_rather_long_column_name".into(),
        column_type: ColumnType::Integer,
    };
    assert!(default_width(&column, 0, &[], None) > MIN_COLUMN_WIDTH);
}

#[test]
fn a_zoned_datetime_is_sized_for_the_clock_the_cell_shows() {
    let result = tall(vec![Value::DateTime(DateTime {
        date: date(2026, 12, 31),
        time: time(23, 30, 0, 0),
        offset_seconds: -3 * 3600,
        zone: Some("America/Argentina/Buenos_Aires".into()),
    })]);
    let shown = "1 Jan 2027, 11:30 +09:00";
    assert_eq!(
        default_widths(&result, Some(Tz::Asia__Tokyo)),
        [shown.len() as f32 * CHAR_WIDTH + CELL_EXTRA]
    );
    // Without a device zone the cell includes the long stored zone name.
    assert_eq!(default_widths(&result, None), [MAX_COLUMN_WIDTH]);
}

#[test]
fn the_device_zone_does_not_change_other_cell_estimates() {
    for (value, _) in samples() {
        if !matches!(value, Value::DateTime(_)) {
            assert_eq!(
                display_chars(&value, Some(Tz::Asia__Tokyo)),
                display_chars(&value, None),
                "{}",
                value.type_name()
            );
        }
    }
}

#[test]
fn a_header_has_room_for_its_name_its_type_and_the_sort_mark() {
    let room = HEADER_PADDING + SORT_MARK_ROOM;
    // The type is the wider line.
    let r = header_width("r", &ColumnType::Relationship);
    assert!(r >= 12. * HEADER_TYPE_CHAR_WIDTH + room, "{r}");
    let n = header_width("n", &ColumnType::Integer);
    assert!(n >= 7. * HEADER_TYPE_CHAR_WIDTH + room, "{n}");
    assert!(n < r);
    // The name is the wider line.
    let long = header_width("a_rather_long_column_name", &ColumnType::Integer);
    assert!(long >= 25. * HEADER_TITLE_CHAR_WIDTH + room, "{long}");
    // An unknown type counts its characters, not its bytes.
    let other = header_width("x", &ColumnType::Other("ÉÉÉÉÉÉÉÉÉÉÉÉ".into()));
    assert_eq!(other, r);

    // The default width is never below the header's, up to the maximum.
    let cases = [
        ("r", ColumnType::Relationship, Value::Integer(1)),
        ("n", ColumnType::Integer, Value::Integer(1)),
        ("d", ColumnType::Duration, Value::Null),
        ("when", ColumnType::DateTime, Value::Null),
        ("a_rather_long_column_name", ColumnType::String, Value::Null),
        (
            "a_name_much_too_long_to_fit_in_the_widest_default_column_at_all",
            ColumnType::String,
            Value::Null,
        ),
    ];
    for (name, column_type, value) in cases {
        let needed = header_width(name, &column_type).min(MAX_COLUMN_WIDTH);
        let column = Column {
            name: name.into(),
            column_type,
        };
        let width = default_width(&column, 0, &[vec![value]], None);
        assert!(width >= needed, "{name}: {width} < {needed}");
        assert!((MIN_COLUMN_WIDTH..=MAX_COLUMN_WIDTH).contains(&width));
    }
}

#[test]
fn label_slots_match_the_graph_view() {
    let mut company = person(5, "Acme");
    company.labels = vec!["Company".into()];
    let rows = vec![
        vec![Value::Node(person(1, "Ada")), Value::Node(company.clone())],
        vec![Value::Node(person(2, "Grace")), Value::Node(company)],
        vec![Value::Node(person(3, "Alan")), Value::Null],
    ];
    let result = ResultSet {
        rows,
        ..tall(Vec::new())
    };
    let slots = label_slots(&result);
    let model = GraphModel::from_result(&result.graph());
    for node in model.nodes() {
        assert_eq!(slot_of(&slots, &node.labels), node.slot, "{}", node.id);
    }
    assert_eq!(slot_of(&slots, &["Person".into()]), 0);
    assert_eq!(slot_of(&slots, &["Company".into()]), 1);
    assert_eq!(slot_of(&slots, &[]), LABEL_SLOTS);
    assert_eq!(slot_of(&slots, &["Unknown".into()]), LABEL_SLOTS);
}
