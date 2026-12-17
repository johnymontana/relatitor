//! Validate the proposed final state without running a single write (#73).
//! The writer lease keeps committed data stable between the last check and
//! the transaction. The engine remains the authority at transaction time.

mod data;
mod rules;
#[cfg(test)]
mod tests;

use super::{Change, Stage, Target};
use crate::catalog::{self, SchemaProperties};
use crate::engine::EngineSession;
use crate::ontology::{self, Document};
use crate::result::{Map, Value};
use crate::session::{CancelToken, Params, Pending, RunOptions, Session, SessionError};
use std::collections::{BTreeMap, BTreeSet};

/// A constraint blocks. A mismatch with a stored ontology can be acknowledged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub index: usize,
    /// The key to mark in Review for a missing required property.
    pub missing_property: Option<String>,
    // The final value can come from a CREATE map or a relabelled target.
    // Keep the bounded display text rather than another copy of the value.
    typed_property: Option<String>,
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
            typed_property: None,
            blocking,
            rule: rule.into(),
            message: message.into(),
            fix: fix.into(),
        }
    }

    fn with_value(mut self, key: &str, value: &Value) -> Self {
        let (typed, _) = super::review::typed_value(Some(value), false);
        self.typed_property = Some(format!("{key} · {typed}"));
        self
    }

    /// Distinguish individual issues even when they share one statement.
    pub fn review_marker(&self) -> String {
        if let Some(key) = &self.missing_property {
            format!("Missing required property · {key}")
        } else if let Some(field) = &self.typed_property {
            format!("Check {field}")
        } else {
            self.message.clone()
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

/// One lease baseline per edited element. The final value already lives
/// in the reviewed script, at the last write to each key.
#[derive(Clone, PartialEq)]
struct ReviewedFields {
    caption: String,
    original: Map,
    last: BTreeMap<String, usize>,
    deleted: bool,
}

/// Net effect of all statements on one field, including grouped changes.
/// A NULL parameter removes the key, but remains distinct from REMOVE.
pub struct PropertyDiff<'a> {
    pub caption: &'a str,
    pub before: Option<&'a Value>,
    pub after: Option<&'a Value>,
    pub deleted: bool,
    pub last: usize,
}

/// Never accept a previous override after a stage edit, database switch or
/// a change to the reported warnings. Fields are private to the validator.
#[derive(Clone, PartialEq)]
pub struct Validation {
    worker: std::thread::ThreadId,
    revision: u64,
    changes: Vec<Change>,
    fields: BTreeMap<Target, ReviewedFields>,
    problems: Vec<Problem>,
}

impl Validation {
    pub fn property_diff(&self, index: usize) -> Option<PropertyDiff<'_>> {
        let (Change::SetProperty { target, key, .. } | Change::RemoveProperty { target, key }) =
            self.changes.get(index)?
        else {
            return None;
        };
        let fields = self.fields.get(target)?;
        let last = *fields.last.get(key)?;
        Some(PropertyDiff {
            caption: &fields.caption,
            before: fields.original.get(key),
            after: match &self.changes[last] {
                Change::SetProperty { value, .. } if !fields.deleted => Some(value),
                _ => None,
            },
            deleted: fields.deleted,
            last,
        })
    }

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
        fields: BTreeMap::new(),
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
    if constraints.is_empty()
        && document.is_none()
        && !report.changes.iter().any(|c| {
            matches!(
                c,
                Change::SetProperty { .. } | Change::RemoveProperty { .. }
            )
        })
    {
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
    let detached = report
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::DeleteNode { id, detach: true } => Some(*id),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    for (target, entity) in overlay {
        if !entity.changed.is_empty() {
            let deleted = entity.deleted
                || entity
                    .ends
                    .is_some_and(|(a, b)| detached.contains(&a) || detached.contains(&b));
            report.fields.insert(
                target,
                ReviewedFields {
                    caption: entity.caption,
                    original: entity.original,
                    last: entity.changed,
                    deleted,
                },
            );
        }
    }
    report.problems.sort_by_key(|p| (!p.blocking, p.index));
    Ok(report)
}
