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
use std::borrow::Cow;
use std::collections::BTreeMap;

// Borrow long strings so capturing evidence or folding a diff does not
// require copying the full stored text.
pub(super) fn value_text(value: &Value) -> Cow<'_, str> {
    match value {
        Value::String(text) => Cow::Borrowed(text),
        _ => Cow::Owned(crate::result::table::cell_text(value)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Marker {
    Message,
    Missing(String),
    Value {
        key: String,
        kind: &'static str,
        sample: String,
    },
}

/// A constraint blocks. A mismatch with a stored ontology can be acknowledged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub index: usize,
    pub(super) marker: Marker,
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
            marker: Marker::Message,
            blocking,
            rule: rule.into(),
            message: message.into(),
            fix: fix.into(),
        }
    }

    fn with_missing(mut self, key: &str) -> Self {
        self.marker = Marker::Missing(key.to_owned());
        self
    }

    fn with_value(mut self, key: &str, value: &Value) -> Self {
        // The value may come from a CREATE map or an existing relabelled
        // target. Retain a bounded prefix, without Review's quoting or ellipsis.
        self.marker = Marker::Value {
            key: key.to_owned(),
            kind: value.type_name(),
            sample: value_text(value).chars().take(80).collect(),
        };
        self
    }

    pub fn missing_property(&self) -> Option<&str> {
        match &self.marker {
            Marker::Missing(key) => Some(key),
            _ => None,
        }
    }

    fn same_warning(&self, other: &Self) -> bool {
        self.index == other.index
            && self.blocking == other.blocking
            && self.rule == other.rule
            && self.message == other.message
            && self.fix == other.fix
            && match (&self.marker, &other.marker) {
                (
                    Marker::Value { key, kind, .. },
                    Marker::Value {
                        key: other_key,
                        kind: other_kind,
                        ..
                    },
                ) => key == other_key && kind == other_kind,
                (a, b) => a == b,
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
    // Compare the complete staged values and warning identities. Captions
    // and bounded samples are for display only.
    pub(super) fn acknowledged_by(&self, prior: &Self) -> bool {
        self.worker == prior.worker
            && self.revision == prior.revision
            && self.changes == prior.changes
            && self.problems.len() == prior.problems.len()
            && self
                .problems
                .iter()
                .zip(&prior.problems)
                .all(|(a, b)| a.same_warning(b))
    }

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
    let mut overlay = data::load(&report.changes, document.is_some(), &mut read)?;
    data::replay(&mut overlay, &report.changes, &mut report.problems);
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
    report.fields = data::reviewed_fields(overlay, &report.changes);
    report.problems.sort_by_key(|p| (!p.blocking, p.index));
    Ok(report)
}
