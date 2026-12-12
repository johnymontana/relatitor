//! Running statements the way the Query tab does (issue #23): guardrails,
//! safe mode and its reopen, the read-only refusal, timeouts, Explain and
//! Profile.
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

fn request(session: &Session, statement: &str, kind: RunKind, g: QueryGuardrails) -> QueryRequest {
    QueryRequest {
        statement: statement.into(),
        params: Params::new(),
        kind,
        options: g.run_options(session.safe_mode()),
    }
}

fn run(session: &Session, request: &QueryRequest) -> Result<QueryOutput, SessionError> {
    query::check(request).expect("no parameter is missing");
    query::start(session, request).wait()
}

fn node_count(session: &Session) -> i64 {
    let r = request(
        session,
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

    let refused = run(
        &session,
        &request(&session, "MATCH (n) RETURN n", RunKind::Run, g),
    );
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

    let r = request(&session, "MATCH (n) RETURN n", RunKind::Run, g);
    assert!(!r.options.safe_mode);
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
    let r = request(&session, STATEMENT, RunKind::Run, all);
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
    let r = request(&session, STATEMENT, RunKind::Run, first);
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
    let err = run(&session, &request(&session, ENDLESS, RunKind::Run, g))
        .expect_err("the timeout stops it");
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
        &request(
            &session,
            "CREATE (n)",
            RunKind::Run,
            QueryGuardrails::default(),
        ),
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
    let mut r = request(
        &session,
        "RETURN 1 AS one",
        RunKind::Run,
        QueryGuardrails::default(),
    );
    r.options.safe_mode = false;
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

    let Ok(QueryOutput::Plan(explained)) =
        run(&session, &request(&session, statement, RunKind::Explain, g))
    else {
        panic!("explain gives a plan");
    };
    assert!(explained.plan.operators().count() > 0);
    assert!(!explained.plan.is_profiled());

    let Ok(QueryOutput::Rows(rows)) =
        run(&session, &request(&session, statement, RunKind::Profile, g))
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
    let mut r = request(
        &session,
        "RETURN $x AS x",
        RunKind::Run,
        QueryGuardrails::default(),
    );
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
