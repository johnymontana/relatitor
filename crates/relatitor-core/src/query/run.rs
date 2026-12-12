//! Sending a [`QueryRequest`] to a session.

use std::fmt;

use super::params::missing_parameters;
use super::request::{QueryOutput, QueryRequest, RunKind};
use crate::cypher::{TokenKind, tokenize};
use crate::session::{Pending, Session};

/// The `$names` a statement uses that have no value: it is not sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingParameters(pub Vec<String>);

impl fmt::Display for MissingParameters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<String> = self.0.iter().map(|name| format!("${name}")).collect();
        let what = if names.len() == 1 {
            "parameter"
        } else {
            "parameters"
        };
        write!(
            f,
            "The statement uses the {what} {} with no value",
            names.join(", ")
        )
    }
}

impl std::error::Error for MissingParameters {}

/// Checks `request` before it is sent: every `$name` its statement uses has a
/// value. For Run, Explain and Profile alike.
pub fn check(request: &QueryRequest) -> Result<(), MissingParameters> {
    let missing = missing_parameters(&request.statement, &request.params);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(MissingParameters(missing))
    }
}

/// Sends `request` to `session` and returns at once. Run and Profile run the
/// statement with the request's options; Explain plans it without running it,
/// in the namespace the options name, so Run and Explain agree on it.
/// The caller passes [`Session::safe_mode`] in the options, so the store is
/// not opened again.
pub fn start(session: &Session, request: &QueryRequest) -> Pending<QueryOutput> {
    let statement = request.statement.clone();
    let params = request.params.clone();
    let options = request.options;
    match request.kind {
        RunKind::Run => session.submit(move |engine, cancel| {
            engine
                .run(&statement, &params, &options, cancel)
                .map(QueryOutput::Rows)
        }),
        RunKind::Profile => session.submit(move |engine, cancel| {
            engine
                .run(&profiled(&statement), &params, &options, cancel)
                .map(QueryOutput::Rows)
        }),
        RunKind::Explain => session.submit(move |engine, _| {
            engine
                .explain(&statement, &params, options.namespace)
                .map(QueryOutput::Plan)
        }),
    }
}

/// `statement` with the keyword `PROFILE` in front, unless its first keyword
/// is already `EXPLAIN` or `PROFILE`. Comments and spaces before it are
/// skipped, read with the tokenizer. The one place the app changes a
/// statement's text; it adds a keyword, never a value.
pub(crate) fn profiled(statement: &str) -> String {
    let first = tokenize(statement)
        .into_iter()
        .find(|token| !matches!(token.kind, TokenKind::Whitespace | TokenKind::Comment));
    let already = first.is_some_and(|token| {
        token.kind == TokenKind::Keyword && {
            let word = &statement[token.range];
            word.eq_ignore_ascii_case("EXPLAIN") || word.eq_ignore_ascii_case("PROFILE")
        }
    });
    if already {
        statement.to_owned()
    } else {
        format!("PROFILE {statement}")
    }
}
