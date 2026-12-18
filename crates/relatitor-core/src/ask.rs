//! Ask context and generation (issues #59, #60, ADR-0032, ADR-0033).
//!
//! Build it afresh for each question with the target database's switches.
//! The preview and the request both use
//! [`AskContext::as_str`], including on a follow-up.
//! A [`Conversation`] starts a [`Turn`] that plans, repairs and runs reads.

mod category;
mod draft;
mod explain_failure;
mod starters;
mod turn;
pub use draft::{Draft, Rejection};
pub use explain_failure::failure_question;
pub use starters::{Starter, schema_starters};
pub use turn::{
    Answer, AskError, Attempt, Conversation, CorrectionPreview, MAX_ATTEMPTS, Outcome, Preview,
    PreviewChange, Progress, Question, Request, Trace, Turn,
};

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::Serialize;
use serde_json::json;

use crate::catalog::{
    self, ConstraintEntry, EntityKind, Owner, PropertyEntry, SchemaPattern, SchemaProperties,
};
use crate::engine::EngineSession;
use crate::fleet::compose;
use crate::result::{Column, ResultSet, Value};
use crate::session::{CancelToken, Params, Pending, RunOptions, Session, SessionError};
use crate::settings::AiDataSwitches;

/// A byte budget for the database context alone, independent of the model's
/// token accounting. The question, instructions and repair trace are separate.
pub const DEFAULT_CONTEXT_BYTES: usize = 16 * 1024;

/// Where the model's description of the graph came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextSource {
    Schema,
    Ontology,
}

/// Only the records that fit and were permitted. No raw result or unfiltered
/// catalog is retained. Debug output omits the text, which can contain data.
#[derive(Clone, PartialEq, Eq)]
pub struct AskContext {
    text: String,
    source: ContextSource,
    records: Vec<(Section, std::ops::Range<usize>)>,
    truncated: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Graph,
    Index,
    Sample,
    Row,
}

/// Borrowed JSON lines grouped for local review, in the original encoding.
#[derive(Default)]
pub struct ContextSections<'a> {
    pub graph: Vec<&'a str>,
    pub indexes: Vec<&'a str>,
    pub samples: Vec<&'a str>,
    pub rows: Vec<&'a str>,
}

impl fmt::Debug for AskContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AskContext")
            .field("source", &self.source)
            .field("bytes", &self.text.len())
            .field("samples", &self.samples())
            .field("rows", &self.rows())
            .field("truncated", &self.truncated)
            .finish()
    }
}

impl AskContext {
    /// The exact UTF-8 text to show and send, one JSON record per line.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn source(&self) -> ContextSource {
        self.source
    }

    pub fn sections(&self) -> ContextSections<'_> {
        let mut sections = ContextSections::default();
        for (section, range) in &self.records {
            let lines = match section {
                Section::Graph => &mut sections.graph,
                Section::Index => &mut sections.indexes,
                Section::Sample => &mut sections.samples,
                Section::Row => &mut sections.rows,
            };
            lines.push(&self.text[range.clone()]);
        }
        sections
    }

    fn count(&self, section: Section) -> usize {
        self.records
            .iter()
            .filter(|(kind, _)| *kind == section)
            .count()
    }

    /// The number of property samples included.
    pub fn samples(&self) -> usize {
        self.count(Section::Sample)
    }

    /// The number of rows included from the previous answer.
    pub fn rows(&self) -> usize {
        self.count(Section::Row)
    }

    /// Whether the byte budget left out any records.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    fn new(source: ContextSource) -> Self {
        Self {
            text: String::new(),
            source,
            records: Vec::new(),
            truncated: false,
        }
    }

    /// Keep a prefix of whole records. JSON quoting keeps newlines inside a
    /// name, ontology or value from introducing another record.
    fn push(&mut self, section: Section, record: impl Serialize, budget: usize) -> bool {
        let line = serde_json::to_string(&record).expect("context records serialize as JSON");
        let separator = usize::from(!self.text.is_empty());
        if line.len() + separator > budget - self.text.len() {
            self.truncated = true;
            return false;
        }
        if separator != 0 {
            self.text.push('\n');
        }
        let start = self.text.len();
        self.text.push_str(&line);
        self.records.push((section, start..self.text.len()));
        true
    }
}

/// Build one preview on the session thread. Pass `previous` only for a
/// follow-up in this database's conversation. With result sharing off, even
/// a supplied answer is dropped before the job starts.
///
/// Drop order when the budget runs out, from first dropped to last: trailing
/// answer rows, property samples, trailing schema entries, endpoint patterns,
/// indexes. A stored ontology replaces schema and patterns and comes first.
/// Each list uses catalog order, except the rows, which keep result order.
pub fn context(
    session: &Session,
    options: RunOptions,
    switches: AiDataSwitches,
    previous: Option<Arc<ResultSet>>,
    budget: usize,
) -> Pending<AskContext> {
    let options = options.as_background();
    let previous = previous.filter(|_| switches.result_rows);
    session.submit(move |engine, cancel| {
        let (mut output, _, _) = metadata(engine, cancel, options, switches.sample_values, budget)?;
        if !output.truncated
            && let Some(answer) = previous
        {
            for row in &answer.rows {
                check(cancel)?;
                if !output.push(
                    Section::Row,
                    AnswerRow {
                        columns: &answer.columns,
                        row,
                    },
                    budget,
                ) {
                    break;
                }
            }
        }
        check(cancel)?;
        Ok(output)
    })
}

/// Only the first member is sent to the provider. The catalog from the
/// same read job stays local so a draft can preserve the observed types.
pub(crate) type DraftContext = (
    AskContext,
    SchemaProperties,
    Vec<SchemaPattern>,
    Vec<ConstraintEntry>,
);

pub(crate) fn draft_context(
    session: &Session,
    options: RunOptions,
    sample_values: bool,
) -> Pending<DraftContext> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let (context, mut properties, patterns) = metadata(
            engine,
            cancel,
            options,
            sample_values,
            DEFAULT_CONTEXT_BYTES,
        )?;
        if context.source() != ContextSource::Schema || context.truncated() {
            return Ok((context, SchemaProperties::default(), Vec::new(), Vec::new()));
        }
        check(cancel)?;
        let constraints = catalog::read_constraints(
            |statement| engine.run(statement, &Params::new(), &options, cancel),
            &mut properties,
        )?;
        check(cancel)?;
        Ok((context, properties, patterns, constraints))
    })
}

fn metadata(
    engine: &mut dyn EngineSession,
    cancel: &CancelToken,
    options: RunOptions,
    sample_values: bool,
    budget: usize,
) -> Result<(AskContext, SchemaProperties, Vec<SchemaPattern>), SessionError> {
    let ontology = crate::ontology::read(engine, &options, cancel)?;
    let source = if ontology.is_some() {
        ContextSource::Ontology
    } else {
        ContextSource::Schema
    };
    let mut output = AskContext::new(source);
    let mut properties = SchemaProperties::default();
    let mut patterns = Vec::new();
    let mut run = |statement: &str| {
        check(cancel)?;
        engine.run(statement, &Params::new(), &options, cancel)
    };

    if let Some(document) = ontology {
        output.ontology(&document, budget);
        if output.truncated {
            return Ok((output, properties, patterns));
        }
    }
    for index in catalog::read_indexes(&mut run)? {
        let entity = match index.entity {
            EntityKind::Node => "node",
            EntityKind::Relationship => "relationship",
        };
        if !output.push(
            Section::Index,
            json!({
                "index": index.name, "kind": index.kind.to_string(), "entity": entity,
                "labelsOrTypes": index.labels_or_types, "properties": index.properties
            }),
            budget,
        ) {
            return Ok((output, properties, patterns));
        }
    }
    if source == ContextSource::Schema || sample_values {
        properties = catalog::read_properties(&mut run)?;
        if source == ContextSource::Schema {
            check(cancel)?;
            if is_composed(&properties)
                && !output.push(
                    Section::Graph,
                    json!({"composed": RESERVED_MEANINGS}),
                    budget,
                )
            {
                return Ok((output, properties, patterns));
            }
            patterns = catalog::observed_patterns(engine, &options, cancel)?;
            for edge in &patterns {
                if !output.push(
                    Section::Graph,
                    json!({"from": edge.from, "via": edge.rel_type, "to": edge.to}),
                    budget,
                ) {
                    return Ok((output, properties, patterns));
                }
            }
            for (owner, entries) in owners(&properties) {
                let types: BTreeMap<_, _> = entries.iter().map(|p| (&p.name, &p.types)).collect();
                if !output.push(
                    Section::Graph,
                    json!({ (key(&owner)): owner.name(), "properties": types }),
                    budget,
                ) {
                    break;
                }
            }
        }
        if sample_values && !output.truncated {
            output.add_samples(&properties, engine, &options, cancel, budget)?;
        }
    }
    check(cancel)?;
    Ok((output, properties, patterns))
}

/// What the properties a composed database adds to every element mean
/// (`fleet::compose`). Sent only when the schema holds them.
const RESERVED_MEANINGS: [(&str, &str); 3] = [
    (
        compose::SOURCES,
        "letters of the source stores the element came from",
    ),
    (
        compose::STATUS,
        "agreed (enough sources hold it), added (one source only) or contradicted (sources disagree)",
    ),
    (
        compose::CONFLICTS,
        "JSON text of the differing values by source letter; the conflicting property itself is left out",
    ),
];

fn is_composed(schema: &SchemaProperties) -> bool {
    schema
        .nodes
        .values()
        .chain(schema.relationships.values())
        .flatten()
        .any(|p| compose::RESERVED.contains(&p.name.as_str()))
}

fn check(cancel: &CancelToken) -> Result<(), SessionError> {
    if cancel.is_cancelled() {
        Err(SessionError::Cancelled)
    } else {
        Ok(())
    }
}

fn owners(schema: &SchemaProperties) -> impl Iterator<Item = (Owner, &[PropertyEntry])> {
    let nodes = schema
        .nodes
        .iter()
        .map(|(name, properties)| (Owner::Label(name.clone()), properties.as_slice()));
    let relationships = schema
        .relationships
        .iter()
        .map(|(name, properties)| (Owner::RelationshipType(name.clone()), properties.as_slice()));
    nodes.chain(relationships)
}

fn key(owner: &Owner) -> &'static str {
    match owner {
        Owner::Label(_) => "label",
        Owner::RelationshipType(_) => "relationship",
    }
}

#[derive(Serialize)]
struct AnswerRow<'a> {
    columns: &'a [Column],
    row: &'a [Value],
}

impl AskContext {
    /// A document that does not fit still supplies its first complete YAML
    /// lines. Indicate explicitly that the model sees only a prefix.
    fn ontology(&mut self, document: &str, budget: usize) {
        if self.push(Section::Graph, json!({"ontology": document}), budget) {
            return;
        }
        let mut prefix = String::new();
        let mut remaining = budget.saturating_sub(r#"{"ontology":"","partial":true}"#.len());
        for line in document.split_inclusive('\n') {
            let encoded = serde_json::to_string(line).expect("a YAML line serializes");
            let Some(left) = remaining.checked_sub(encoded.len() - 2) else {
                break;
            };
            remaining = left;
            prefix.push_str(line);
        }
        self.push(
            Section::Graph,
            json!({"ontology": prefix, "partial": true}),
            budget,
        );
    }

    /// One non-null example per property among at most 256 entities of its
    /// owner. The property key and both bounds travel as parameters. No
    /// sample query is even prepared unless the user enabled samples.
    fn add_samples(
        &mut self,
        schema: &SchemaProperties,
        engine: &mut dyn EngineSession,
        options: &RunOptions,
        cancel: &CancelToken,
        budget: usize,
    ) -> Result<(), SessionError> {
        for (owner, properties) in owners(schema) {
            let statement = format!(
                "{} WITH n[$property] AS v WHERE v IS NOT NULL RETURN v LIMIT $limit",
                catalog::sample_head(&owner)
            );
            for property in properties {
                check(cancel)?;
                let params = Params::from([
                    ("property".into(), Value::String(property.name.clone())),
                    ("sample".into(), Value::Integer(256)),
                    ("limit".into(), Value::Integer(1)),
                ]);
                let result = engine.run(&statement, &params, options, cancel)?;
                if let Some(sample) = result.rows.first().and_then(|row| row.first()) {
                    let record = json!({
                        (key(&owner)): owner.name(), "property": property.name, "sample": sample
                    });
                    if !self.push(Section::Sample, record, budget) {
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
