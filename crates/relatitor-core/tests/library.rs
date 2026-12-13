//! The library's check on real stores (issue #54): a query kept from the
//! `basic` fixture, planned with `EXPLAIN` on the `typed` fixture, which has
//! no `:Person`, gives the engine's unknown-label warning; on `basic` it is
//! clean; and the same read with no `LIMIT`, under safe mode, cannot be
//! checked. Each runs on a copy of the fixture's `.rl` file, opened
//! read-only as the app opens a store.

mod support;

use std::path::{Path, PathBuf};

use relatitor_core::engine::RelateEngine;
use relatitor_core::query::library::{CheckOutcome, check_outcome, check_request, is_unknown_name};
use relatitor_core::query::{QueryFailure, QueryResult, start};
use relatitor_core::session::{Location, OpenConfig, Params, RunOptions, Session, SessionKind};

const BOUNDED: &str = "MATCH (p:Person) RETURN p LIMIT 5";
const UNBOUNDED: &str = "MATCH (p:Person) RETURN p";

/// A copy of fixture `name`'s `.rl` file in `dir`, or `None` (with a
/// message) when the fixture is not built.
fn copy_of(name: &str, dir: &Path) -> Option<PathBuf> {
    let from = support::fixture_rl(name)?;
    let to = dir.join(format!("{name}.rl"));
    std::fs::copy(&from, &to).expect("the fixture copies");
    Some(to)
}

fn open(path: &Path, safe_mode: bool) -> Session {
    Session::open(
        &RelateEngine,
        &Location::path(path),
        OpenConfig::new(SessionKind::Snapshot).with_safe_mode(safe_mode),
    )
    .expect("the copy opens read-only")
}

/// Checks `statement` on `session` as the Library section does: the tab's
/// guardrails, with the session's safe mode.
fn check(session: &Session, statement: &str) -> CheckOutcome {
    let options = RunOptions {
        safe_mode: session.safe_mode(),
        ..RunOptions::default()
    };
    let request = check_request(statement.to_owned(), Params::new(), options);
    let sent = request.clone();
    let started = std::time::Instant::now();
    match start(session, &request).wait() {
        Ok(output) => check_outcome(Ok(&QueryResult {
            request: sent,
            output,
            took: started.elapsed(),
            snapshot_at: session.snapshot_time(),
        })),
        Err(error) => check_outcome(Err(&QueryFailure {
            request: sent,
            error,
            took: started.elapsed(),
        })),
    }
}

#[test]
fn a_label_the_other_database_lacks_gives_the_engines_warning() {
    let dir = tempfile::tempdir().unwrap();
    let (Some(basic), Some(typed)) = (copy_of("basic", dir.path()), copy_of("typed", dir.path()))
    else {
        return;
    };

    // Where it was saved, it is clean.
    assert_eq!(check(&open(&basic, true), BOUNDED), CheckOutcome::Clean);

    // On a store with no Person, the engine warns before anything runs.
    let outcome = check(&open(&typed, true), BOUNDED);
    let CheckOutcome::Warnings(warnings) = &outcome else {
        panic!("a warning, not {outcome:?}");
    };
    let first = &warnings[0];
    assert!(is_unknown_name(first), "{first:?}");
    assert!(
        first.code.ends_with("UnknownLabelWarning"),
        "{}",
        first.code
    );
    assert!(outcome.words().contains("UnknownLabelWarning"));
}

#[test]
fn an_unbounded_read_under_safe_mode_cannot_be_checked() {
    let dir = tempfile::tempdir().unwrap();
    let Some(typed) = copy_of("typed", dir.path()) else {
        return;
    };
    assert_eq!(
        check(&open(&typed, true), UNBOUNDED),
        CheckOutcome::CannotCheckSafeMode
    );
    // With safe mode off it is planned, and the warning shows.
    assert!(matches!(
        check(&open(&typed, false), UNBOUNDED),
        CheckOutcome::Warnings(_)
    ));
}

#[test]
fn a_statement_that_is_not_cypher_fails_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let Some(basic) = copy_of("basic", dir.path()) else {
        return;
    };
    assert!(matches!(
        check(&open(&basic, true), "MATCH (p:Person RETURN p LIMIT 5"),
        CheckOutcome::Failed(_)
    ));
}
