//! Running a statement from the Query tab (issue #23): what is asked, what
//! comes back, the guardrails it runs under, its parameters, and the words
//! that sum a result up.
//!
//! - [`QueryRequest`] is one statement as the user sent it: the text, its
//!   [`Params`](crate::session::Params), whether to run, explain or profile it
//!   ([`RunKind`]), and its [`RunOptions`](crate::session::RunOptions).
//!   [`start`] sends it to a session; [`check`] first reports any `$name` the
//!   statement uses that has no value, so nothing is sent.
//! - [`QueryResult`] and [`QueryFailure`] are what the app keeps of a
//!   statement that ended, with how long it took. The workspace holds the last
//!   attempt in `OpenDatabase::result()` (`crate::shell::ResultSlot`). The
//!   views read `OpenDatabase::displayed_result()` to retain rows on failure.
//! - [`QueryGuardrails`] are the toolbar's pills: a timeout that is always on,
//!   a row limit that is a display limit ("Show first N rows"), and the
//!   namespace (ADR-0031, ADR-0048). Safe mode is the session's own
//!   ([`Session::safe_mode`](crate::session::Session::safe_mode)): changing it
//!   opens the store again, so it is not a per-statement option here.
//! - [`parameter_names`], [`parse_param`] and [`params_from_rows`] turn the
//!   Params panel into typed values. Values only ever travel as parameters.
//! - [`ResultSummary`], [`status_line`] and [`truncation_note`] are the status
//!   line's words. None of them calls the row limit protection: the engine
//!   produces every row and the app keeps the first ones (ADR-0048).
//! - [`sample`] and [`saved`] are the Query sidebar's (issue #34): the bounded
//!   sample statement for a label or a type, the names it inserts at the
//!   cursor, and the rules of the saved statements of a database.
//!
//! The one place a statement's text is changed is Profile, which puts the
//! keyword `PROFILE` in front ([`run::profiled`]). It never writes a value
//! into the text.

mod guardrails;
pub mod history;
pub mod library;
mod params;
pub mod raw;
mod request;
mod run;
pub mod sample;
pub mod saved;
pub mod show;
mod summary;

pub use guardrails::{
    ALL_ROWS_NOTE, GuardrailError, GuardrailPill, MAX_ROW_LIMIT, MAX_TIMEOUT, QueryGuardrails,
    ROW_LIMIT_PRESETS, RowLimit, TIMEOUT_PRESETS, duration_text, parse_row_limit, parse_timeout,
    row_limit_label, timeout_label,
};
pub use params::{
    ParamDiagnostic, ParamError, ParamKind, ParamRow, missing_parameters, param_row,
    parameter_names, params_from_rows, parse_param,
};
pub(crate) use params::{from_json, to_json};
pub use request::{QueryFailure, QueryOutput, QueryRequest, QueryResult, RunKind};
pub use run::{MissingParameters, check, start};
pub use summary::{ResultSummary, plan_line, status_line, took_text, truncation_note};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod explain_tests;
