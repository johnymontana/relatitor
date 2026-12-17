use std::time::Duration;

use super::run::profiled;
use super::*;
use crate::result::{Node, Relationship, ResultSet, Value};
use crate::session::{Namespace, Params};
use crate::settings::Guardrails;

fn row(name: &str, kind: ParamKind, text: &str) -> ParamRow {
    ParamRow {
        name: name.into(),
        kind,
        text: text.into(),
    }
}

#[test]
fn parameter_names_are_distinct_in_order_of_first_use() {
    assert_eq!(
        parameter_names("MATCH (n) WHERE n.a = $b AND n.c = $a OR n.d = $b RETURN $0"),
        ["b", "a", "0"]
    );
    assert_eq!(
        parameter_names("RETURN $`my name`, $`my name`"),
        ["my name"]
    );
    assert!(parameter_names("RETURN 1").is_empty());
}

#[test]
fn parameter_names_ignore_strings_and_comments() {
    let statement = "// uses $commented\nRETURN '$quoted', \"$double\" /* $block */, $real";
    assert_eq!(parameter_names(statement), ["real"]);
}

#[test]
fn missing_parameters_are_the_ones_without_a_value() {
    let params = Params::from([("a".to_owned(), Value::Integer(1))]);
    assert_eq!(
        missing_parameters("RETURN $a, $b, $c, $b", &params),
        ["b", "c"]
    );
}

#[test]
fn each_kind_parses_its_text() {
    assert_eq!(
        parse_param(ParamKind::String, " Ada "),
        Ok(Value::String(" Ada ".into()))
    );
    assert_eq!(
        parse_param(ParamKind::Integer, " -42 "),
        Ok(Value::Integer(-42))
    );
    assert_eq!(
        parse_param(ParamKind::Integer, "4.2"),
        Err(ParamError::NotAnInteger)
    );
    assert_eq!(parse_param(ParamKind::Float, "3.5"), Ok(Value::Float(3.5)));
    assert_eq!(parse_param(ParamKind::Float, "2"), Ok(Value::Float(2.0)));
    assert_eq!(
        parse_param(ParamKind::Float, "abc"),
        Err(ParamError::NotANumber)
    );
    assert_eq!(
        parse_param(ParamKind::Float, "inf"),
        Err(ParamError::NotANumber)
    );
    assert_eq!(
        parse_param(ParamKind::Boolean, "TRUE"),
        Ok(Value::Boolean(true))
    );
    assert_eq!(
        parse_param(ParamKind::Boolean, "yes"),
        Err(ParamError::NotABoolean)
    );
    assert_eq!(parse_param(ParamKind::Null, "anything"), Ok(Value::Null));
    assert_eq!(
        parse_param(ParamKind::Json, r#"[1, 2.5, "x", true, null]"#),
        Ok(Value::List(vec![
            Value::Integer(1),
            Value::Float(2.5),
            Value::String("x".into()),
            Value::Boolean(true),
            Value::Null,
        ]))
    );
    let Ok(Value::Map(map)) = parse_param(ParamKind::Json, r#"{"name": "Ada", "age": 36}"#) else {
        panic!("a JSON object is a map");
    };
    assert_eq!(map["name"], Value::String("Ada".into()));
    assert_eq!(map["age"], Value::Integer(36));
    assert!(matches!(
        parse_param(ParamKind::Json, "[1,"),
        Err(ParamError::BadJson(_))
    ));
}

#[test]
fn rows_become_params_and_bad_rows_are_named() {
    let params = params_from_rows(&[
        row("$name", ParamKind::String, "Ada"),
        row(" limit ", ParamKind::Integer, "10"),
        row("", ParamKind::String, ""),
    ])
    .unwrap();
    assert_eq!(params.len(), 2);
    assert_eq!(params["name"], Value::String("Ada".into()));
    assert_eq!(params["limit"], Value::Integer(10));

    assert_eq!(
        params_from_rows(&[
            row("a", ParamKind::String, "x"),
            row("$a", ParamKind::String, "y"),
        ]),
        Err((1, ParamError::DuplicateName("a".into())))
    );
    assert_eq!(
        params_from_rows(&[row(" ", ParamKind::String, "value")]),
        Err((0, ParamError::EmptyName))
    );
    assert_eq!(
        params_from_rows(&[
            row("a", ParamKind::String, "x"),
            row("b", ParamKind::Integer, "x"),
        ]),
        Err((1, ParamError::NotAnInteger))
    );
}

#[test]
fn an_empty_value_is_no_value() {
    let params = params_from_rows(&[
        row("x", ParamKind::String, ""),
        row("n", ParamKind::Null, ""),
        row("s", ParamKind::Json, r#""""#),
    ])
    .unwrap();
    assert!(!params.contains_key("x"));
    assert_eq!(params["n"], Value::Null);
    assert_eq!(params["s"], Value::String(String::new()));
    assert_eq!(missing_parameters("RETURN $x, $n", &params), ["x"]);
    // An empty row still counts for duplicates.
    assert_eq!(
        params_from_rows(&[
            row("a", ParamKind::String, ""),
            row("a", ParamKind::String, "y"),
        ]),
        Err((1, ParamError::DuplicateName("a".into())))
    );
}

#[test]
fn a_timeout_is_required_and_bounded() {
    assert_eq!(parse_timeout(""), Err(GuardrailError::TimeoutRequired));
    assert_eq!(parse_timeout("  "), Err(GuardrailError::TimeoutRequired));
    assert_eq!(parse_timeout("0"), Err(GuardrailError::TimeoutRequired));
    assert_eq!(parse_timeout("0 s"), Err(GuardrailError::TimeoutRequired));
    assert_eq!(parse_timeout("45"), Ok(Duration::from_secs(45)));
    assert_eq!(parse_timeout("45 s"), Ok(Duration::from_secs(45)));
    assert_eq!(parse_timeout("45s"), Ok(Duration::from_secs(45)));
    assert_eq!(parse_timeout("2 min"), Ok(Duration::from_secs(120)));
    assert_eq!(parse_timeout("1 h"), Ok(Duration::from_secs(3600)));
    assert_eq!(parse_timeout("500 ms"), Ok(Duration::from_millis(500)));
    assert_eq!(parse_timeout("2 h"), Err(GuardrailError::TooLong));
    assert_eq!(
        parse_timeout("99999999999999999999999"),
        Err(GuardrailError::TooLong)
    );
    assert_eq!(parse_timeout("soon"), Err(GuardrailError::NotADuration));
    assert_eq!(parse_timeout("5 days"), Err(GuardrailError::NotADuration));
    assert_eq!(parse_timeout("-5"), Err(GuardrailError::NotADuration));
}

#[test]
fn a_row_limit_is_required_and_bounded() {
    assert_eq!(parse_row_limit("1000"), Ok(1000));
    assert_eq!(parse_row_limit("52,310"), Ok(52_310));
    assert_eq!(parse_row_limit(" 10 000 "), Ok(10_000));
    assert_eq!(parse_row_limit(""), Err(GuardrailError::RowLimitRequired));
    assert_eq!(parse_row_limit("0"), Err(GuardrailError::RowLimitRequired));
    assert_eq!(parse_row_limit("1.5"), Err(GuardrailError::NotACount));
    assert_eq!(parse_row_limit("-3"), Err(GuardrailError::NotACount));
    assert_eq!(
        parse_row_limit("1,000,001"),
        Err(GuardrailError::TooManyRows)
    );
}

#[test]
fn the_defaults_always_have_a_timeout_and_a_row_limit() {
    let g = QueryGuardrails::from_defaults(&Guardrails::default());
    assert_eq!(g.timeout, Duration::from_secs(30));
    assert_eq!(g.row_limit, RowLimit::First(1000));
    assert_eq!(g.row_limit, RowLimit::DEFAULT);
    assert_eq!(g.namespace, Namespace::Data);

    let zero = QueryGuardrails::from_defaults(&Guardrails {
        timeout_secs: 0,
        safe_mode: false,
        row_limit: 0,
    });
    assert_eq!(zero.timeout, Duration::from_secs(30));
    assert_eq!(zero.row_limit, RowLimit::First(1000));

    let huge = QueryGuardrails::from_defaults(&Guardrails {
        timeout_secs: u32::MAX,
        safe_mode: true,
        row_limit: u32::MAX,
    });
    assert_eq!(huge.timeout, MAX_TIMEOUT);
    assert_eq!(huge.row_limit, RowLimit::First(MAX_ROW_LIMIT));
}

#[test]
fn run_options_always_carry_a_timeout() {
    let g = QueryGuardrails::default();
    let options = g.run_options();
    assert_eq!(options.timeout, Some(Duration::from_secs(30)));
    assert_eq!(options.row_limit, Some(1000));
    assert_eq!(options.safe_mode, None);
    let g = g.with_namespace(Namespace::System);
    assert_eq!(g.run_options().namespace, Namespace::System);
}

#[test]
fn the_timeout_cannot_be_removed() {
    let g = QueryGuardrails::default();
    assert_eq!(
        g.with_timeout(Duration::ZERO),
        Err(GuardrailError::TimeoutRequired)
    );
    assert_eq!(
        g.with_timeout(MAX_TIMEOUT + Duration::from_secs(1)),
        Err(GuardrailError::TooLong)
    );
    assert_eq!(
        g.with_timeout(Duration::from_secs(5)).unwrap().timeout,
        Duration::from_secs(5)
    );
    assert_eq!(
        g.with_row_limit(RowLimit::First(0)),
        Err(GuardrailError::RowLimitRequired)
    );
    assert_eq!(
        g.with_row_limit(RowLimit::First(10)).unwrap().row_limit,
        RowLimit::First(10)
    );
}

#[test]
fn all_rows_keeps_every_row_and_keeps_the_timeout() {
    assert_eq!(RowLimit::First(5).kept(), Some(5));
    assert_eq!(RowLimit::All.kept(), None);

    let g = QueryGuardrails::default()
        .with_row_limit(RowLimit::All)
        .expect("All rows is always allowed");
    assert_eq!(g.row_limit, RowLimit::All);
    let options = g.run_options();
    assert_eq!(options.row_limit, None, "no row is dropped");
    assert_eq!(options.timeout, Some(Duration::from_secs(30)));
    // The timeout stays on and can still change, but never go.
    let g = g.with_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(g.run_options().timeout, Some(Duration::from_secs(5)));
    assert_eq!(
        g.with_timeout(Duration::ZERO),
        Err(GuardrailError::TimeoutRequired)
    );

    // The first N rows is still bounded on both sides.
    assert_eq!(
        g.with_row_limit(RowLimit::First(0)),
        Err(GuardrailError::RowLimitRequired)
    );
    assert_eq!(
        g.with_row_limit(RowLimit::First(MAX_ROW_LIMIT + 1)),
        Err(GuardrailError::TooManyRows)
    );
    assert_eq!(
        g.with_row_limit(RowLimit::First(MAX_ROW_LIMIT))
            .unwrap()
            .row_limit,
        RowLimit::First(MAX_ROW_LIMIT)
    );
    // Typed entry still caps at the largest N; "all" is a button, not text.
    assert_eq!(parse_row_limit("all"), Err(GuardrailError::NotACount));
    assert_eq!(row_limit_label(RowLimit::All), "Show all rows");
}

#[test]
fn the_presets_are_allowed() {
    for d in TIMEOUT_PRESETS {
        assert_eq!(
            QueryGuardrails::default().with_timeout(d).unwrap().timeout,
            d
        );
    }
    for n in ROW_LIMIT_PRESETS {
        assert_eq!(
            QueryGuardrails::default()
                .with_row_limit(RowLimit::First(n))
                .unwrap()
                .row_limit,
            RowLimit::First(n)
        );
    }
}

#[test]
fn labels_read_as_the_design_writes_them() {
    assert_eq!(timeout_label(Duration::from_secs(30)), "Timeout 30 s");
    assert_eq!(timeout_label(Duration::from_secs(60)), "Timeout 1 min");
    assert_eq!(timeout_label(Duration::from_secs(90)), "Timeout 90 s");
    assert_eq!(timeout_label(Duration::from_secs(3600)), "Timeout 1 h");
    assert_eq!(timeout_label(Duration::from_millis(50)), "Timeout 50 ms");
    assert_eq!(
        row_limit_label(RowLimit::First(1000)),
        "Show first 1,000 rows"
    );
    assert_eq!(row_limit_label(RowLimit::First(1)), "Show first 1 row");
    assert_eq!(row_limit_label(RowLimit::All), "Show all rows");
}

fn node(id: i64) -> Value {
    Value::Node(Node {
        id,
        labels: vec!["Person".into()],
        properties: Default::default(),
    })
}

fn rel(id: i64, start: i64, end: i64) -> Value {
    Value::Relationship(Relationship {
        id,
        start,
        end,
        rel_type: "KNOWS".into(),
        properties: Default::default(),
    })
}

fn result(rows: Vec<Vec<Value>>, total: u64) -> ResultSet {
    let kept = rows.len() as u64;
    ResultSet {
        columns: Vec::new(),
        rows,
        truncated: total > kept,
        kept_rows: kept,
        total_rows: total,
        query_kind: crate::result::QueryKind::Read,
        timings: Default::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

#[test]
fn last_result_compares_typed_inputs_including_invalid_edits() {
    let request = QueryRequest {
        statement: "RETURN $x".into(),
        params: Params::from([("x".into(), Value::Integer(3))]),
        kind: RunKind::Run,
        options: QueryGuardrails::default().run_options(),
    };
    let matches = |kind, text| {
        request.matches_editor("RETURN $x", &[row("$x", kind, text)], &request.options)
    };
    assert!(matches(ParamKind::Integer, " 3 "));
    assert!(!matches(ParamKind::String, "3"));
    assert!(!matches(ParamKind::Integer, "4"));
    assert!(!matches(ParamKind::Integer, "invalid"));
    assert!(!matches(ParamKind::Integer, ""));
}

#[test]
fn last_result_retains_one_success_across_failures_until_replaced() {
    use crate::session::SessionError;
    use crate::shell::{DatabaseRef, ResultSlot, Workspace};

    let mut workspace = Workspace::new();
    let id = workspace.begin_open(DatabaseRef::from_path("/data/a"));
    let db = workspace.get_mut(id).unwrap();
    let request = QueryRequest {
        statement: "RETURN 1".into(),
        params: Params::new(),
        kind: RunKind::Run,
        options: QueryGuardrails::default().run_options(),
    };
    let ready = ResultSlot::Ready(Box::new(QueryResult {
        request: request.clone(),
        output: QueryOutput::Rows(result(vec![vec![Value::Integer(1)]], 1)),
        took: Duration::from_millis(12),
        snapshot_at: std::time::SystemTime::now(),
    }));
    let failed = |text: &str| {
        ResultSlot::Failed(Box::new(QueryFailure {
            request: QueryRequest {
                statement: text.into(),
                ..request.clone()
            },
            error: SessionError::Cancelled,
            took: Duration::ZERO,
        }))
    };
    db.set_result(ready.clone());
    for statement in ["RETURN 2", "RETURN 3"] {
        db.set_result(failed(statement));
        assert_eq!(db.result(), &failed(statement));
        assert_eq!(db.displayed_result(), &ready);
    }
    db.clear_query_failure();
    assert_eq!(db.result(), &ready);
    db.set_result(failed("RETURN 4"));
    db.set_result(ResultSlot::Empty);
    assert_eq!(db.displayed_result(), &ResultSlot::Empty);
    db.set_result(failed("RETURN 5"));
    assert_eq!(db.displayed_result(), db.result());
}

#[test]
fn the_summary_counts_distinct_nodes_and_relationships() {
    let set = result(
        vec![
            vec![node(1), rel(10, 1, 2), node(2)],
            vec![node(1), rel(11, 1, 3), node(3)],
            vec![Value::List(vec![node(3)]), Value::Null, Value::Integer(1)],
        ],
        3,
    );
    let summary = ResultSummary::of(&set);
    assert_eq!(
        summary,
        ResultSummary {
            rows: 3,
            total_rows: 3,
            truncated: false,
            nodes: 3,
            relationships: 2,
        }
    );
    assert_eq!(
        status_line(&summary, Duration::from_millis(41)),
        "3 rows · 3 nodes · 2 relationships · 41 ms"
    );
    assert_eq!(truncation_note(&summary), None);
}

#[test]
fn the_truncation_note_says_what_is_shown() {
    let summary = ResultSummary {
        rows: 1000,
        total_rows: 52_310,
        truncated: true,
        nodes: 1,
        relationships: 0,
    };
    assert_eq!(
        truncation_note(&summary).as_deref(),
        Some("showing the first 1,000 of 52,310")
    );
    assert_eq!(
        status_line(&summary, Duration::from_millis(1250)),
        "1,000 rows · 1 node · 0 relationships · 1.2 s"
    );
    assert_eq!(took_text(Duration::from_secs(125)), "2 min 5 s");
}

/// ADR-0048: the row limit is a display limit. No word the app shows about it
/// or about a result calls it protection.
#[test]
fn no_label_calls_the_row_limit_protection() {
    let summary = ResultSummary {
        rows: 1000,
        total_rows: 52_310,
        truncated: true,
        nodes: 4,
        relationships: 3,
    };
    let mut texts = vec![
        status_line(&summary, Duration::from_millis(41)),
        truncation_note(&summary).unwrap(),
    ];
    texts.extend(
        ROW_LIMIT_PRESETS
            .iter()
            .map(|n| row_limit_label(RowLimit::First(*n))),
    );
    texts.push(row_limit_label(RowLimit::All));
    texts.extend(TIMEOUT_PRESETS.iter().map(|d| timeout_label(*d)));
    texts.extend(
        [
            GuardrailError::RowLimitRequired,
            GuardrailError::NotACount,
            GuardrailError::TooManyRows,
        ]
        .iter()
        .map(ToString::to_string),
    );
    for text in texts {
        let lower = text.to_lowercase();
        for word in ["protect", "memory", "safe"] {
            assert!(!lower.contains(word), "{text:?} says {word:?}");
        }
    }

    // The All rows line says "memory" on purpose: it names what bounds memory
    // then, the timeout, and still calls nothing protection or safe.
    let note = ALL_ROWS_NOTE.to_lowercase();
    assert!(note.contains("memory"), "{ALL_ROWS_NOTE:?}");
    assert!(note.contains("timeout"), "{ALL_ROWS_NOTE:?}");
    for word in ["protect", "safe"] {
        assert!(!note.contains(word), "{ALL_ROWS_NOTE:?} says {word:?}");
    }
}

#[test]
fn profiled_puts_profile_in_front_once() {
    assert_eq!(profiled("MATCH (n) RETURN n"), "PROFILE MATCH (n) RETURN n");
    assert_eq!(
        profiled("EXPLAIN MATCH (n) RETURN n"),
        "EXPLAIN MATCH (n) RETURN n"
    );
    assert_eq!(profiled("profile RETURN 1"), "profile RETURN 1");
    assert_eq!(
        profiled("// first\n  PROFILE RETURN 1"),
        "// first\n  PROFILE RETURN 1"
    );
    // A word that only starts like the keyword is not it.
    assert_eq!(profiled("RETURN 'EXPLAIN'"), "PROFILE RETURN 'EXPLAIN'");
    assert_eq!(profiled(""), "PROFILE ");
}

#[test]
fn check_reports_every_missing_parameter_for_every_kind() {
    for kind in RunKind::ALL {
        let request = QueryRequest {
            statement: "RETURN $x, $y".into(),
            params: Params::from([("y".to_owned(), Value::Integer(1))]),
            kind,
            options: QueryGuardrails::default().run_options(),
        };
        assert_eq!(
            check(&request),
            Err(MissingParameters(vec!["x".into()])),
            "{kind:?}"
        );
    }
    let ok = QueryRequest {
        statement: "RETURN '$x' AS text".into(),
        params: Params::new(),
        kind: RunKind::Run,
        options: QueryGuardrails::default().run_options(),
    };
    assert_eq!(check(&ok), Ok(()));
    assert_eq!(
        MissingParameters(vec!["x".into(), "y".into()]).to_string(),
        "The statement uses the parameters $x, $y with no value"
    );
}

#[test]
fn a_param_row_gives_its_value_back() {
    let values = [
        Value::Null,
        Value::Boolean(true),
        Value::Integer(-3),
        Value::Float(2.5),
        Value::Float(2.0),
        Value::String(" Ada ".into()),
        Value::List(vec![Value::Integer(1), Value::String("x".into())]),
        Value::Map([("k".to_owned(), Value::Float(1.5))].into()),
    ];
    for value in values {
        let row = param_row("p", &value);
        assert_eq!(row.name, "p");
        assert_eq!(
            parse_param(row.kind, &row.text),
            Ok(value.clone()),
            "{row:?}"
        );
    }
}

/// Dates, datetimes and durations as the engine gives them back: each gets
/// its own kind and reads back as the same value (issue #193).
#[test]
fn a_temporal_param_row_gives_its_value_back() {
    use crate::result::{Date, DateTime, Duration, LocalDateTime, LocalTime};
    let day = |year, month, day| Date { year, month, day };
    let noon = LocalTime {
        hour: 12,
        minute: 0,
        second: 0,
        nanosecond: 0,
    };
    let precise = LocalTime {
        hour: 23,
        minute: 59,
        second: 58,
        nanosecond: 123_456_789,
    };
    let zoned = |offset_seconds: i32, zone: Option<&str>| {
        Value::DateTime(DateTime {
            date: day(2024, 1, 15),
            time: noon,
            offset_seconds,
            zone: zone.map(str::to_owned),
        })
    };
    let mut cases = vec![
        (Value::Date(day(2024, 5, 1)), ParamKind::Date),
        (Value::Date(day(2024, 2, 29)), ParamKind::Date),
        (Value::Date(day(10_000, 1, 1)), ParamKind::Date),
        (Value::Date(day(-44, 3, 15)), ParamKind::Date),
        (Value::Date(day(-999_999_999, 1, 1)), ParamKind::Date),
        (
            Value::LocalDateTime(LocalDateTime {
                date: day(2024, 5, 1),
                time: precise,
            }),
            ParamKind::Datetime,
        ),
        (zoned(7200, None), ParamKind::Datetime),
        (zoned(0, Some("Z")), ParamKind::Datetime),
        (zoned(-(3 * 3600 + 30 * 60 + 15), None), ParamKind::Datetime),
        (
            Value::Duration(Duration::from_nanos(0, 0, 0)),
            ParamKind::Duration,
        ),
        (
            Value::Duration(Duration::from_nanos(
                14,
                3,
                4 * 3_600_000_000_000 + 500_000_000,
            )),
            ParamKind::Duration,
        ),
        (
            Value::Duration(Duration::from_nanos(-14, -3, -3_661_500_000_000)),
            ParamKind::Duration,
        ),
        (
            Value::Duration(Duration::from_nanos(0, 0, -500_000_000)),
            ParamKind::Duration,
        ),
        (
            Value::Duration(Duration::from_nanos(0, 0, 1)),
            ParamKind::Duration,
        ),
    ];
    // Eight zones, on their offsets for 15 January 2024.
    for (zone, offset) in [
        ("Europe/Berlin", 3600),
        ("America/New_York", -5 * 3600),
        ("Asia/Tokyo", 9 * 3600),
        ("Australia/Sydney", 11 * 3600),
        ("Asia/Kolkata", 5 * 3600 + 1800),
        ("Asia/Kathmandu", 5 * 3600 + 45 * 60),
        ("America/Sao_Paulo", -3 * 3600),
        ("Pacific/Auckland", 13 * 3600),
    ] {
        cases.push((zoned(offset, Some(zone)), ParamKind::Datetime));
    }
    for (value, kind) in cases {
        let row = param_row("p", &value);
        assert_eq!(row.kind, kind, "{row:?}");
        assert_eq!(
            parse_param(row.kind, &row.text),
            Ok(value.clone()),
            "{row:?}"
        );
    }
    // A time of day has its own kind, zoned or local (issue #351).
    assert_eq!(
        param_row("t", &Value::LocalTime(noon)).kind,
        ParamKind::Time
    );
    assert_eq!(
        param_row(
            "t",
            &Value::Time(crate::result::Time {
                time: noon,
                offset_seconds: 7200
            })
        )
        .kind,
        ParamKind::Time
    );
}

#[test]
fn temporal_kinds_read_their_text_or_say_what_they_want() {
    use crate::result::Date;
    assert_eq!(
        parse_param(ParamKind::Date, " 2024-05-01 "),
        Ok(Value::Date(Date {
            year: 2024,
            month: 5,
            day: 1
        }))
    );
    assert_eq!(
        parse_param(ParamKind::Date, "tomorrow"),
        Err(ParamError::NotADate)
    );
    assert_eq!(
        ParamError::NotADate.to_string(),
        "is not a date, such as 2024-05-01"
    );
    assert_eq!(
        ParamError::NotADatetime.to_string(),
        "is not a datetime, such as 2024-05-01T09:30:00+02:00"
    );
    assert_eq!(
        ParamError::NotADuration.to_string(),
        "is not a duration, such as P1DT2H30M"
    );
    assert_eq!(
        parse_param(ParamKind::Duration, "an hour"),
        Err(ParamError::NotADuration)
    );
    for kind in [ParamKind::Date, ParamKind::Datetime, ParamKind::Duration] {
        let example = kind.example().expect("an example");
        assert!(parse_param(kind, example).is_ok(), "{kind:?}");
    }
    assert_eq!(ParamKind::String.example(), None);
    // A Date row that does not read stops the rows, naming it.
    assert_eq!(
        params_from_rows(&[
            row("a", ParamKind::Integer, "1"),
            row("d", ParamKind::Date, "2024-02-30"),
        ]),
        Err((1, ParamError::NotADate))
    );
}

#[test]
fn the_kinds_come_in_the_panels_order() {
    let titles: Vec<&str> = ParamKind::ALL.iter().map(|k| k.title()).collect();
    assert_eq!(
        titles,
        [
            "String", "Integer", "Float", "Boolean", "Date", "Datetime", "Time", "Duration",
            "Null", "JSON"
        ]
    );
}

/// A read-only snapshot of a store with one `Person`, built in a temporary
/// folder with the embedded engine.
fn one_person() -> (tempfile::TempDir, crate::session::Session) {
    use crate::engine::RelateEngine;
    use crate::session::{Location, RunOptions, Session};
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("people.rl");
    let writer = Session::create_writer(&RelateEngine, &path, false).expect("create the store");
    let params: Params = [("name".to_owned(), Value::String("Ada".into()))].into();
    writer
        .run_in_transaction(
            vec![("CREATE (:Person {name: $name})".to_owned(), params)],
            RunOptions::unguarded(),
        )
        .wait()
        .expect("write a person");
    drop(writer);
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&path)).expect("open the snapshot");
    (dir, session)
}

/// Sends `statement` as the Query tab does, with the default guardrails and
/// `namespace`.
fn in_namespace(
    session: &crate::session::Session,
    statement: &str,
    kind: RunKind,
    namespace: Namespace,
) -> Result<QueryOutput, crate::session::SessionError> {
    let mut options = QueryGuardrails::default().run_options();
    options.namespace = namespace;
    let request = QueryRequest {
        statement: statement.into(),
        params: Params::new(),
        kind,
        options,
    };
    start(session, &request).wait()
}

fn warns_unknown_label(output: &QueryOutput) -> bool {
    let QueryOutput::Plan(explained) = output else {
        panic!("expected a plan, got {output:?}");
    };
    explained
        .notifications
        .iter()
        .any(|n| n.code.ends_with("UnknownLabelWarning"))
}

/// Issue #192: Explain plans in the namespace the options name, as Run runs
/// in it. Relate 1.6.0 refuses `MATCH` in the system namespace, so a label
/// the data namespace holds is planned there with no warning, and the same
/// statement is refused in the system namespace with the error Run gives.
#[test]
fn explain_plans_in_the_namespace_run_uses() {
    let (_dir, session) = one_person();
    let statement = "MATCH (n:Person) RETURN count(n) AS n";

    // A fresh session's connection is in the data namespace, so the system
    // namespace has to be applied before planning.
    let explained = in_namespace(&session, statement, RunKind::Explain, Namespace::System)
        .expect_err("the system namespace has no graph to plan against");
    let ran = in_namespace(&session, statement, RunKind::Run, Namespace::System)
        .expect_err("the system namespace has no graph to run against");
    assert_eq!(
        explained, ran,
        "Run and Explain agree on the system namespace"
    );

    // The last statement ran in the system namespace; Explain in the data
    // namespace switches back and plans with `Person` known.
    let planned = in_namespace(&session, statement, RunKind::Explain, Namespace::Data)
        .expect("explain plans in the data namespace");
    assert!(!warns_unknown_label(&planned), "{planned:?}");
    let Ok(QueryOutput::Rows(rows)) =
        in_namespace(&session, statement, RunKind::Run, Namespace::Data)
    else {
        panic!("run counts in the data namespace");
    };
    assert_eq!(rows.rows, [[Value::Integer(1)]]);

    // A label the data namespace does not hold warns, so the absence of the
    // warning above is `Person` being found there.
    let unknown = in_namespace(
        &session,
        "MATCH (n:Nobody) RETURN count(n) AS n",
        RunKind::Explain,
        Namespace::Data,
    )
    .expect("explain plans an unknown label");
    assert!(warns_unknown_label(&unknown), "{unknown:?}");
}

/// A time of day, zoned or local, reads back from its row as the same value,
/// to the nanosecond and with offset 0 (issue #351).
#[test]
fn a_time_param_row_gives_its_value_back() {
    use crate::result::{LocalTime, Time};
    let at = |hour, minute, second, nanosecond| LocalTime {
        hour,
        minute,
        second,
        nanosecond,
    };
    let zoned = |time, offset_seconds| {
        Value::Time(Time {
            time,
            offset_seconds,
        })
    };
    let cases = [
        Value::LocalTime(at(0, 0, 0, 0)),
        Value::LocalTime(at(9, 30, 0, 0)),
        Value::LocalTime(at(23, 59, 59, 999_999_999)),
        Value::LocalTime(at(12, 0, 1, 1)),
        zoned(at(9, 30, 0, 0), 7200),
        zoned(at(9, 30, 15, 250_000_000), 0),
        zoned(at(23, 59, 58, 123_456_789), -(5 * 3600 + 30 * 60)),
        zoned(at(6, 0, 0, 0), 5 * 3600 + 45 * 60),
        zoned(at(6, 0, 0, 0), -(3 * 3600 + 30 * 60 + 15)),
        zoned(at(6, 0, 0, 0), 18 * 3600),
    ];
    for value in cases {
        let row = param_row("p", &value);
        assert_eq!(row.kind, ParamKind::Time, "{row:?}");
        assert_eq!(
            parse_param(row.kind, &row.text),
            Ok(value.clone()),
            "{row:?}"
        );
    }
}

/// The Time kind reads its example and says what it wants; a bad Time row
/// stops the rows, naming it (issue #351).
#[test]
fn the_time_kind_reads_its_text_or_says_what_it_wants() {
    use crate::result::{LocalTime, Time};
    let example = ParamKind::Time.example().expect("an example");
    assert_eq!(
        parse_param(ParamKind::Time, example),
        Ok(Value::Time(Time {
            time: LocalTime {
                hour: 9,
                minute: 30,
                second: 0,
                nanosecond: 0
            },
            offset_seconds: 7200
        }))
    );
    assert_eq!(
        parse_param(ParamKind::Time, " 09:30 "),
        Ok(Value::LocalTime(LocalTime {
            hour: 9,
            minute: 30,
            second: 0,
            nanosecond: 0
        }))
    );
    assert_eq!(
        ParamError::NotATime.to_string(),
        "is not a time, such as 09:30:00+02:00"
    );
    assert_eq!(
        params_from_rows(&[
            row("a", ParamKind::Integer, "1"),
            row("t", ParamKind::Time, "25:00"),
        ]),
        Err((1, ParamError::NotATime))
    );
}
