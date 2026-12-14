//! Library saves across handles (issue #386) and the check on real stores
//! (issue #54). A query kept from the
//! `basic` fixture, planned with `EXPLAIN` on the `typed` fixture, which has
//! no `:Person`, gives the engine's unknown-label warning; on `basic` it is
//! clean; and the same read with no `LIMIT`, under safe mode, cannot be
//! checked. Each runs on a copy of the fixture's `.rl` file, opened
//! read-only as the app opens a store.

mod support;

use std::path::{Path, PathBuf};

use relatitor_core::engine::RelateEngine;
use relatitor_core::query::library::{CheckOutcome, check_outcome, check_request, is_unknown_name};
use relatitor_core::query::saved::new_saved_query;
use relatitor_core::query::{QueryFailure, QueryResult, start};
use relatitor_core::result::Value;
use relatitor_core::session::{Location, OpenConfig, Params, RunOptions, Session, SessionKind};
use relatitor_core::settings::SettingsStore;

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

#[test]
fn two_handles_adding_library_queries_keep_both() {
    let dir = tempfile::tempdir().unwrap();
    let a = SettingsStore::at(dir.path());
    let b = SettingsStore::at(dir.path());
    let mut first = a.load_library().unwrap();
    let mut second = b.load_library().unwrap();

    first.push(new_saved_query(
        "People".into(),
        BOUNDED.into(),
        &Params::new(),
        true,
    ));
    a.save_library(&first);
    a.flush().unwrap();
    second.push(new_saved_query(
        "Count".into(),
        "RETURN 42".into(),
        &Params::new(),
        true,
    ));
    b.save_library(&second);
    b.flush().unwrap();
    drop((a, b));

    first.extend(second);
    assert_eq!(SettingsStore::at(dir.path()).load_library().unwrap(), first);
}

#[test]
fn a_stale_library_save_keeps_another_handles_edit_and_removal() {
    let dir = tempfile::tempdir().unwrap();
    let a = SettingsStore::at(dir.path());
    let b = SettingsStore::at(dir.path());
    let mut first: Vec<_> = ["Old", "People", "Places", "Unchanged"]
        .into_iter()
        .map(|name| {
            let params = Params::from([("name".into(), Value::String(name.into()))]);
            new_saved_query(name.into(), "RETURN $name".into(), &params, true)
        })
        .collect();
    a.save_library(&first);
    a.flush().unwrap();
    let mut second = b.load_library().unwrap();

    first.remove(0);
    first[0].description = "Edited in A".into();
    a.save_library(&first);
    a.flush().unwrap();
    // B still has Old and the original People.
    second[2].description = "Edited in B".into();
    b.save_library(&second);
    b.flush().unwrap();
    drop((a, b));

    // Each query keeps its own parameter even as the list shifts.
    first[1] = second[2].clone();
    assert_eq!(SettingsStore::at(dir.path()).load_library().unwrap(), first);
}
