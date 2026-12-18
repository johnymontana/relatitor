//! The ontology service (issue #62, ADR-0035).
//!
//! Read from the database's existing preview session. Files, drafts and
//! edits go through [`Document::parse`] without opening a store. Only
//! [`commit`] enters edit mode, for one specific confirmed change. Saving a
//! document and replacing the graph type are separate decisions.

pub mod draft;
pub mod drift;
mod review;
pub mod studio;
pub mod yaml;
pub use review::{ChangeGroups, Review, Revision, RevisionComparison, SaveError, history};

use std::path::Path;

use crate::engine::{EngineSession, RelateEngine};
use crate::result::{ResultSet, Value};
use crate::session::{CancelToken, Location, Params, Pending, RunOptions, Session, SessionError};

pub use crate::engine::ontology::{
    Constraint, ConstraintType, Document, GraphModel, Labels, MAX_SUPPORTED_SPEC_VERSION,
    Neo4jType, Node, PINNED_SCHEMA_URI, Position, Problem, Property, Relationship,
    RelationshipTarget,
};
pub(crate) use crate::engine::ontology::{IndexMap, required_keys};

/// The trimmed, case-sensitive metadata of a validated ontology document.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DocumentMetadata {
    pub name: Option<String>,
    pub id: Option<String>,
    pub version: Option<String>,
}

impl Document {
    pub fn metadata(&self) -> DocumentMetadata {
        fn optional(text: &str) -> Option<String> {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        }
        let model = self.model();
        DocumentMetadata {
            name: optional(&model.name),
            id: optional(&model.id),
            version: optional(&model.version),
        }
    }
}

const GET: &str = "CALL db.ontology.get()";
const SET: &str = "CALL db.ontology.set($ontology)";
const DROP: &str = "CALL db.ontology.drop()";
const APPLY: &str = "CALL db.ontology.apply()";

/// Get the current document as YAML, or `None` when there is none.
/// The session's ordinary statement queue and Stop apply to this read.
pub fn get(session: &Session, options: RunOptions) -> Pending<Option<String>> {
    session.submit(move |engine, cancel| read(engine, &options, cancel))
}

/// Also used inside a session job that reads schema and indexes for Ask.
pub(crate) fn read(
    engine: &mut dyn EngineSession,
    options: &RunOptions,
    cancel: &CancelToken,
) -> Result<Option<String>, SessionError> {
    let mut result = engine.run(GET, &Params::new(), &options.as_background(), cancel)?;
    if result.rows.len() == 1
        && result.rows[0].len() == 1
        && result.column_index("ontology") == Some(0)
    {
        match result.rows[0].pop() {
            Some(Value::Null) => return Ok(None),
            Some(Value::String(yaml)) => return Ok(Some(yaml)),
            _ => {}
        }
    }
    Err(SessionError::Engine {
        message: "db.ontology.get did not return one ontology document or null".into(),
    })
}

/// A stored document observed in one snapshot, including the bytes of invalid YAML.
pub(crate) enum StoredDocument {
    Absent,
    Valid(Box<Document>),
    Invalid {
        source: String,
        problems: Vec<Problem>,
    },
    PreviewDisabled,
}

impl StoredDocument {
    pub(crate) fn parse(source: String) -> Self {
        match Document::parse(&source) {
            Ok(document) => Self::Valid(Box::new(document)),
            Err(problems) => Self::Invalid { source, problems },
        }
    }
}

/// Read and validate the stored document within the caller's engine job.
pub(crate) fn read_document(
    engine: &mut dyn EngineSession,
    options: &RunOptions,
    cancel: &CancelToken,
    preview: bool,
) -> Result<StoredDocument, SessionError> {
    if !preview {
        return Ok(StoredDocument::PreviewDisabled);
    }
    read(engine, options, cancel)
        .map(|yaml| yaml.map_or(StoredDocument::Absent, StoredDocument::parse))
}

pub(crate) fn observe(session: &Session) -> Pending<StoredDocument> {
    let preview = session.ontology_preview();
    session.submit(move |engine, cancel| {
        read_document(engine, &RunOptions::background(), cancel, preview)
    })
}

/// A reviewed edit. For a file, load it with [`Document::from_file`] and
/// review that document. Save uses the bytes reviewed even if the file changes.
#[derive(Debug)]
pub enum ConfirmedEdit<'a> {
    /// Replace just the ontology document, leaving the graph type unchanged.
    Save(&'a Document),
    /// Remove the document. An empty draft cannot accidentally do this.
    Drop,
    /// Replace the graph type with the stored ontology's constraints. This
    /// can drop existing constraints. Keep the engine's report of skipped
    /// entries and the counts of created and dropped constraints.
    ApplyGraphType,
}

/// Commit one confirmed ontology edit to an existing store. This blocks,
/// so call off the UI thread. Show Editing for the duration and release any
/// local snapshot first (a .rl writer excludes even the app's own reader).
/// Reopen the reader when this returns, including on failure.
///
/// `expected` is exactly what [`get`] returned for the diff. Check it again
/// under the lease so a stale confirmation cannot overwrite someone else's
/// document. The writer session and its grant never reach the caller.
pub fn commit(
    path: &Path,
    expected: Option<&str>,
    edit: ConfirmedEdit<'_>,
    options: RunOptions,
) -> Result<ResultSet, SessionError> {
    commit_checked(path, expected, edit, options, || Ok(()))
}

fn commit_checked(
    path: &Path,
    expected: Option<&str>,
    edit: ConfirmedEdit<'_>,
    options: RunOptions,
    check_destination: impl FnOnce() -> Result<(), SessionError>,
) -> Result<ResultSet, SessionError> {
    let (statement, params) = match edit {
        ConfirmedEdit::Save(doc) => (
            SET,
            Params::from([("ontology".into(), Value::String(doc.source().to_owned()))]),
        ),
        ConfirmedEdit::Drop => (DROP, Params::new()),
        ConfirmedEdit::ApplyGraphType => (APPLY, Params::new()),
    };
    let options = options.as_background();
    let writer = Session::open_writer(
        &RelateEngine,
        &Location::path(path),
        options.safe_mode.unwrap_or(true),
    )?;
    if get(&writer, options).wait()?.as_deref() != expected {
        return Err(SessionError::Unsupported {
            message: "the ontology changed since review. Reload it and review the change again"
                .into(),
        });
    }
    check_destination()?;
    writer.run(statement, params, options).wait()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_keeps_the_background_guardrails() {
        crate::engine::recording::assert_background_reads(&[GET], |session, options| {
            assert_eq!(get(session, options).wait().unwrap(), None);
        });
    }
}
