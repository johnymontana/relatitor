//! Issue #21: what position Relate reports for a statement with an error, and
//! that `cypher::error_position` finds it.
//!
//! Each broken statement is explained and run on an in-memory store with the
//! embedded engine, so this runs in CI. The tests pin what Relate 1.6.0 gives
//! for each kind of error: a parse error carries a caret excerpt or a
//! `line, col` text in its message; a semantic error carries no position, and
//! no span either. An engine upgrade re-runs these (ADR-0045).

use relatitor_core::cypher::{ErrorPosition, error_position};
use relatitor_core::engine::RelateEngine;
use relatitor_core::session::{Location, Params, RunOptions, Session, SessionError};

fn session() -> Session {
    Session::open_snapshot(&RelateEngine, &Location::Memory).expect("open a store in memory")
}

/// The error the engine gives for `statement`, from Explain and from a run,
/// which must agree.
fn rejection(session: &Session, statement: &str) -> SessionError {
    let explained = session
        .explain(statement, Params::new())
        .wait()
        .expect_err("explain refuses the statement");
    let ran = session
        .run(statement, Params::new(), RunOptions::default())
        .wait()
        .expect_err("a run refuses the statement");
    assert_eq!(explained, ran, "{statement:?}");
    assert!(
        matches!(explained, SessionError::Rejected { .. }),
        "{explained:?}"
    );
    explained
}

fn message(err: &SessionError) -> &str {
    match err {
        SessionError::Rejected { message, .. } => message,
        other => panic!("not a rejection: {other:?}"),
    }
}

fn span(err: &SessionError) -> Option<std::ops::Range<usize>> {
    match err {
        SessionError::Rejected { span, .. } => span.clone(),
        other => panic!("not a rejection: {other:?}"),
    }
}

/// The text at `position` in `statement`.
fn at(statement: &str, position: ErrorPosition) -> &str {
    &statement[position.offset..]
}

#[test]
fn a_missing_bracket_is_placed_at_the_token_after_it() {
    let session = session();
    let statement = "MATCH (n RETURN n";
    let err = rejection(&session, statement);
    // A caret excerpt: the line, then a caret under the column.
    assert!(
        message(&err).contains("\n  MATCH (n RETURN n\n           ^"),
        "{err:?}"
    );
    assert_eq!(span(&err), None);
    let position = error_position(statement, &err).expect("a position");
    assert_eq!((position.line, position.column), (1, 10));
    assert_eq!(at(statement, position), "RETURN n");
}

#[test]
fn a_misspelled_keyword_on_a_later_line_is_placed() {
    let session = session();
    let statement = "MATCH (n)\nRETRUN n";
    let err = rejection(&session, statement);
    assert!(message(&err).contains("\n  RETRUN n\n  ^"), "{err:?}");
    let position = error_position(statement, &err).expect("a position");
    assert_eq!((position.line, position.column), (2, 1));
}

#[test]
fn non_ascii_text_before_the_error_counts_as_characters() {
    let session = session();
    let statement = "MATCH (n)\nWHERE n.x = 'é漢🙂' AND\nRETURN n LIMIT 1";
    let err = rejection(&session, statement);
    let position = error_position(statement, &err).expect("a position");
    assert_eq!((position.line, position.column), (3, 8));
    assert_eq!(at(statement, position), "n LIMIT 1");

    let statement = "RETURN 'é漢🙂' AS a, )";
    let err = rejection(&session, statement);
    let position = error_position(statement, &err).expect("a position");
    assert_eq!(at(statement, position), ")", "{err:?}");
    assert_eq!(position.column, 20);
}

#[test]
fn an_unterminated_string_gives_line_and_column() {
    let session = session();
    let statement = "MATCH (n)\nWHERE n.x = 'é RETURN n";
    let err = rejection(&session, statement);
    assert!(message(&err).contains("at line 2, col 13"), "{err:?}");
    let position = error_position(statement, &err).expect("a position");
    assert_eq!((position.line, position.column), (2, 13));
    assert!(at(statement, position).starts_with('\''));
}

#[test]
fn the_end_of_the_input_is_placed_at_the_end() {
    let session = session();
    let statement = "MATCH (n)\nRETURN 1 +\n";
    let err = rejection(&session, statement);
    // Relate gives line 0, col 0 here: no position but the end of the input.
    assert!(message(&err).contains("(EOF) at line 0, col 0"), "{err:?}");
    let position = error_position(statement, &err).expect("a position");
    assert_eq!((position.line, position.column), (2, 11));
}

#[test]
fn semantic_errors_carry_no_position() {
    let session = session();
    for (statement, says) in [
        (
            "MATCH (n)\nRETURN n.name AS a, b LIMIT 1",
            "UndefinedVariable",
        ),
        ("RETURN foo(1)", "UnknownFunction"),
    ] {
        let err = rejection(&session, statement);
        assert!(message(&err).contains(says), "{err:?}");
        // Relate 1.6.0 attaches no span to these, so there is no column to
        // show. If an engine upgrade adds one, this fails: update the editor's
        // promise and docs/architecture.md.
        assert_eq!(span(&err), None, "{statement:?}");
        assert_eq!(error_position(statement, &err), None, "{statement:?}");
    }
}
