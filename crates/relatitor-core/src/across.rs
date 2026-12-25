//! Portable Query across validation, scheduling policy and typed results.
//! The native Fleet owns paths and threads. Browser runs identify a reviewed
//! snapshot by its source and generation and hand work to its own worker.

mod browser;
mod stack;

pub use browser::{BrowserRun, Reviewed};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use stack::unique_title;
pub use stack::{Entry, Progress, Stack, Target, Totals};

use crate::cypher::{TokenKind, tokenize};
use crate::query::{ParamKind, missing_parameters, parse_param};
use crate::result::Value;
use crate::session::Params;

pub(crate) const MAX_READERS: usize = 3;

/// The field accepts a single JSON object, converted with the same typed
/// parameter parser as Query. Text is never substituted into a statement.
pub fn parameters(text: &str) -> Result<Params, String> {
    if text.trim().is_empty() {
        return Ok(Params::new());
    }
    match parse_param(ParamKind::Json, text) {
        Ok(Value::Map(map)) => Ok(map),
        _ => Err("Enter parameters as a JSON object.".into()),
    }
}

pub(crate) fn validate(statement: &str, params: &Params) -> Result<(), String> {
    let mut started = false;
    let mut ended = false;
    for token in tokenize(statement) {
        if matches!(token.kind, TokenKind::Comment | TokenKind::Whitespace) {
            continue;
        }
        if ended {
            return Err("Run one statement at a time.".into());
        }
        if &statement[token.range] == ";" {
            ended = true;
        } else {
            started = true;
        }
    }
    if !started {
        return Err("Enter a statement.".into());
    }
    let missing = missing_parameters(statement, params);
    if !missing.is_empty() {
        return Err(format!("Missing parameters: ${}", missing.join(", $")));
    }
    Ok(())
}
