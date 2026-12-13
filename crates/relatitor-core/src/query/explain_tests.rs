//! Explain never runs the statement (issue #27): the plan comes back and the
//! store is unchanged, through a writer session (crate-private, as edit mode
//! will use it) and through a read-only one (`Session::open`, what the app
//! opens today).

use super::*;
use crate::engine::RelateEngine;
use crate::result::Value;
use crate::session::{
    Location, OpenConfig, Params, Rejection, RunOptions, Session, SessionError, SessionKind,
};

const WRITE: &str = "CREATE (:Planned {x: 1})";

/// The default guardrails with safe mode off, as the sessions here are
/// opened: a statement's safe mode must match its session's.
fn guarded() -> RunOptions {
    RunOptions {
        safe_mode: false,
        ..RunOptions::default()
    }
}

fn explain(statement: &str) -> QueryRequest {
    QueryRequest {
        statement: statement.to_owned(),
        params: Params::new(),
        kind: RunKind::Explain,
        options: guarded(),
    }
}

fn planned(session: &Session) -> Value {
    session
        .run(
            "MATCH (n:Planned) RETURN count(n) AS n",
            Params::new(),
            guarded(),
        )
        .wait()
        .expect("count")
        .rows[0][0]
        .clone()
}

/// Explains [`WRITE`] on `session` and checks that a plan came back.
fn explain_write(session: &Session) {
    let output = start(session, &explain(WRITE)).wait().expect("a plan");
    let QueryOutput::Plan(explained) = &output else {
        panic!("Explain gives a plan, not rows: {output:?}");
    };
    assert!(explained.plan.operators().count() > 0);
    assert!(output.rows().is_none());
    assert_eq!(output.plan(), Some(&explained.plan));
    assert_eq!(output.notifications(), explained.notifications.as_slice());
}

#[test]
fn explain_on_a_writer_returns_a_plan_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("explain.rl");
    let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
    // A store with something in it, so the count below reads a real store.
    writer
        .run_in_transaction(
            vec![("CREATE (:Other)".to_owned(), Params::new())],
            guarded(),
        )
        .wait()
        .unwrap();

    explain_write(&writer);
    assert_eq!(planned(&writer), Value::Integer(0), "Explain wrote nothing");
    drop(writer);

    let reader = Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Snapshot).with_safe_mode(false),
    )
    .unwrap();
    assert_eq!(planned(&reader), Value::Integer(0), "nothing was committed");
}

#[test]
fn explain_on_a_read_only_session_returns_a_plan_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("explain.rl");
    let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
    writer
        .run_in_transaction(
            vec![("CREATE (:Other)".to_owned(), Params::new())],
            guarded(),
        )
        .wait()
        .unwrap();
    drop(writer);
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();

    let reader = Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Snapshot).with_safe_mode(false),
    )
    .unwrap();
    explain_write(&reader);
    assert_eq!(planned(&reader), Value::Integer(0));
    drop(reader);

    let again = Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Snapshot).with_safe_mode(false),
    )
    .unwrap();
    assert_eq!(planned(&again), Value::Integer(0));
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified,
        "the store file was not written"
    );
}

#[test]
fn a_plain_run_has_no_notifications() {
    let reader = Session::open(
        &RelateEngine,
        &Location::Memory,
        OpenConfig::new(SessionKind::Snapshot),
    )
    .unwrap();
    // A session opens with safe mode on, as the app's default guardrails.
    let request = QueryRequest {
        kind: RunKind::Run,
        options: RunOptions::default(),
        ..explain("RETURN 1 AS one")
    };
    let output = start(&reader, &request).wait().expect("rows");
    assert!(output.notifications().is_empty());
    assert!(output.plan().is_none());
}

/// Two patterns with no join anchor. With a `LIMIT`, since the session opens
/// with safe mode on and safe mode refuses even to plan an unbounded read in
/// Relate 1.6.0.
const CARTESIAN: &str = "MATCH (a:Person), (b:Company) RETURN a, b LIMIT 25";

/// An equality filter on a property with no index.
const MISSING_INDEX: &str = "MATCH (p:Person) WHERE p.name = 'x' RETURN p LIMIT 25";

/// The engine's own notifications: a cartesian product has a remedy in words,
/// a missing index has a remedy that is a statement. Both name an operator.
#[test]
fn the_engine_remedies_read_as_words_or_a_statement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("remedies.rl");
    let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
    writer
        .run_in_transaction(
            vec![(
                "CREATE (:Person {name: 'Ada'}), (:Person {name: 'Alan'}), (:Company {name: 'Acme'})"
                    .to_owned(),
                Params::new(),
            )],
            guarded(),
        )
        .wait()
        .unwrap();
    drop(writer);
    let reader = Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Snapshot),
    )
    .unwrap();

    let output = start(&reader, &explain(CARTESIAN)).wait().unwrap();
    let cartesian = output
        .notifications()
        .iter()
        .find(|n| n.code.ends_with("CartesianProduct"))
        .unwrap_or_else(|| panic!("no cartesian product: {:?}", output.notifications()));
    assert!(cartesian.remedy.is_some(), "it has a remedy");
    assert_eq!(cartesian.remedy_statement(), None, "in words");
    let operator = cartesian.operator_id.expect("it names an operator");
    assert!(output.plan().unwrap().operator(operator).is_some());

    let output = start(&reader, &explain(MISSING_INDEX)).wait().unwrap();
    let missing = output
        .notifications()
        .iter()
        .find(|n| n.code.ends_with("MissingIndex"))
        .unwrap_or_else(|| panic!("no missing index: {:?}", output.notifications()));
    assert_eq!(
        missing.remedy_statement(),
        Some("CREATE INDEX relate_Person__name FOR (n:Person) ON (n.name)")
    );
}

/// [`CARTESIAN`] with no `LIMIT`: a read safe mode cannot bound.
const UNBOUNDED: &str = "MATCH (a:Person), (b:Company) RETURN a, b";

/// A store the embedded engine writes in `dir`, with a few `:Person` and
/// `:Company` nodes, opened as a read-only snapshot with safe mode as given.
fn people_and_companies(dir: &std::path::Path, safe_mode: bool) -> Session {
    let path = dir.join("safe-mode.rl");
    if !path.exists() {
        let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
        writer
            .run_in_transaction(
                vec![(
                    "CREATE (:Person {name: 'Ada'}), (:Person {name: 'Alan'}), \
                     (:Company {name: 'Acme'}), (:Company {name: 'Initech'})"
                        .to_owned(),
                    Params::new(),
                )],
                guarded(),
            )
            .wait()
            .unwrap();
    }
    Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Snapshot).with_safe_mode(safe_mode),
    )
    .unwrap()
}

/// Explain of `statement` with the session's own safe mode, as the app sends
/// it, so the store is not opened again.
fn explain_as_session(session: &Session, statement: &str) -> QueryRequest {
    QueryRequest {
        options: RunOptions {
            safe_mode: session.safe_mode(),
            ..RunOptions::default()
        },
        ..explain(statement)
    }
}

/// In Relate 1.6.0 safe mode, the app's default, refuses even to plan an
/// unbounded read (#218, ADR-0031). Matched on the typed rejection, never on
/// the engine's words (ADR-0045).
#[test]
fn explain_under_safe_mode_refuses_an_unbounded_read() {
    let dir = tempfile::tempdir().unwrap();
    let reader = people_and_companies(dir.path(), true);
    assert!(reader.safe_mode());

    match start(&reader, &explain_as_session(&reader, UNBOUNDED)).wait() {
        Err(SessionError::Rejected {
            reason: Rejection::SafeMode,
            ..
        }) => {}
        other => panic!("safe mode refuses to plan an unbounded read: {other:?}"),
    }
}

/// The same read plans with a `LIMIT`, or with safe mode off; and planning a
/// write is allowed under safe mode, on a read-only store.
#[test]
fn explain_plans_an_unbounded_read_with_a_limit_or_safe_mode_off() {
    let dir = tempfile::tempdir().unwrap();

    let safe = people_and_companies(dir.path(), true);
    let limited = format!("{UNBOUNDED} LIMIT 10");
    let output = start(&safe, &explain_as_session(&safe, &limited))
        .wait()
        .expect("with a LIMIT, safe mode plans the read");
    assert!(output.plan().is_some_and(|p| p.operators().count() > 0));
    assert!(output.rows().is_none());

    let output = start(&safe, &explain_as_session(&safe, WRITE))
        .wait()
        .expect("safe mode plans a write on a read-only store");
    assert!(output.plan().is_some_and(|p| p.operators().count() > 0));
    drop(safe);

    let reader = people_and_companies(dir.path(), false);
    assert!(!reader.safe_mode());
    assert_eq!(planned(&reader), Value::Integer(0), "Explain wrote nothing");
    let output = start(&reader, &explain_as_session(&reader, UNBOUNDED))
        .wait()
        .expect("with safe mode off, the unbounded read plans");
    assert!(output.plan().is_some_and(|p| p.operators().count() > 0));
    assert!(
        output
            .notifications()
            .iter()
            .any(|n| n.code.ends_with("CartesianProduct")),
        "the plan's notifications come back: {:?}",
        output.notifications()
    );
}
