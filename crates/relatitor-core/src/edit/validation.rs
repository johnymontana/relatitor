//! Validate the proposed final state without running a single write (#73).
//! The writer lease keeps committed data stable between the last check and
//! the transaction. The engine remains the authority at transaction time.

mod data;
mod rules;
#[cfg(test)]
mod tests;

use super::{Change, Stage};
use crate::catalog::{self, SchemaProperties};
use crate::engine::EngineSession;
use crate::ontology::{self, Document};
use crate::session::{CancelToken, Params, Pending, RunOptions, Session, SessionError};

/// A constraint blocks. A mismatch with a stored ontology can be acknowledged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub index: usize,
    /// The key to mark in Review for a missing ontology property.
    pub missing_property: Option<String>,
    pub blocking: bool,
    pub rule: String,
    pub message: String,
    pub fix: String,
}

impl Problem {
    fn new(
        index: usize,
        blocking: bool,
        rule: &str,
        message: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self {
            index,
            missing_property: None,
            blocking,
            rule: rule.into(),
            message: message.into(),
            fix: fix.into(),
        }
    }

    pub fn description(&self) -> String {
        format!(
            "Change {} · {} · {} {}",
            self.index + 1,
            self.rule,
            self.message,
            self.fix
        )
    }
}

/// Never accept a previous override after a stage edit, database switch or
/// a change to the reported warnings. Fields are private to the validator.
#[derive(Clone, PartialEq)]
pub struct Validation {
    worker: std::thread::ThreadId,
    revision: u64,
    changes: Vec<Change>,
    problems: Vec<Problem>,
}

impl Validation {
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }
    pub fn blocked(&self) -> bool {
        self.problems.iter().any(|p| p.blocking)
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

impl Stage {
    /// Read the constraints and ontology for this stage on the session worker.
    pub fn validate(&self, session: &Session, options: RunOptions) -> Pending<Validation> {
        let changes = self.changes().cloned().collect();
        let revision = self.revision();
        session.submit(move |engine, cancel| check(engine, changes, revision, &options, cancel))
    }
}

pub(super) fn check(
    engine: &mut dyn EngineSession,
    changes: Vec<Change>,
    revision: u64,
    options: &RunOptions,
    cancel: &CancelToken,
) -> Result<Validation, SessionError> {
    let mut report = Validation {
        worker: std::thread::current().id(),
        revision,
        changes,
        problems: Vec::new(),
    };
    if report.changes.is_empty() {
        return Ok(report);
    }
    let options = options.as_background();
    let mut schema = SchemaProperties::default();
    let constraints = catalog::read_constraints(
        |statement| engine.run(statement, &Params::new(), &options, cancel),
        &mut schema,
    )?;
    let document = ontology::read(engine, &options, cancel)?
        .map(Document::parse)
        .transpose()
        .map_err(|_| SessionError::Engine {
            message:
                "Could not check the stored ontology. Validate it in Ontology before committing."
                    .into(),
        })?;
    if constraints.is_empty() && document.is_none() {
        return Ok(report);
    }
    let mut read = |statement: &str, params: &Params| {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        engine.run(statement, params, &options, cancel)
    };
    let overlay = data::overlay(
        &report.changes,
        document.is_some(),
        &mut read,
        &mut report.problems,
    )?;
    rules::constraints(
        &overlay,
        &schema,
        &constraints,
        &mut read,
        &mut report.problems,
    )?;
    if let Some(doc) = document {
        rules::ontology(&overlay, doc.model(), &mut report.problems);
    }
    report.problems.sort_by_key(|p| (!p.blocking, p.index));
    Ok(report)
}
