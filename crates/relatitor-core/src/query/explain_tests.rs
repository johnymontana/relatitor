//! Explain never runs the statement (issue #27): the plan comes back and the
//! store is unchanged, through a writer session (crate-private, as edit mode
//! will use it) and through a read-only one (`Session::open`, what the app
//! opens today).

use super::*;
use crate::engine::RelateEngine;
use crate::result::Value;
use crate::session::{Location, OpenConfig, Params, RunOptions, Session, SessionKind};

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
