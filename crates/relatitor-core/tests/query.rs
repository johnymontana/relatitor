//! Running statements the way the Query tab does (issue #23): guardrails,
//! safe mode and its reopen, the read-only refusal, timeouts, Explain and
//! Profile; and temporal parameters from the Params panel (issue #193).
//!
//! The fixture tests copy `basic.rl` from `fixtures/out` into a temporary
//! folder first, so the fixture is never opened by these tests. They skip with
//! a message when the fixtures are not built, unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, which CI sets.

mod support;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use relatitor_core::engine::RelateEngine;
use relatitor_core::query::{self, QueryGuardrails, QueryOutput, QueryRequest, RowLimit, RunKind};
use relatitor_core::result::Value;
use relatitor_core::session::{Location, Params, Rejection, Session, SessionError};
use relatitor_core::shell::{DatabaseRef, Mode, open_session_with};

/// A statement that runs until it is stopped. The same as in `sessions.rs`.
const ENDLESS: &str = "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

/// A copy of the `basic.rl` fixture in a temporary folder, or `None` when the
/// fixtures are not built.
fn basic_copy() -> Option<(tempfile::TempDir, PathBuf)> {
    let fixture = support::fixture_rl("basic")?;
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("basic.rl");
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    Some((dir, path))
}

fn request(statement: &str, kind: RunKind, g: QueryGuardrails) -> QueryRequest {
    QueryRequest {
        statement: statement.into(),
        params: Params::new(),
        kind,
        ranked_origin: None,
        options: g.run_options(),
    }
}

fn run(session: &Session, request: &QueryRequest) -> Result<QueryOutput, SessionError> {
    query::check(request).expect("no parameter is missing");
    query::start(session, request).wait()
}

fn node_count(session: &Session) -> i64 {
    let r = request(
        "MATCH (n) RETURN count(n) AS n",
        RunKind::Run,
        QueryGuardrails::default(),
    );
    match run(session, &r) {
        Ok(QueryOutput::Rows(rows)) => match rows.rows.as_slice() {
            [row] => match row.as_slice() {
                [Value::Integer(n)] => *n,
                other => panic!("expected one integer, got {other:?}"),
            },
            other => panic!("expected one row, got {other:?}"),
        },
        other => panic!("count failed: {other:?}"),
    }
}

/// The issue's first acceptance criterion: an unbounded `MATCH (n) RETURN n`
/// is refused with safe mode on, and runs with it off, trimmed to the first N
/// rows, with the timeout still set.
#[test]
fn an_unbounded_match_is_refused_in_safe_mode_and_trimmed_without_it() {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let session = open_session_with(
        &RelateEngine,
        &DatabaseRef::from_path(&path),
        Mode::ReadOnlySnapshot,
        true,
    )
    .expect("the copy opens");
    assert!(session.safe_mode());
    let g = QueryGuardrails::default()
        .with_row_limit(RowLimit::First(10))
        .unwrap();

    let refused = run(&session, &request("MATCH (n) RETURN n", RunKind::Run, g));
    assert!(
        matches!(
            refused,
            Err(SessionError::Rejected {
                reason: Rejection::SafeMode,
                ..
            })
        ),
        "{refused:?}"
    );

    let loaded = session.snapshot_time();
    std::thread::sleep(Duration::from_millis(20));
    let reloaded = session
        .set_safe_mode(false)
        .wait()
        .expect("the copy reopens");
    assert!(!session.safe_mode());
    assert!(reloaded > loaded, "the snapshot was refreshed");
    assert_eq!(session.snapshot_time(), reloaded);

    let r = request("MATCH (n) RETURN n", RunKind::Run, g);
    assert_eq!(r.options.safe_mode, None);
    assert_eq!(r.options.timeout, Some(Duration::from_secs(30)));
    let Ok(QueryOutput::Rows(rows)) = run(&session, &r) else {
        panic!("runs with safe mode off");
    };
    assert_eq!(rows.rows.len(), 10);
    assert!(rows.truncated);
    assert_eq!(rows.total_rows, 50);
    let summary = query::ResultSummary::of(&rows);
    assert_eq!(summary.nodes, 10);
    assert_eq!(
        query::truncation_note(&summary).as_deref(),
        Some("showing the first 10 of 50")
    );
}

/// Issue #274: with All rows no row is dropped, so the result is not cut and
/// the header says nothing about it; the first 1,000 rows cuts the same
/// statement. The timeout is set either way.
#[test]
fn all_rows_keeps_every_row_and_the_result_is_not_cut() {
    const STATEMENT: &str = "UNWIND range(1, 2500) AS i RETURN i";
    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();

    let all = QueryGuardrails::default()
        .with_row_limit(RowLimit::All)
        .unwrap();
    let r = request(STATEMENT, RunKind::Run, all);
    assert_eq!(r.options.row_limit, None);
    assert_eq!(r.options.timeout, Some(Duration::from_secs(30)));
    let Ok(QueryOutput::Rows(rows)) = run(&session, &r) else {
        panic!("runs with All rows");
    };
    assert_eq!(rows.rows.len(), 2_500);
    assert_eq!(rows.total_rows, 2_500);
    assert!(!rows.truncated);
    let summary = query::ResultSummary::of(&rows);
    assert_eq!(query::truncation_note(&summary), None);

    let first = QueryGuardrails::default()
        .with_row_limit(RowLimit::First(1_000))
        .unwrap();
    let r = request(STATEMENT, RunKind::Run, first);
    assert_eq!(r.options.timeout, Some(Duration::from_secs(30)));
    let Ok(QueryOutput::Rows(rows)) = run(&session, &r) else {
        panic!("runs with the first 1,000 rows");
    };
    assert_eq!(rows.rows.len(), 1_000);
    assert_eq!(rows.total_rows, 2_500);
    assert!(rows.truncated);
    let summary = query::ResultSummary::of(&rows);
    assert_eq!(
        query::truncation_note(&summary).as_deref(),
        Some("showing the first 1,000 of 2,500")
    );
}

#[test]
fn a_statement_past_its_timeout_is_stopped() {
    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    let g = QueryGuardrails::default()
        .with_timeout(Duration::from_millis(50))
        .unwrap();
    let started = std::time::Instant::now();
    let err = run(&session, &request(ENDLESS, RunKind::Run, g)).expect_err("the timeout stops it");
    assert!(matches!(err, SessionError::TimedOut { .. }), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(30));
}

/// With safe mode on too: safe mode refuses `CREATE (n)` for its shape before
/// the read-only check, and the core reports the read-only refusal.
#[test]
fn a_write_on_a_read_only_session_is_refused_and_changes_nothing() {
    for safe_mode in [false, true] {
        write_is_refused(safe_mode);
    }
}

fn write_is_refused(safe_mode: bool) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let session = open_session_with(
        &RelateEngine,
        &DatabaseRef::from_path(&path),
        Mode::ReadOnlySnapshot,
        safe_mode,
    )
    .expect("the copy opens");
    let before = node_count(&session);
    let err = run(
        &session,
        &request("CREATE (n)", RunKind::Run, QueryGuardrails::default()),
    )
    .expect_err("a read-only session refuses a write");
    assert!(
        matches!(
            err,
            SessionError::Rejected {
                reason: Rejection::ReadOnly,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(node_count(&session), before);
    drop(session);

    // And the store on disk is unchanged too.
    let again = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    again.set_safe_mode(false).wait().unwrap();
    assert_eq!(node_count(&again), before);
}

#[test]
fn set_safe_mode_reopens_a_store_on_disk_and_moves_the_snapshot_time() {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    assert!(session.safe_mode());
    let first = session.snapshot_time();
    assert!(first <= SystemTime::now());

    std::thread::sleep(Duration::from_millis(20));
    let off = session.set_safe_mode(false).wait().unwrap();
    assert!(!session.safe_mode());
    assert!(off > first);

    // Asking for the same setting still opens the store again: the snapshot
    // is refreshed.
    std::thread::sleep(Duration::from_millis(20));
    let again = session.set_safe_mode(false).wait().unwrap();
    assert!(!session.safe_mode());
    assert!(again > off);

    std::thread::sleep(Duration::from_millis(20));
    let on = session.set_safe_mode(true).wait().unwrap();
    assert!(session.safe_mode());
    assert!(on > again);
}

#[test]
fn a_store_in_memory_cannot_change_safe_mode() {
    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    let loaded = session.snapshot_time();
    let err = session.set_safe_mode(false).wait().unwrap_err();
    assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    assert!(session.safe_mode(), "unchanged");
    assert_eq!(session.snapshot_time(), loaded);
}

#[test]
fn an_implicit_reopen_shows_in_safe_mode() {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    let loaded = session.snapshot_time();
    std::thread::sleep(Duration::from_millis(20));
    // Options that ask for the other setting reopen the store first.
    let mut r = request("RETURN 1 AS one", RunKind::Run, QueryGuardrails::default());
    r.options.safe_mode = Some(false);
    run(&session, &r).expect("runs");
    assert!(!session.safe_mode());
    assert!(session.snapshot_time() > loaded);
}

#[test]
fn explain_plans_and_profile_runs_with_a_plan() {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    let statement = "MATCH (p:Person) RETURN p.name AS name LIMIT 5";
    let g = QueryGuardrails::default();

    let Ok(QueryOutput::Plan(explained)) = run(&session, &request(statement, RunKind::Explain, g))
    else {
        panic!("explain gives a plan");
    };
    assert!(explained.plan.operators().count() > 0);
    assert!(!explained.plan.is_profiled());

    let Ok(QueryOutput::Rows(rows)) = run(&session, &request(statement, RunKind::Profile, g))
    else {
        panic!("profile gives rows");
    };
    assert_eq!(rows.rows.len(), 5);
    let plan = rows.plan.as_ref().expect("a profile has a plan");
    assert!(plan.is_profiled());
}

#[test]
fn a_missing_parameter_is_reported_before_anything_runs() {
    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    let mut r = request("RETURN $x AS x", RunKind::Run, QueryGuardrails::default());
    assert_eq!(
        query::check(&r),
        Err(query::MissingParameters(vec!["x".into()]))
    );
    r.params.insert("x".into(), Value::Integer(7));
    let Ok(QueryOutput::Rows(rows)) = run(&session, &r) else {
        panic!("runs with the value");
    };
    assert_eq!(rows.rows, [[Value::Integer(7)]]);
}

/// Issue #193's first acceptance criterion: a Date, Datetime or Duration row
/// binds as the engine's value of that type, not as text. Each runs
/// `RETURN $p` and checks the cell's type and value, the engine's own name
/// for the type, and its `toString`, which is the text the row was typed as.
#[test]
fn temporal_param_rows_bind_as_temporal_values() {
    use relatitor_core::query::{ParamKind, ParamRow, params_from_rows};

    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    let cases: [(ParamKind, &str, &str); 8] = [
        (ParamKind::Date, "2024-05-01", "DATE"),
        (ParamKind::Date, "+10000-02-29", "DATE"),
        (
            ParamKind::Datetime,
            "2024-05-01T09:30:00+02:00",
            "ZONED DATETIME",
        ),
        (
            ParamKind::Datetime,
            "2024-05-01T09:30:00+02:00[Europe/Berlin]",
            "ZONED DATETIME",
        ),
        (
            ParamKind::Datetime,
            "2024-05-01T09:30:00Z",
            "ZONED DATETIME",
        ),
        (
            ParamKind::Datetime,
            "2024-05-01T09:30:15.5",
            "LOCAL DATETIME",
        ),
        (ParamKind::Duration, "P1Y2M3DT4H5M6.5S", "DURATION"),
        (ParamKind::Duration, "PT-0.5S", "DURATION"),
    ];
    for (kind, text, type_name) in cases {
        let rows = [ParamRow {
            name: "p".into(),
            kind,
            text: text.into(),
        }];
        let params = params_from_rows(&rows).expect("the row reads");
        let sent = params["p"].clone();
        let mut r = request(
            "RETURN $p AS p, toString($p) AS text, valueType($p) AS type",
            RunKind::Run,
            QueryGuardrails::default(),
        );
        r.params = params;
        let Ok(QueryOutput::Rows(result)) = run(&session, &r) else {
            panic!("{text} runs");
        };
        let [row] = result.rows.as_slice() else {
            panic!("one row for {text}");
        };
        let matches_kind = match kind {
            ParamKind::Date => matches!(row[0], Value::Date(_)),
            ParamKind::Datetime => {
                matches!(row[0], Value::DateTime(_) | Value::LocalDateTime(_))
            }
            ParamKind::Duration => matches!(row[0], Value::Duration(_)),
            _ => false,
        };
        assert!(matches_kind, "{text} came back as {:?}", row[0]);
        assert_eq!(row[0], sent, "{text}");
        assert_eq!(row[1], Value::String(text.into()), "{text}");
        match &row[2] {
            Value::String(t) => assert!(t.starts_with(type_name), "{text}: {t}"),
            other => panic!("{text}: valueType gave {other:?}"),
        }
    }
}

/// Issue #351's first acceptance criterion: a Time row binds as the engine's
/// `ZONED TIME` with `Z` or an offset and as its `LOCAL TIME` without, and
/// reads back as the same value and the text it was typed as.
#[test]
fn time_param_rows_bind_as_zoned_and_local_time() {
    use relatitor_core::query::{ParamKind, ParamRow, params_from_rows};

    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    enum Expected {
        Zoned,
        Local,
    }
    let cases = [
        ("09:30:00+02:00", "09:30:00+02:00", Expected::Zoned),
        ("09:30Z", "09:30:00Z", Expected::Zoned),
        (
            "23:59:58.123456789-05:30",
            "23:59:58.123456789-05:30",
            Expected::Zoned,
        ),
        ("09:30", "09:30:00", Expected::Local),
        ("09:30:15", "09:30:15", Expected::Local),
        ("09:30:15.25", "09:30:15.25", Expected::Local),
    ];
    for (typed, text, expected) in cases {
        let rows = [ParamRow {
            name: "p".into(),
            kind: ParamKind::Time,
            text: typed.into(),
        }];
        let params = params_from_rows(&rows).expect("the row reads");
        let sent = params["p"].clone();
        let mut r = request(
            "RETURN $p AS p, toString($p) AS text, valueType($p) AS type",
            RunKind::Run,
            QueryGuardrails::default(),
        );
        r.params = params;
        let Ok(QueryOutput::Rows(result)) = run(&session, &r) else {
            panic!("{typed} runs");
        };
        let [row] = result.rows.as_slice() else {
            panic!("one row for {typed}");
        };
        let (type_name, matches_kind) = match expected {
            Expected::Zoned => ("ZONED TIME", matches!(row[0], Value::Time(_))),
            Expected::Local => ("LOCAL TIME", matches!(row[0], Value::LocalTime(_))),
        };
        assert!(matches_kind, "{typed} came back as {:?}", row[0]);
        assert_eq!(row[0], sent, "{typed}");
        assert_eq!(row[1], Value::String(text.into()), "{typed}");
        match &row[2] {
            Value::String(t) => assert_eq!(t, &format!("{type_name} NOT NULL"), "{typed}"),
            other => panic!("{typed}: valueType gave {other:?}"),
        }
    }
    // Text that is not a time is refused before anything runs.
    let bad = [ParamRow {
        name: "p".into(),
        kind: ParamKind::Time,
        text: "25:00".into(),
    }];
    assert_eq!(
        params_from_rows(&bad),
        Err((0, relatitor_core::query::ParamError::NotATime))
    );
}

/// Compare the parameter value returned by the engine with the same
/// engine's constructor. Both inputs are bound parameters (#352).
fn compare_named_datetime(text: &str) {
    use relatitor_core::query::{ParamKind, parse_param};

    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    let mut r = request(
        "RETURN $p AS p, datetime($text) AS d",
        RunKind::Run,
        QueryGuardrails::default(),
    );
    let value = parse_param(ParamKind::Datetime, text).expect("reads");
    r.params.insert("p".into(), value);
    r.params.insert("text".into(), Value::String(text.into()));
    let Ok(QueryOutput::Rows(rows)) = run(&session, &r) else {
        panic!("{text} did not run");
    };
    let [row] = rows.rows.as_slice() else {
        panic!("expected one row for {text}");
    };
    assert_eq!(row[0], r.params["p"], "{text}: RETURN $p changed the value");
    assert_eq!(row[0], row[1], "{text}: RETURN $p and datetime() differ");
}

#[test]
fn a_named_zone_matches_datetime_at_an_ordinary_time() {
    compare_named_datetime("2024-05-01T09:30[Europe/Berlin]");
    compare_named_datetime("2024-05-01T09:30:15.123456789[Asia/Kathmandu]");
}

#[test]
fn a_repeated_time_matches_datetime_on_the_first_occurrence() {
    compare_named_datetime("2024-10-27T02:30[Europe/Berlin]");
    compare_named_datetime("2024-11-03T01:30[America/New_York]");
}

#[test]
fn a_skipped_time_moves_forward_as_in_datetime() {
    compare_named_datetime("2024-03-31T02:30[Europe/Berlin]");
    compare_named_datetime("2024-03-10T02:30[America/New_York]");
    compare_named_datetime("2024-10-06T02:15[Australia/Lord_Howe]");
    compare_named_datetime("2011-12-30T12:00[Pacific/Apia]");
}
