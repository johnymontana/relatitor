//! Explicit comparisons of selected database contents (#80, ADR-0039).
//! Each store supplies its own label and property names. Queries read only
//! the selected fields, in pages of a single stable snapshot.

mod details;
mod fields;
#[cfg(test)]
mod tests;
pub use details::{Coverage, Detail, Group, PairError, Score};
pub use fields::{Field, FieldIssue, FieldSchema, Mapping};

use crate::engine::EngineSession;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{
    Row, Status,
    compare::RANGE,
    read::{Event, Reads, Source},
};
use crate::catalog;
use crate::cypher::quote_name;
use crate::result::{Value, table::cell_text};
use crate::session::{CancelToken, Params, RunOptions, SessionError};

pub const NORMALIZATION: &str = "Names are lowercased. Leading and trailing whitespace is removed and internal whitespace becomes one space. Blank or non-text names are excluded.";
pub const RECOVERY: &str = "Compare needs two readable databases. Leave Edit mode or close the writer, then choose Retry. You can also select another database in Fleet.";
const PAGE: usize = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Names,
    Relationships,
    Values,
    Vectors,
}

impl Mode {
    pub const ALL: [Self; 4] = [
        Self::Names,
        Self::Relationships,
        Self::Values,
        Self::Vectors,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Names => "Names",
            Self::Relationships => "Relationships",
            Self::Values => "Values",
            Self::Vectors => "Vectors",
        }
    }
    pub fn rule(self) -> &'static str {
        match self {
            Self::Names => "Overlap is shared distinct names divided by their union.",
            Self::Relationships => {
                "Overlap is shared distinct directed triples divided by their union. Both endpoints use the chosen label. Types keep their case."
            }
            Self::Values => {
                "Frequencies include missing values as null. Overlap is shared distinct typed values divided by their union."
            }
            Self::Vectors => {
                "Mean similarity uses (cosine + 1) / 2 per shared name. Skip duplicate names, unequal dimensions and zero vectors. Sparsity is the share of zero coordinates."
            }
        }
    }
    pub fn needs_property(self) -> bool {
        Field::Property.requirement(self).is_some()
    }

    fn jobs(self) -> &'static [ReadJob] {
        match self {
            Self::Names => &[ReadJob::Names],
            Self::Relationships => &[ReadJob::Names, ReadJob::DirectedEdges],
            Self::Values => &[ReadJob::Values],
            Self::Vectors => &[ReadJob::Vectors],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Query {
    pub statement: String,
    pub params: Params,
}

#[derive(Default, Debug)]
pub struct Profile {
    pub nodes: usize,
    /// Values mode counts present values even on nodes without a usable name.
    pub non_null: usize,
    pub unnamed: usize,
    pub duplicates: BTreeMap<String, usize>,
    pub dimensions: BTreeMap<usize, usize>,
    pub zeros: usize,
    pub coordinates: usize,
    pub skipped_vectors: usize,
    pub skipped_edges: usize,
}

impl Profile {
    pub fn sparsity(&self) -> Option<f64> {
        (self.coordinates > 0).then(|| self.zeros as f64 / self.coordinates as f64)
    }
}

#[derive(Default)]
struct Named {
    count: usize,
    vector: Option<Vec<f64>>,
}

type Triple = (String, String, String);

#[derive(Default)]
pub struct Facts {
    pub profile: Profile,
    names: BTreeMap<String, Named>,
    edges: BTreeMap<Triple, usize>,
    values: BTreeMap<String, (String, usize)>,
}

pub struct Column {
    pub name: String,
    pub path: PathBuf,
    pub queries: Vec<Query>,
    /// Fresh fields for Change fields, including when the mapping drifted.
    pub schema: Option<FieldSchema>,
    pub facts: Result<Facts, SessionError>,
}

pub struct Report {
    pub mode: Mode,
    pub columns: Vec<Column>,
    /// Numeric scores retain the empty-set and diagonal identity conventions.
    /// Use [`Report::coverage`] to tell a measured score from an empty comparison.
    pub matrix: Vec<Vec<Option<Score>>>,
    no_common_names: std::collections::BTreeSet<(usize, usize)>,
}

/// Frozen source identity and review decision travel together to the worker.
pub struct Reviewed {
    name: String,
    source: Source,
    mapping: Result<Mapping, SessionError>,
    locked: bool,
}

impl super::compare::Comparison {
    pub fn reviewed(
        &self,
        latest: &[Row],
        mappings: Vec<Result<Mapping, SessionError>>,
    ) -> Result<Vec<Reviewed>, String> {
        if mappings.len() != self.columns().len() || self.busy() {
            return Err("Wait for the schema reads and review each database.".into());
        }
        Ok(self
            .columns()
            .iter()
            .zip(mappings)
            .map(|(column, mapping)| Reviewed {
                source: column.source(),
                name: column.name.clone(),
                mapping: mapping.and_then(|m| {
                    column
                        .readable_catalog()
                        .expect("completed schema")
                        .map(|_| m)
                }),
                // An explicit retry already superseded discovery. The worker
                // still checks the live lease before opening the snapshot.
                locked: !column.retried
                    && latest
                        .iter()
                        .any(|r| r.path == column.path && r.status == Status::WriterActive),
            })
            .collect())
    }
}

/// Compare directly from discovery when no schema retries have occurred.
pub fn compare(
    targets: &[Row],
    mappings: Vec<Result<Mapping, SessionError>>,
    mode: Mode,
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Report, String> {
    if targets.len() != mappings.len() {
        return Err("Review each database.".into());
    }
    let reviewed = targets
        .iter()
        .zip(mappings)
        .map(|(row, mapping)| Reviewed {
            name: row.name(),
            source: Source::from(row),
            mapping,
            locked: row.status == Status::WriterActive,
        })
        .collect();
    compare_reviewed(reviewed, mode, settings, cancel)
}

struct Outcome {
    queries: Vec<Query>,
    schema: Option<FieldSchema>,
    facts: Result<Facts, SessionError>,
}

impl Outcome {
    fn failed(error: SessionError) -> Self {
        Self {
            queries: vec![],
            schema: None,
            facts: Err(error),
        }
    }
}

fn read_store(
    engine: &mut dyn EngineSession,
    mapping: &Mapping,
    mode: Mode,
    cancel: &CancelToken,
) -> Outcome {
    let mut queries = Vec::new();
    let mut schema = None;
    let mut execute = |request: Query| {
        queries.push(request.clone());
        engine.run(
            &request.statement,
            &request.params,
            &RunOptions::background(),
            cancel,
        )
    };
    let facts = (|| {
        let fields = catalog::node_properties(&execute(Query {
            statement: catalog::NODE_PROPERTIES.into(),
            params: Params::new(),
        })?)?;
        read_fields(mapping, mode, schema.insert(fields), cancel, |request| {
            Ok(execute(request)?.rows)
        })
    })();
    Outcome {
        queries,
        schema,
        facts,
    }
}

/// Block on a background executor only. Only reviewed mappings enter the pool.
pub fn compare_reviewed(
    targets: Vec<Reviewed>,
    mode: Mode,
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Report, String> {
    if !RANGE.contains(&targets.len()) {
        return Err("Choose two to eight databases and review their fields.".into());
    }
    if targets.iter().filter(|t| t.mapping.is_ok()).count() < 2 {
        return Err(RECOVERY.into());
    }
    if cancel.is_cancelled() {
        return Err("Stopped.".into());
    }
    let mut outcomes = Vec::new();
    let mut selected = Vec::new();
    let mut mappings = BTreeMap::new();
    for (i, target) in targets.iter().enumerate() {
        outcomes.push(match &target.mapping {
            Err(error) => Some(Outcome::failed(error.clone())),
            Ok(mapping) => {
                mapping
                    .check_required(mode)
                    .map_err(|issue| issue.message())?;
                if target.locked {
                    Some(Outcome::failed(SessionError::Locked {
                        path: target.source.path.clone(),
                    }))
                } else {
                    selected.push((i, target.source.clone()));
                    mappings.insert(i, mapping.clone());
                    None
                }
            }
        });
    }
    let readers = Reads::fresh(selected, settings, move |i, session| {
        let mapping = mappings[&i].clone();
        session.submit(move |engine, cancel| Ok(read_store(engine, &mapping, mode, cancel)))
    })
    .map_err(|e| format!("Could not start content reads. {e}"))?;
    finish_reads(targets, outcomes, readers, mode, cancel)
}

fn finish_reads(
    targets: Vec<Reviewed>,
    mut outcomes: Vec<Option<Outcome>>,
    readers: Reads<Outcome>,
    mode: Mode,
    cancel: &CancelToken,
) -> Result<Report, String> {
    loop {
        let event = match readers.wait(cancel) {
            Ok(event) => event,
            Err(SessionError::Cancelled) => {
                readers.cancel();
                // Drain completed peers without waiting for an interrupted open.
                readers.take().ok()
            }
            Err(error) => return Err(error.to_string()),
        };
        match event {
            Some(Event::Done(i, result)) => {
                outcomes[i] = Some(result.unwrap_or_else(Outcome::failed))
            }
            Some(Event::Started(_)) => {}
            None => break,
        }
    }
    let stopped = cancel.is_cancelled();
    if stopped && !outcomes.iter().flatten().any(|o| o.facts.is_ok()) {
        return Err("Stopped.".into());
    }
    let columns: Vec<_> = targets
        .into_iter()
        .zip(outcomes)
        .map(|(target, outcome)| {
            let result = outcome.unwrap_or_else(|| {
                if stopped {
                    return Outcome::failed(SessionError::Cancelled);
                }
                Outcome::failed(SessionError::Engine {
                    message: "The content reader ended without a result.".into(),
                })
            });
            Column {
                name: target.name,
                path: target.source.path,
                queries: result.queries,
                schema: result.schema,
                facts: result.facts,
            }
        })
        .collect();
    // A stopped read still has complete snapshots for the finished pairs.
    if stopped {
        details::matrix(columns, mode, &CancelToken::new())
    } else {
        details::matrix(columns, mode, cancel)
    }
}

fn read_fields(
    mapping: &Mapping,
    mode: Mode,
    schema: &FieldSchema,
    cancel: &CancelToken,
    mut execute: impl FnMut(Query) -> Result<Vec<Vec<Value>>, SessionError>,
) -> Result<Facts, SessionError> {
    mapping
        .check(mode, schema)
        .map_err(|issue| SessionError::Unsupported {
            message: format!(
                "Schema changed. {} Use Change fields to review it.",
                issue.message()
            ),
        })?;
    let mut facts = Facts::default();
    for job in mode.jobs() {
        let mut offset = 0;
        loop {
            if cancel.is_cancelled() {
                return Err(SessionError::Cancelled);
            }
            let data = execute(job.query(mapping, offset))?;
            let count = data.len();
            for row in data {
                if cancel.is_cancelled() {
                    return Err(SessionError::Cancelled);
                }
                job.decode(&mut facts, &row)?;
            }
            if count < PAGE {
                break;
            }
            offset += PAGE as i64;
        }
    }
    Ok(facts)
}

/// Each variant fixes both the projection and the row shape for every page.
#[derive(Clone, Copy)]
enum ReadJob {
    Names,
    DirectedEdges,
    Values,
    Vectors,
}

impl ReadJob {
    fn query(self, mapping: &Mapping, offset: i64) -> Query {
        let label = quote_name(&mapping.label);
        let mut params = Params::from([
            ("name".into(), Value::String(mapping.name.clone())),
            ("offset".into(), Value::Integer(offset)),
            ("limit".into(), Value::Integer(PAGE as i64)),
        ]);
        let statement = match self {
            Self::Names => format!(
                "MATCH (n:{label}) RETURN n[$name] ORDER BY id(n) SKIP $offset LIMIT $limit"
            ),
            Self::DirectedEdges => format!(
                "MATCH (a:{label})-[r]->(b:{label}) RETURN a[$name], type(r), b[$name] ORDER BY id(r) SKIP $offset LIMIT $limit"
            ),
            Self::Values | Self::Vectors => {
                params.insert("property".into(), Value::String(mapping.property.clone()));
                format!(
                    "MATCH (n:{label}) RETURN n[$name], n[$property] ORDER BY id(n) SKIP $offset LIMIT $limit"
                )
            }
        };
        Query { statement, params }
    }

    fn decode(self, facts: &mut Facts, row: &[Value]) -> Result<(), SessionError> {
        match (self, row) {
            (Self::Names, [name]) => facts.add_name(name, None),
            (Self::DirectedEdges, [start, Value::String(kind), end]) => {
                if let (Some(start), Some(end)) = (normalize(start), normalize(end)) {
                    *facts.edges.entry((start, kind.clone(), end)).or_default() += 1;
                } else {
                    facts.profile.skipped_edges += 1;
                }
            }
            (Self::Values, [name, field]) => {
                facts.add_value(field)?;
                facts.add_name(name, None);
            }
            (Self::Vectors, [name, field]) => {
                let vector = facts.add_vector(field);
                facts.add_name(name, vector);
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
}

/// The [`NORMALIZATION`] rule. Compose matches names with it too.
pub(super) fn normalize(value: &Value) -> Option<String> {
    let Value::String(text) = value else {
        return None;
    };
    normalize_text(text)
}

/// [`normalize`] for text that is not a property value.
pub(super) fn normalize_text(text: &str) -> Option<String> {
    let name = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (!name.is_empty()).then_some(name)
}

fn invalid() -> SessionError {
    SessionError::Engine {
        message: "Unexpected content comparison row.".into(),
    }
}

impl Facts {
    fn add_value(&mut self, field: &Value) -> Result<(), SessionError> {
        self.profile.non_null += usize::from(!matches!(field, Value::Null));
        let key = serde_json::to_string(field).map_err(|_| invalid())?;
        self.values
            .entry(key)
            .or_insert_with(|| {
                let text = if matches!(field, Value::Null) {
                    "NULL".into()
                } else {
                    format!("{} · {}", field.type_name(), cell_text(field))
                };
                (text, 0)
            })
            .1 += 1;
        Ok(())
    }

    fn add_vector(&mut self, field: &Value) -> Option<Vec<f64>> {
        let Some(values) = field
            .vector_coordinates()
            .filter(|v| !v.is_empty() && v.iter().all(|x| x.is_finite()))
        else {
            self.profile.skipped_vectors += 1;
            return None;
        };
        *self.profile.dimensions.entry(values.len()).or_default() += 1;
        self.profile.coordinates += values.len();
        self.profile.zeros += values.iter().filter(|&&v| v == 0.).count();
        Some(values)
    }

    fn add_name(&mut self, field: &Value, vector: Option<Vec<f64>>) {
        self.profile.nodes += 1;
        let Some(name) = normalize(field) else {
            self.profile.unnamed += 1;
            return;
        };
        let entry = self.names.entry(name.clone()).or_default();
        entry.count += 1;
        if entry.count > 1 {
            self.profile.duplicates.insert(name, entry.count);
            entry.vector = None;
        } else {
            entry.vector = vector;
        }
    }
}
