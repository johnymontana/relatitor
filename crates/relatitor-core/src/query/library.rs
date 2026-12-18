//! The library of saved queries, kept for every database (issue #54): the
//! rules the Query sidebar's Library section follows.
//!
//! A library query is a [`SavedQuery`], as a database's saved statements are
//! (`super::saved`): a name, a description, the statement and its parameters,
//! each value with its type when it keeps them, or the names alone. The
//! settings store keeps the library beside the databases' own lists (schema
//! version 5, `crate::settings`).
//!
//! - Move and copy between a database's list and the library:
//!   [`copy_to_library`], [`move_to_library`], [`copy_to_database`] and
//!   [`move_to_database`]. A name the other list has is refused, never
//!   changed on its own.
//! - The check before a library query runs on a database: it is planned with
//!   `EXPLAIN` ([`check_request`]) and the outcome read by [`check_outcome`].
//!   A warning, such as an unknown label, type or property, stops the run
//!   until the person says to go on. Safe mode will not plan a read with no
//!   `LIMIT` (Relate 1.6.0): the check then says it cannot check, and why
//!   ([`CANNOT_CHECK_TEXT`]), and the person can still run it.
//! - Export and import: [`export_json`] writes the versioned JSON that
//!   [`import_json`] reads back, and [`export_cypher`] writes the statements
//!   with their names, descriptions and parameters as comments, for reading
//!   and for the `relate` CLI. A file to import is untrusted: it is bounded
//!   in size, every field is checked and bounded, and nothing in it is run.
//!
//! The bounds are provisional: [`MAX_IMPORT_BYTES`], [`MAX_LIBRARY_QUERIES`],
//! [`MAX_DESCRIPTION_CHARS`], [`MAX_STATEMENT_CHARS`], [`MAX_PARAMETERS`] and
//! [`MAX_VALUE_DEPTH`]. A name follows [`super::saved::check_name`].

use std::fmt;

use serde::{Deserialize, Serialize};

use super::params::{ParamKind, param_row};
use super::request::{QueryFailure, QueryRequest, QueryResult, RunKind};
use super::saved::{MAX_SAVED_NAME, SavedNameError, check_name, find};
use crate::cypher::{TokenKind, tokenize};
use crate::result::{Category, Notification, Value};
use crate::session::{Params, Rejection, RunOptions, SessionError};
use crate::settings::{LibraryConflict, LibraryMove, SavedParameter, SavedQuery};

#[cfg(test)]
mod tests;

/// The `format` of a library file.
pub const LIBRARY_FORMAT: &str = "relatitor-query-library";

/// The `version` of a library file this build writes, and the newest it reads.
pub const LIBRARY_VERSION: u32 = 1;

/// The largest file [`import_json`] reads, in bytes: 1 MiB. Provisional.
pub const MAX_IMPORT_BYTES: usize = 1 << 20;

/// The most queries the library holds, and a file may hold. Provisional.
pub const MAX_LIBRARY_QUERIES: usize = 500;

/// The longest description, in characters. Provisional.
pub const MAX_DESCRIPTION_CHARS: usize = 2_000;

/// The longest statement, in characters. Provisional.
pub const MAX_STATEMENT_CHARS: usize = 100_000;

/// The most parameters one query has. Provisional.
pub const MAX_PARAMETERS: usize = 64;

/// How deep lists and maps may nest in one parameter value. Provisional.
pub const MAX_VALUE_DEPTH: usize = 16;

/// What the check says when safe mode will not plan the statement: the same
/// "add a LIMIT" as the Explain notice (issue #218).
pub const CANNOT_CHECK_TEXT: &str = "Cannot check this statement here: safe mode will not plan a \
     read without a LIMIT. Add a LIMIT, or run it as it is.";

// --- Move and copy -------------------------------------------------------------

/// Where a query is moved or copied to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// The library, kept for every database.
    Library,
    /// The saved statements of the database showing.
    Database,
}

/// Why a move or a copy was refused. Nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    /// No query of that name is in the list it was to come from.
    NotFound,
    /// The destination already has a query of that name, case ignored.
    NameTaken(Destination),
    /// The name cannot be kept: empty or too long.
    BadName(SavedNameError),
    /// The library holds [`MAX_LIBRARY_QUERIES`] already.
    LibraryFull,
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("That query is no longer there."),
            Self::NameTaken(Destination::Library) => f.write_str(
                "The library already has a query with this name. Rename one of them first.",
            ),
            Self::NameTaken(Destination::Database) => f.write_str(
                "This database already has a saved query with this name. Rename one of them \
                 first.",
            ),
            Self::BadName(err) => err.fmt(f),
            Self::LibraryFull => LibraryConflict::Capacity.fmt(f),
        }
    }
}

impl std::error::Error for TransferError {}

/// The inserted name for the sidebar and the exact rows for the writer.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferRows {
    pub name: String,
    pub movement: Option<LibraryMove>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Copy,
    Move,
}

struct Inserted {
    source: usize,
    added: usize,
}

/// Validate both lists and append the destination. The caller can now
/// apply the source removal in memory or pair it with a settings write.
fn transfer_between(
    from: &[SavedQuery],
    to: &mut Vec<SavedQuery>,
    name: &str,
    destination: Destination,
) -> Result<Inserted, TransferError> {
    let index = find(from, name).ok_or(TransferError::NotFound)?;
    if destination == Destination::Library && to.len() >= MAX_LIBRARY_QUERIES {
        return Err(TransferError::LibraryFull);
    }
    let mut query = from[index].clone();
    query.name = check_name(to, &query.name, None).map_err(|err| match err {
        SavedNameError::Taken => TransferError::NameTaken(destination),
        other => TransferError::BadName(other),
    })?;
    to.push(query);
    Ok(Inserted {
        source: index,
        added: to.len() - 1,
    })
}

/// Moves the query named `name` from `from` to the end of `to`: copied, then
/// removed from `from` only once the copy is in.
fn move_between(
    from: &mut Vec<SavedQuery>,
    to: &mut Vec<SavedQuery>,
    name: &str,
    destination: Destination,
) -> Result<usize, TransferError> {
    let rows = transfer_between(from, to, name, destination)?;
    from.remove(rows.source);
    Ok(rows.added)
}

/// Stage a Library edit and resolve the optional source of an atomic move.
pub fn transfer_to_library(
    saved: &[SavedQuery],
    library: &mut Vec<SavedQuery>,
    name: &str,
    action: Transfer,
) -> Result<TransferRows, TransferError> {
    let rows = transfer_between(saved, library, name, Destination::Library)?;
    let added = &library[rows.added];
    Ok(TransferRows {
        name: added.name.clone(),
        movement: (action == Transfer::Move).then(|| LibraryMove {
            source: saved[rows.source].clone(),
            destination: added.clone(),
        }),
    })
}

/// Copies the database's saved query `name` into the library. Its
/// parameters go with it as they are kept: values only when it keeps them.
pub fn copy_to_library(
    saved: &[SavedQuery],
    library: &mut Vec<SavedQuery>,
    name: &str,
) -> Result<usize, TransferError> {
    transfer_between(saved, library, name, Destination::Library).map(|rows| rows.added)
}

/// Moves the database's saved query `name` into the library.
pub fn move_to_library(
    saved: &mut Vec<SavedQuery>,
    library: &mut Vec<SavedQuery>,
    name: &str,
) -> Result<usize, TransferError> {
    move_between(saved, library, name, Destination::Library)
}

/// Copies library query `name` into a database's saved queries.
pub fn copy_to_database(
    library: &[SavedQuery],
    saved: &mut Vec<SavedQuery>,
    name: &str,
) -> Result<usize, TransferError> {
    transfer_between(library, saved, name, Destination::Database).map(|rows| rows.added)
}

/// Moves library query `name` into a database's saved queries.
pub fn move_to_database(
    library: &mut Vec<SavedQuery>,
    saved: &mut Vec<SavedQuery>,
    name: &str,
) -> Result<usize, TransferError> {
    move_between(library, saved, name, Destination::Database)
}

// --- The check -----------------------------------------------------------------

/// The request that checks `statement` before it runs: the same statement
/// and parameters, planned with `EXPLAIN` under the tab's guardrails
/// (ADR-0048). Nothing runs; the statement's text is not changed.
pub fn check_request(statement: String, params: Params, options: RunOptions) -> QueryRequest {
    QueryRequest {
        statement,
        params,
        kind: RunKind::Explain,
        ranked_origin: None,
        options,
    }
}

/// What the check found.
#[derive(Debug, Clone, PartialEq)]
pub enum CheckOutcome {
    /// The engine planned it with no warning: it runs.
    Clean,
    /// The engine warned about it, the unknown labels, types and properties
    /// first. It runs only when the person says so.
    Warnings(Vec<Notification>),
    /// Safe mode would not plan it: it cannot be checked here
    /// ([`CANNOT_CHECK_TEXT`]). The person may run it as it is.
    CannotCheckSafeMode,
    /// The check failed for another reason, such as a syntax error or a
    /// timeout. It does not run.
    Failed(SessionError),
}

impl CheckOutcome {
    /// One line for the debug start word `library-run:`: `clean`,
    /// `warnings: <codes>`, `cannot check` or `failed`.
    pub fn words(&self) -> String {
        match self {
            Self::Clean => "clean".to_owned(),
            Self::Warnings(warnings) => {
                let codes: Vec<&str> = warnings.iter().map(|n| n.code.as_str()).collect();
                format!("warnings: {}", codes.join(", "))
            }
            Self::CannotCheckSafeMode => "cannot check".to_owned(),
            Self::Failed(_) => "failed".to_owned(),
        }
    }
}

/// Whether `notification` is about a label, a relationship type or a
/// property key the store does not know.
pub fn is_unknown_name(notification: &Notification) -> bool {
    notification.category == Category::Unrecognized
        || [
            "UnknownLabelWarning",
            "UnknownRelationshipTypeWarning",
            "UnknownPropertyKeyWarning",
        ]
        .iter()
        .any(|code| notification.code.ends_with(code))
}

/// Reads how the check ended. A refusal by safe mode is
/// [`CheckOutcome::CannotCheckSafeMode`]; any other failure
/// [`CheckOutcome::Failed`]. A plan with a notification of warning severity
/// gives [`CheckOutcome::Warnings`], the unknown names first, then the others
/// in the engine's order; information alone, such as a missing index, is
/// [`CheckOutcome::Clean`].
pub fn check_outcome(outcome: Result<&QueryResult, &QueryFailure>) -> CheckOutcome {
    match outcome {
        Err(failure) => match &failure.error {
            SessionError::Rejected {
                reason: Rejection::SafeMode,
                ..
            } => CheckOutcome::CannotCheckSafeMode,
            other => CheckOutcome::Failed(other.clone()),
        },
        Ok(result) => {
            let mut warnings: Vec<Notification> = result
                .output
                .notifications()
                .iter()
                .filter(|n| n.is_warning())
                .cloned()
                .collect();
            // Stable: the engine's order within each group.
            warnings.sort_by_key(|n| !is_unknown_name(n));
            if warnings.is_empty() {
                CheckOutcome::Clean
            } else {
                CheckOutcome::Warnings(warnings)
            }
        }
    }
}

// --- Export --------------------------------------------------------------------

/// A library file, as written and read.
#[derive(Debug, Serialize)]
struct LibraryFile<'a> {
    format: &'a str,
    version: u32,
    queries: Vec<FileQuery>,
}

/// One query in a library file.
#[derive(Debug, Serialize, Deserialize)]
struct FileQuery {
    name: String,
    #[serde(default)]
    description: String,
    statement: String,
    /// Absent reads as true, as a saved query with no record of the switch.
    #[serde(default = "keeps_values_default")]
    keeps_values: bool,
    #[serde(default)]
    parameters: Vec<FileParameter>,
}

fn keeps_values_default() -> bool {
    true
}

/// One parameter in a library file. Its value, as the JSON of
/// [`Value`] that names its type, is there only when the query keeps values.
#[derive(Debug, Serialize, Deserialize)]
struct FileParameter {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
}

impl From<&SavedQuery> for FileQuery {
    fn from(query: &SavedQuery) -> Self {
        let parameters = if query.keeps_values {
            query
                .parameters
                .iter()
                .map(|p| FileParameter {
                    name: p.name.clone(),
                    value: Some(p.value.clone()),
                })
                .collect()
        } else {
            query
                .parameter_names
                .iter()
                .map(|name| FileParameter {
                    name: name.clone(),
                    value: None,
                })
                .collect()
        };
        Self {
            name: query.name.clone(),
            description: query.description.clone(),
            statement: query.statement.clone(),
            keeps_values: query.keeps_values,
            parameters,
        }
    }
}

/// The library as the versioned JSON [`import_json`] reads:
/// `{"format", "version", "queries": [{"name", "description", "statement",
/// "keeps_values", "parameters": [{"name", "value"}]}]}`. A value names its
/// type, and is written only for a query that keeps its values: the file
/// then holds them, and a value can be a secret. Ends in a line end.
pub fn export_json(queries: &[SavedQuery]) -> String {
    let file = LibraryFile {
        format: LIBRARY_FORMAT,
        version: LIBRARY_VERSION,
        queries: queries.iter().map(FileQuery::from).collect(),
    };
    let mut text = serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{}".to_owned());
    text.push('\n');
    text
}

/// The characters that end a line in a text editor or a Cypher comment.
fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// `text` as `//` comment lines, one per line of it, so that no line of it
/// can end the comment and be read as Cypher.
fn comment_lines(text: &str, out: &mut String) {
    for line in text.split(is_line_break) {
        out.push_str("//");
        if !line.is_empty() {
            out.push(' ');
            out.push_str(line);
        }
        out.push('\n');
    }
}

/// `text` on one line: each line break written as `\n`.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| {
            if is_line_break(c) {
                "\\n".to_owned()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// `statement` ended with `;`, on a line of its own when it ends in a `//`
/// comment, which would hide it.
fn terminated(statement: &str) -> String {
    let trimmed = statement.trim_end();
    if trimmed.ends_with(';') {
        return trimmed.to_owned();
    }
    let last = tokenize(trimmed)
        .into_iter()
        .rev()
        .find(|token| token.kind != TokenKind::Whitespace);
    let comment_last = last.is_some_and(|token| {
        token.kind == TokenKind::Comment && trimmed[token.range].starts_with("//")
    });
    if comment_last {
        format!("{trimmed}\n;")
    } else {
        format!("{trimmed};")
    }
}

/// The library as Cypher, for reading and for `relate query`: each query as
/// `//` comment lines (its name, its description, and each parameter as
/// `// $name: Kind = value` when its values are kept or `// $name` when they
/// are not), then its statement ending in `;`, then a blank line. A name or
/// a description with a line break stays inside the comment.
pub fn export_cypher(queries: &[SavedQuery]) -> String {
    let mut out = String::new();
    for query in queries {
        comment_lines(&query.name, &mut out);
        if !query.description.trim().is_empty() {
            comment_lines(&query.description, &mut out);
        }
        if query.keeps_values {
            for parameter in &query.parameters {
                let row = param_row(&parameter.name, &parameter.value);
                let line = if row.kind == ParamKind::Null {
                    format!("${}: {}", parameter.name, row.kind.title())
                } else {
                    format!("${}: {} = {}", parameter.name, row.kind.title(), row.text)
                };
                comment_lines(&one_line(&line), &mut out);
            }
        } else {
            for name in &query.parameter_names {
                comment_lines(&one_line(&format!("${name}")), &mut out);
            }
        }
        out.push_str(&terminated(&query.statement));
        out.push_str("\n\n");
    }
    out
}

// --- Import --------------------------------------------------------------------

/// Why a whole file was refused. Nothing was added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    /// Larger than [`MAX_IMPORT_BYTES`]; it was not read further.
    TooLarge { bytes: u64 },
    /// Not JSON, or nested too deep to read.
    NotJson(String),
    /// JSON, but not a Relatitor query library.
    WrongFormat,
    /// A version this build cannot read: newer than [`LIBRARY_VERSION`], or
    /// not a version at all.
    UnsupportedVersion(String),
    /// More than [`MAX_LIBRARY_QUERIES`] queries.
    TooManyQueries(usize),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { bytes } => write!(
                f,
                "The file is {bytes} bytes; a library file can be at most {MAX_IMPORT_BYTES} bytes."
            ),
            Self::NotJson(err) => write!(f, "The file is not readable JSON: {err}."),
            Self::WrongFormat => write!(
                f,
                "The file is not a Relatitor query library: its format is not \
                 \"{LIBRARY_FORMAT}\"."
            ),
            Self::UnsupportedVersion(found) => write!(
                f,
                "The file's version is {found}; this app reads version {LIBRARY_VERSION}."
            ),
            Self::TooManyQueries(n) => write!(
                f,
                "The file has {n} queries; a library holds at most {MAX_LIBRARY_QUERIES}."
            ),
        }
    }
}

impl std::error::Error for ImportError {}

/// Why one query in a file was left out. The others were read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// Not an object with a name and a statement of the right types.
    Malformed(String),
    /// The name is empty or too long.
    BadName(SavedNameError),
    /// Longer than [`MAX_DESCRIPTION_CHARS`].
    DescriptionTooLong,
    /// The statement is empty.
    EmptyStatement,
    /// Longer than [`MAX_STATEMENT_CHARS`].
    StatementTooLong,
    /// More than [`MAX_PARAMETERS`].
    TooManyParameters,
    /// A parameter name that is not a plain name.
    BadParameterName(String),
    /// Two parameters with one name.
    DuplicateParameter(String),
    /// A query that keeps its values has a parameter with none.
    MissingValue(String),
    /// A value that is not a parameter the Params panel can hold, such as a
    /// node, a relationship or a path.
    UnsupportedValue { parameter: String, kind: String },
    /// Lists or maps nested deeper than [`MAX_VALUE_DEPTH`].
    ValueTooDeep(String),
    /// The library holds [`MAX_LIBRARY_QUERIES`] already.
    LibraryFull,
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(err) => write!(f, "it could not be read ({err})"),
            Self::BadName(SavedNameError::Empty) => f.write_str("it has no name"),
            Self::BadName(SavedNameError::TooLong) => {
                write!(f, "its name is longer than {MAX_SAVED_NAME} characters")
            }
            Self::BadName(SavedNameError::Taken) => f.write_str("its name is taken"),
            Self::DescriptionTooLong => write!(
                f,
                "its description is longer than {MAX_DESCRIPTION_CHARS} characters"
            ),
            Self::EmptyStatement => f.write_str("its statement is empty"),
            Self::StatementTooLong => write!(
                f,
                "its statement is longer than {MAX_STATEMENT_CHARS} characters"
            ),
            Self::TooManyParameters => {
                write!(f, "it has more than {MAX_PARAMETERS} parameters")
            }
            Self::BadParameterName(name) => {
                write!(f, "the parameter name {name:?} is not a plain name")
            }
            Self::DuplicateParameter(name) => write!(f, "the parameter ${name} is listed twice"),
            Self::MissingValue(name) => write!(f, "the parameter ${name} has no value"),
            Self::UnsupportedValue { parameter, kind } => write!(
                f,
                "the parameter ${parameter} is a {kind}, which a parameter cannot hold here"
            ),
            Self::ValueTooDeep(name) => write!(
                f,
                "the value of ${name} nests deeper than {MAX_VALUE_DEPTH} levels"
            ),
            Self::LibraryFull => {
                write!(f, "the library already holds {MAX_LIBRARY_QUERIES} queries")
            }
        }
    }
}

/// What an import found. Nothing in it was run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportReport {
    /// The queries to add to the end of the library, in the file's order,
    /// each under the name it is kept by.
    pub added: Vec<SavedQuery>,
    /// The queries whose name the library already had, case ignored: the
    /// name in the file, and the name given, such as `People (2)`.
    pub renamed: Vec<(String, String)>,
    /// The queries left out: the name in the file, or `query N` when it has
    /// none, and why.
    pub skipped: Vec<(String, SkipReason)>,
}

impl ImportReport {
    /// The report in words, one sentence per line: what was added, what was
    /// renamed and what was left out, and that nothing ran.
    pub fn words(&self) -> String {
        let mut lines = Vec::new();
        let n = self.added.len();
        lines.push(match n {
            0 => "No query was added to the library.".to_owned(),
            1 => "1 query was added to the library; nothing was run.".to_owned(),
            n => format!("{n} queries were added to the library; nothing was run."),
        });
        for (from, to) in &self.renamed {
            lines.push(format!(
                "{from} is kept as {to}: the library had that name."
            ));
        }
        for (name, reason) in &self.skipped {
            lines.push(format!("{name} was left out: {reason}."));
        }
        lines.join("\n")
    }
}

/// `name` short and on one line, for a report about a query the file names
/// badly.
fn shown_name(name: &str) -> String {
    let line = one_line(name.trim());
    if line.chars().count() <= MAX_SAVED_NAME {
        return line;
    }
    let cut: String = line.chars().take(MAX_SAVED_NAME - 1).collect();
    format!("{cut}…")
}

/// Whether `name` is a plain parameter name: a letter or `_`, then letters,
/// digits and `_`, at most [`MAX_SAVED_NAME`] characters.
fn is_parameter_name(name: &str) -> bool {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_');
    first_ok
        && name.chars().count() <= MAX_SAVED_NAME
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// The name of a value's kind, for a report.
fn kind_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Boolean(_) => "boolean",
        Value::Integer(_) => "integer",
        Value::Float(_) => "float",
        Value::String(_) => "string",
        Value::Bytes(_) => "byte array",
        Value::List(_) => "list",
        Value::Map(_) => "map",
        Value::Node(_) => "node",
        Value::Relationship(_) => "relationship",
        Value::Path(_) => "path",
        Value::Point(_) => "point",
        Value::Date(_) => "date",
        Value::Time(_) => "time",
        Value::LocalTime(_) => "local time",
        Value::LocalDateTime(_) => "local datetime",
        Value::DateTime(_) => "datetime",
        Value::Duration(_) => "duration",
        Value::Vector(_) => "vector",
        Value::Uuid(_) => "UUID",
    }
}

/// Checks that `value` is one the Params panel can hold and give back as it
/// was: a number, a boolean, null, a string, a date, a datetime, a duration,
/// or a list or map of numbers, booleans, nulls and strings (`param_row`).
fn check_value(parameter: &str, value: &Value) -> Result<(), SkipReason> {
    fn json_kind(value: &Value, depth: usize) -> Result<(), Option<&'static str>> {
        if depth > MAX_VALUE_DEPTH {
            return Err(None);
        }
        match value {
            Value::Null | Value::Boolean(_) | Value::Integer(_) | Value::String(_) => Ok(()),
            Value::Float(f) if f.is_finite() => Ok(()),
            Value::List(items) => items.iter().try_for_each(|v| json_kind(v, depth + 1)),
            Value::Map(entries) => entries.values().try_for_each(|v| json_kind(v, depth + 1)),
            other => Err(Some(kind_name(other))),
        }
    }
    let unsupported = |kind: &str| SkipReason::UnsupportedValue {
        parameter: parameter.to_owned(),
        kind: kind.to_owned(),
    };
    match value {
        Value::Date(_) | Value::DateTime(_) | Value::LocalDateTime(_) | Value::Duration(_) => {
            Ok(())
        }
        Value::Float(f) if !f.is_finite() => Err(unsupported("float that is not a number")),
        other => json_kind(other, 0).map_err(|kind| match kind {
            Some(kind) => unsupported(kind),
            None => SkipReason::ValueTooDeep(parameter.to_owned()),
        }),
    }
}

/// One query of a file, checked, under its trimmed name; whether the name is
/// free is decided by the caller.
fn read_query(raw: &serde_json::Value) -> Result<SavedQuery, SkipReason> {
    let file: FileQuery = serde_json::from_value(raw.clone())
        .map_err(|err| SkipReason::Malformed(err.to_string()))?;
    let name = check_name(&[], &file.name, None).map_err(SkipReason::BadName)?;
    if file.description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(SkipReason::DescriptionTooLong);
    }
    if file.statement.trim().is_empty() {
        return Err(SkipReason::EmptyStatement);
    }
    if file.statement.chars().count() > MAX_STATEMENT_CHARS {
        return Err(SkipReason::StatementTooLong);
    }
    if file.parameters.len() > MAX_PARAMETERS {
        return Err(SkipReason::TooManyParameters);
    }
    let mut seen: Vec<&str> = Vec::new();
    for parameter in &file.parameters {
        if !is_parameter_name(&parameter.name) {
            return Err(SkipReason::BadParameterName(shown_name(&parameter.name)));
        }
        if seen.contains(&parameter.name.as_str()) {
            return Err(SkipReason::DuplicateParameter(parameter.name.clone()));
        }
        seen.push(&parameter.name);
    }
    let (parameters, parameter_names) = if file.keeps_values {
        let mut parameters = Vec::new();
        for parameter in &file.parameters {
            let value = parameter
                .value
                .as_ref()
                .ok_or_else(|| SkipReason::MissingValue(parameter.name.clone()))?;
            check_value(&parameter.name, value)?;
            parameters.push(SavedParameter {
                name: parameter.name.clone(),
                value: value.clone(),
            });
        }
        (parameters, Vec::new())
    } else {
        // A query that keeps no values keeps none from a file either.
        let names = file.parameters.iter().map(|p| p.name.clone()).collect();
        (Vec::new(), names)
    };
    Ok(SavedQuery {
        name,
        description: file.description,
        statement: file.statement,
        parameters,
        keeps_values: file.keeps_values,
        parameter_names,
    })
}

/// The first of `name (2)`, `name (3)`, ... that `taken` does not have,
/// cut so that it is never longer than [`MAX_SAVED_NAME`] characters.
fn free_name(taken: &[SavedQuery], name: &str) -> String {
    for n in 2..=taken.len() + 2 {
        let suffix = format!(" ({n})");
        let room = MAX_SAVED_NAME - suffix.chars().count();
        let base: String = name.chars().take(room).collect();
        let candidate = format!("{}{suffix}", base.trim_end());
        if let Ok(free) = check_name(taken, &candidate, None) {
            return free;
        }
    }
    // Unreachable: `taken` cannot hold every one of `taken.len() + 1` names.
    format!("{name} ({})", taken.len() + 2)
}

/// Reads a library file that [`export_json`] wrote, or a person wrote in its
/// format, to add to `existing`. The file is untrusted:
///
/// - more than [`MAX_IMPORT_BYTES`] is refused before it is parsed;
/// - a format other than [`LIBRARY_FORMAT`], or a version above
///   [`LIBRARY_VERSION`], is refused with words;
/// - each query is checked: a name, a description, a statement and
///   parameters within their bounds, parameter names that are plain names
///   and appear once, and values the Params panel can hold (no node,
///   relationship or path). One that fails is left out and reported;
/// - a name the library has, or an earlier query in the file took, is given
///   ` (2)`, ` (3)` and so on, and reported.
///
/// It runs nothing and opens no store: it only reads `bytes`.
pub fn import_json(bytes: &[u8], existing: &[SavedQuery]) -> Result<ImportReport, ImportError> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge {
            bytes: bytes.len() as u64,
        });
    }
    // serde_json stops at 128 levels of nesting, with an error, not a crash.
    let root: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|err| ImportError::NotJson(err.to_string()))?;
    let object = root.as_object().ok_or(ImportError::WrongFormat)?;
    if object.get("format").and_then(serde_json::Value::as_str) != Some(LIBRARY_FORMAT) {
        return Err(ImportError::WrongFormat);
    }
    match object.get("version") {
        Some(serde_json::Value::Number(n))
            if n.as_u64()
                .is_some_and(|v| (1..=u64::from(LIBRARY_VERSION)).contains(&v)) => {}
        Some(other) => {
            return Err(ImportError::UnsupportedVersion(shown_name(
                &other.to_string(),
            )));
        }
        None => return Err(ImportError::UnsupportedVersion("missing".to_owned())),
    }
    let queries = object
        .get("queries")
        .and_then(serde_json::Value::as_array)
        .ok_or(ImportError::WrongFormat)?;
    if queries.len() > MAX_LIBRARY_QUERIES {
        return Err(ImportError::TooManyQueries(queries.len()));
    }

    let mut taken: Vec<SavedQuery> = existing.to_vec();
    let mut report = ImportReport::default();
    for (at, raw) in queries.iter().enumerate() {
        let label = raw
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(shown_name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("query {}", at + 1));
        let mut query = match read_query(raw) {
            Ok(query) => query,
            Err(reason) => {
                report.skipped.push((label, reason));
                continue;
            }
        };
        if taken.len() >= MAX_LIBRARY_QUERIES {
            report.skipped.push((label, SkipReason::LibraryFull));
            continue;
        }
        if check_name(&taken, &query.name, None).is_err() {
            let given = free_name(&taken, &query.name);
            report.renamed.push((query.name.clone(), given.clone()));
            query.name = given;
        }
        taken.push(query.clone());
        report.added.push(query);
    }
    Ok(report)
}
